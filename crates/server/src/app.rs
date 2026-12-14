//! Application startup orchestration.

use std::{
    future::Future,
    io::{self, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use axum::Router;
use clap::Parser;
use tokio::{
    net::TcpListener,
    signal::unix::{SignalKind, signal},
};

use crate::{
    api,
    cli::{Cli, Command},
    config::Config,
    db,
    jobs::ScanService,
    library::{directories, scan},
    logging,
};

/// Load settings and either scan the collection or serve HTTP.
///
/// Signal registration and binding errors stop startup. The server drains
/// active requests before returning after SIGINT or SIGTERM. Migrations run
/// before serving HTTP, and the pool is closed when HTTP serving finishes
/// or fails, including listener binding errors. External directory checks
/// complete before opening the database and run outside async worker threads.
/// Unfinished persisted scan jobs are marked interrupted before HTTP startup.
/// Accepted background scans finish before the database pool closes.
pub(crate) async fn run() -> Result<()> {
    let cli = Cli::parse();
    let config = Config::load(cli.config.as_deref())?;
    logging::init(&config.logging)?;
    if let Some(Command::User { command }) = &cli.command {
        return crate::cli::run_user(
            Path::new(&config.database.path),
            command,
        )
        .await;
    }

    let paths = config.library.external.directories.clone();
    let scan_only = matches!(cli.command, Some(Command::Scan));
    let roots = tokio::task::spawn_blocking(move || {
        if scan_only {
            directories::prepare(&paths)
        } else {
            directories::prepare_server(&paths)
        }
    })
    .await
    .context("Failed to prepare library directories")??;
    tracing::info!(
        directory_count = roots.len(),
        "External library directories validated"
    );
    if scan_only {
        return scan_library(roots).await;
    }
    let web = if config.clients.web.enabled {
        let directory = config
            .clients
            .web
            .directory
            .as_deref()
            .filter(|path| !path.as_os_str().is_empty())
            .context("clients.web.directory is required when clients.web.enabled is true")?;
        crate::web::router(directory, &config.clients.web.palette).await?
    } else {
        Router::new()
    };
    let shutdown = shutdown_signal()?;
    let managed = std::path::absolute(config.managed_directory())?;
    let database =
        db::connect_catalog(Path::new(&config.database.path), Some(&managed))
            .await?;
    verify_managed_storage(&database, &managed).await?;
    tracing::info!("SQLite database initialized; migrations applied");
    if let Err(error) = db::scans::recover(&database).await {
        database.close().await;
        return Err(error).context("Failed to recover library scan jobs");
    }
    if let Err(error) = db::metadata::recover(&database).await {
        database.close().await;
        return Err(error).context("Failed to recover metadata jobs");
    }
    if let Err(error) = db::audio_analysis::recover(&database).await {
        database.close().await;
        return Err(error).context("Failed to recover audio analysis jobs");
    }
    db::scans::disable_unconfigured_roots(&database, &roots)
        .await
        .context("Failed to reconcile external library roots")?;
    let scans = ScanService::new(database.clone(), roots)
        .with_retention(config.library.external.missing_retention_days);
    if let Err(error) = db::discovery::recover(&database).await {
        database.close().await;
        return Err(error).context("Failed to recover discovery jobs");
    }
    let discovery = match crate::jobs::discovery::DiscoveryService::new(
        database.clone(),
        config.discovery.clone(),
    ) {
        Ok(service) => service,
        Err(error) => {
            database.close().await;
            return Err(error)
                .context("Failed to initialize discovery adapters");
        }
    };
    let path = managed;
    let external = scans.roots();
    let storage = Some(
        tokio::task::spawn_blocking(move || {
            crate::imports::storage::Storage::prepare(&path, &external)
        })
        .await
        .context("Managed storage worker failed")??,
    );
    let mut media_roots = scans.roots().as_ref().clone();
    media_roots.extend(storage.as_ref().map(|storage| storage.root.clone()));
    let metadata = match crate::jobs::metadata::MetadataService::new(
        database.clone(),
        std::sync::Arc::new(media_roots.clone()),
        config.metadata.clone(),
    ) {
        Ok(service) => service,
        Err(error) => {
            database.close().await;
            return Err(error)
                .context("Failed to initialize metadata adapters");
        }
    };
    let removals = crate::jobs::removals::RemovalService::new(
        database.clone(),
        storage.clone(),
    );
    removals
        .recover()
        .await
        .context("Failed to recover file removals")?;
    let imports = crate::jobs::imports::ImportService::new(
        database.clone(),
        config.library.imports.clone(),
        storage,
    );
    if let Err(error) = imports.recover().await {
        database.close().await;
        return Err(error).context("Failed to recover acquisition jobs");
    }
    imports.start_draft_cleanup().await;
    let discovery = discovery.with_preview_imports(imports.clone());
    let audio_analysis = crate::jobs::audio_analysis::AnalysisService::new(
        database.clone(),
        config.library.audio_analysis.clone(),
        media_roots,
    )
    .with_moods(config.recommendations.moods.clone())
    .with_neural()
    .await;
    let automation = crate::jobs::automation::AutomationService::new(
        database.clone(),
        config.automation.clone(),
        scans.clone(),
        audio_analysis.clone(),
        discovery.clone(),
        metadata.clone(),
    )
    .start()
    .await;
    let automation = match automation {
        Ok(worker) => worker,
        Err(error) => {
            imports.close().await;
            discovery.close().await;
            metadata.close().await;
            scans.close().await;
            database.close().await;
            return Err(error)
                .context("Failed to initialize automation schedules");
        }
    };
    let stop_automation = automation.stop_signal();
    let shutdown = async move {
        shutdown.await;
        stop_automation.send_replace(true);
    };
    let result = serve_http(
        &config,
        &database,
        api::Services {
            lyrics: config.lyrics.clone(),
            scans: scans.clone(),
            audio_analysis: audio_analysis.clone(),
            metadata: metadata.clone(),
            discovery: discovery.clone(),
            imports: imports.clone(),
            automation: config.automation.clone(),
            clients: config.client_settings(),
            removals: removals.clone(),
        },
        web,
        shutdown,
    )
    .await;
    automation.close().await;
    audio_analysis.close().await;
    removals.close().await;
    imports.close().await;
    discovery.close().await;
    metadata.close().await;
    scans.close().await;
    database.close().await;
    result
}

/// Reject a moved or disconnected root before initializing an empty store.
async fn verify_managed_storage(
    database: &sqlx::SqlitePool,
    managed: &Path,
) -> Result<()> {
    use futures_util::TryStreamExt;
    let roots = [managed.to_path_buf()];
    let mut objects = sqlx::query_scalar::<_, String>(
        "SELECT f.path FROM audio_files f WHERE substr(f.path,1,8)='objects/'
         AND NOT EXISTS (SELECT 1 FROM file_removals r WHERE r.file_id=f.id
                         AND r.status='pending' AND r.remove_file=1)",
    )
    .fetch(database);
    if let Some(first) = objects.try_next().await? {
        let mut current = Some(first);
        let mut available = false;
        while let Some(path) = current {
            if crate::audio::open(&roots, &managed.join(path)).is_ok() {
                available = true;
                break;
            }
            current = objects.try_next().await?;
        }
        anyhow::ensure!(
            available,
            "Managed audio was not found in {}. Restore the storage or correct library.managed.directory.",
            managed.display()
        );
    }
    Ok(())
}

/// Stream scan results to stdout without opening SQLite or an HTTP listener.
///
/// File failures still produce a final summary, followed by a failing exit
/// status. Logging stays on stderr; a broken report sink stops traversal.
async fn scan_library(roots: Vec<PathBuf>) -> Result<()> {
    tokio::task::spawn_blocking(move || {
        let mut output = io::BufWriter::new(io::stdout().lock());
        let summary = scan::run(&roots, |event| {
            serde_json::to_writer(&mut output, &event)
                .context("Failed to serialize scan report")?;
            writeln!(output).context("Failed to write scan report")?;
            Ok(())
        })?;
        output.flush().context("Failed to flush scan report")?;
        ensure!(
            summary.errors == 0,
            "Scan finished with {} error(s); see the JSON Lines report",
            summary.errors
        );
        Ok(())
    })
    .await
    .context("Library scanner worker failed")?
}

/// Bind the listener and serve requests until graceful shutdown completes.
async fn serve_http(
    config: &Config,
    database: &sqlx::SqlitePool,
    services: api::Services,
    web: Router,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<()> {
    let address = config.http.bind;
    let listener = TcpListener::bind(address).await.with_context(|| {
        format!("Failed to bind HTTP listener to {address}")
    })?;
    let bound_address = listener
        .local_addr()
        .context("Failed to read HTTP listener address")?;
    tracing::info!(address = %bound_address, "HTTP server listening");

    axum::serve(
        listener,
        api::router_with_services(
            &config.auth,
            &config.docs,
            database,
            services,
        )
        .merge(web),
    )
    .with_graceful_shutdown(shutdown)
    .await
    .context("HTTP server failed")?;
    tracing::info!("HTTP server stopped");
    Ok(())
}

/// Register Unix signal handlers before the HTTP listener starts accepting.
///
/// The returned future resolves on either SIGINT or SIGTERM and initiates
/// graceful shutdown. Registration failures are returned during startup.
fn shutdown_signal() -> Result<impl Future<Output = ()> + Send + 'static> {
    let mut interrupt = signal(SignalKind::interrupt())
        .context("Failed to register SIGINT handler")?;
    let mut terminate = signal(SignalKind::terminate())
        .context("Failed to register SIGTERM handler")?;

    Ok(async move {
        let signal = tokio::select! {
            _ = interrupt.recv() => "SIGINT",
            _ = terminate.recv() => "SIGTERM",
        };
        tracing::info!(signal, "Shutdown requested; draining active requests");
    })
}
