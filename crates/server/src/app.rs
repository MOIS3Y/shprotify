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
    config::{Config, Configuration},
    db,
    jobs::ScanService,
    library::{directories, scan},
    logging,
};

/// Build the same Web routes for preflight and normal startup.
async fn web_router(config: &Config) -> Result<Option<Router>> {
    let web = &config.web;
    if !web.enabled {
        return Ok(None);
    }
    let directory = web
        .directory
        .as_deref()
        .filter(|path| !path.as_os_str().is_empty())
        .context("web.directory is required for the Web client")?;
    crate::web::router(directory, &web.palette).await.map(Some)
}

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
    let (config, configuration) = Config::load(cli.config.as_deref())?;
    if let Some(Command::Config {
        command: crate::cli::ConfigCommand::Check,
    }) = cli.command
    {
        config.check()?;
        drop(web_router(&config).await?);
        for (key, reason) in configuration.inactive_settings() {
            eprintln!("Inactive {key} ({reason})");
        }
        println!("Configuration OK");
        return Ok(());
    }
    logging::init(&config.logging)?;
    if let Some(Command::User { command }) = &cli.command {
        return crate::cli::run_user(
            Path::new(&config.database.path),
            command,
        )
        .await;
    }

    let paths = config.library.external.paths();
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
    run_server(config, configuration, roots).await
}

/// Clear stale job state before constructing workers. Discovery recovery
/// follows source reconciliation and import recovery needs a verified mount.
async fn recover_catalog_jobs(database: &sqlx::SqlitePool) -> Result<()> {
    db::scans::recover(database)
        .await
        .context("Failed to recover library scan jobs")?;
    db::metadata::recover(database)
        .await
        .context("Failed to recover metadata jobs")?;
    db::audio_analysis::recover(database)
        .await
        .context("Failed to recover audio analysis jobs")
}

/// Start services only after validating the external roots. Stop scheduling
/// before draining workers and keep SQLite available until they finish.
async fn run_server(
    config: Config,
    configuration: Configuration,
    roots: Vec<PathBuf>,
) -> Result<()> {
    let web = web_router(&config).await?;
    let shutdown = shutdown_signal()?;
    let managed = std::path::absolute(config.managed_directory())?;
    let database =
        db::connect_catalog(Path::new(&config.database.path), Some(&managed))
            .await?;

    tracing::info!("SQLite database initialized; migrations applied");
    if let Err(error) = recover_catalog_jobs(&database).await {
        database.close().await;
        return Err(error);
    }
    let storage = crate::imports::storage::Storage::locate(
        &managed,
        &roots,
        db::storage::identity(&database).await?,
    )?;
    db::scans::configure(
        &database,
        config
            .library
            .external
            .sources
            .iter()
            .zip(&roots)
            .map(|(source, root)| (source.id.as_str(), root.as_path())),
    )
    .await
    .context("Failed to reconcile external library roots")?;
    let scans = ScanService::new(database.clone(), roots);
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
    let mut media_roots = scans.roots().as_ref().clone();
    media_roots.push(storage.root.clone());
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
        Some(storage.clone()),
    );
    let imports = crate::jobs::imports::ImportService::new(
        database.clone(),
        config.library.imports.clone(),
        Some(storage.clone()),
    );
    let interval = config.automation.storage_check_interval_seconds;
    let storage = crate::jobs::storage::StorageService::new(
        database.clone(),
        storage,
        imports.clone(),
        removals.clone(),
        interval,
    );
    storage.startup().await?;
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
    )
    .with_storage(storage.clone())
    .start()
    .await;
    let automation = match automation {
        Ok(worker) => worker,
        Err(error) => {
            storage.close().await;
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
            web,
            configuration,
            storage: Some(storage.clone()),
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
        shutdown,
    )
    .await;
    automation.close().await;
    storage.close().await;
    audio_analysis.close().await;
    removals.close().await;
    imports.close().await;
    discovery.close().await;
    metadata.close().await;
    scans.close().await;
    database.close().await;
    result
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
        ),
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
