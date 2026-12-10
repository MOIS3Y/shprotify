//! SQLite pool initialization and embedded startup migrations.
//!
//! Database paths are filesystem paths, not SQLite URLs. Parent directories
//! must exist. Every connection enables foreign keys and waits up to five
//! seconds for a SQLite write lock; WAL allows concurrent readers.

pub(crate) mod achievements;
pub(crate) mod artists;
pub(crate) mod audio_analysis;
pub(crate) mod audio_files;
pub(crate) mod automation;
pub(crate) mod browse;
pub(crate) mod discovery;
pub(crate) mod duplicates;
pub(crate) mod engagement;
pub(crate) mod genres;
pub(crate) mod history;
pub(crate) mod import_publication;
pub(crate) mod imports;
pub(crate) mod indexing;
pub(crate) mod lyrics;
mod matching;
pub(crate) mod media;
pub(crate) mod metadata;
pub(crate) mod mood_mixes;
pub(crate) mod playlists;
pub(crate) mod queue;
pub(crate) mod reactions;
mod recording_matches;
pub(crate) mod recordings;
pub(crate) mod release_tracks;
pub(crate) mod releases;
pub(crate) mod removals;
pub(crate) mod scans;
pub(crate) mod search;
pub(crate) mod sessions;
pub(crate) mod taste;
pub(crate) mod users;
pub(crate) mod wave;

use std::{path::Path, time::Duration};

use anyhow::{Context, Result};
use sqlx::{
    SqlitePool,
    migrate::Migrator,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
};

/// Migrations embedded at compile time; no runtime SQL directory is needed.
static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

/// Open or create the database and apply pending migrations before returning.
///
/// The pool keeps at least one connection and opens at most five. Connection
/// acquisition times out after ten seconds. Migration failures close the pool
/// and prevent HTTP startup; applied migration checksums are validated.
pub(crate) async fn connect(path: &Path) -> Result<SqlitePool> {
    let pool = connect_with_migrations(path, &MIGRATOR).await?;
    genres::index_saved_tags(&pool)
        .await
        .context("Failed to index saved file genres")?;
    Ok(pool)
}

/// Initialize a pool using a migration set supplied by startup or a test.
///
/// Close connections on migration failure rather than returning a partially
/// initialized database to the caller.
async fn connect_with_migrations(
    path: &Path,
    migrator: &Migrator,
) -> Result<SqlitePool> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .foreign_keys(true)
        .with_regexp()
        .collation("catalog_name", |left, right| {
            left.chars()
                .flat_map(char::to_lowercase)
                .cmp(right.chars().flat_map(char::to_lowercase))
        })
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(Duration::from_secs(5));
    let pool = SqlitePoolOptions::new()
        .min_connections(1)
        .max_connections(5)
        .acquire_timeout(Duration::from_secs(10))
        .connect_with(options)
        .await
        .with_context(|| {
            format!("Failed to open SQLite database {}", path.display())
        })?;

    if let Err(error) = migrator.run(&pool).await {
        pool.close().await;
        return Err(error).with_context(|| {
            format!("Failed to migrate SQLite database {}", path.display())
        });
    }
    Ok(pool)
}

#[cfg(test)]
mod tests {
    //! File-backed SQLite behavior and migration recovery checks.

    use std::fs;

    use tempfile::TempDir;

    use super::*;

    /// Reopening preserves feeds and queued work without enabling schedules.
    #[tokio::test]
    async fn reopening_preserves_work_without_enabling_schedules() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("catalog.db");
        let pool = connect(&path).await.unwrap();
        users::create(&pool, "listener", &crate::auth::digest("listener"))
            .await
            .unwrap();
        let request = crate::discovery::FeedRequest::Personal {};
        let feed = discovery::admit(&pool, 1, &request, 0).await.unwrap().job;
        discovery::complete(
            &pool,
            &feed,
            crate::discovery::GeneratedFeed {
                title: "Existing".into(),
                source_url: None,
                items: vec![],
                warnings: vec![],
            },
        )
        .await
        .unwrap();
        let target = imports::target(
            &pool,
            1,
            crate::imports::SearchRequest::Query {
                title: "Pending".into(),
                artists: vec![],
            },
        )
        .await
        .unwrap();
        let job = imports::enqueue(
            &pool,
            &crate::config::ImportsConfig::default(),
            1,
            &target,
            Some("abcdefghijk"),
            None,
            crate::imports::ImportFormat::Original,
        )
        .await
        .unwrap();
        pool.close().await;
        let pool = connect(&path).await.unwrap();
        let config = crate::config::AutomationConfig::default();
        let schedule = automation::get(
            &pool,
            &config,
            1,
            crate::automation::Target::Discovery(feed.feed_id),
        )
        .await
        .unwrap();
        assert!(!schedule.enabled);
        assert_eq!(schedule.version, 0);
        assert_eq!(
            discovery::feed(&pool, 1, feed.feed_id)
                .await
                .unwrap()
                .version,
            1
        );
        assert_eq!(
            imports::job(&pool, 1, job.id).await.unwrap().status,
            "queued"
        );
        assert!(automation::due(&pool).await.unwrap().is_empty());
        pool.close().await;
    }

    /// Curated metadata, favorites and queue positions survive reopening.
    #[tokio::test]
    async fn reopening_preserves_curated_metadata_and_personal_state() {
        let directory = TempDir::new().unwrap();
        let path = directory.path().join("catalog.db");
        let pool = connect(&path).await.unwrap();
        users::create(&pool, "listener", &crate::auth::digest("listener"))
            .await
            .unwrap();
        sqlx::query("INSERT INTO recordings (id,title) VALUES (1,'Original')")
            .execute(&pool)
            .await
            .unwrap();
        let kind = crate::library::enrichment::EntityKind::Recording;
        metadata::correct(
            &pool,
            kind,
            1,
            crate::library::enrichment::Correction {
                description: None,
                version: 1,
                name: "Curated".into(),
                artist_ids: vec![],
                artist_credits: None,
                release_edits: None,
                release_kind: None,
                genre_edit: None,
                first_release_year: None,
                confirmed: None,
                placements: None,
                release_year: None,
                mbid: None,
            },
            1,
        )
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO recording_reactions \
            (user_id,recording_id,reaction,changed_at) \
            VALUES (1,1,'like',CURRENT_TIMESTAMP)",
        )
        .execute(&pool)
        .await
        .unwrap();
        queue::update(&pool, 1, 0, Some(&[1, 1]), Some(2), 123)
            .await
            .unwrap();
        pool.close().await;
        let pool = connect(&path).await.unwrap();
        let metadata = metadata::get(&pool, kind, 1).await.unwrap();
        assert_eq!(metadata.name, "Curated");
        assert_eq!(metadata.version, 2);
        assert_eq!(
            reactions::favorites(&pool, 1, 50, 0).await.unwrap().len(),
            1
        );
        assert_eq!(
            queue::get(&pool, 1).await.unwrap().current_position,
            Some(2)
        );
        assert!(discovery::feeds(&pool, 1, 50, 0).await.unwrap().is_empty());
        assert_eq!(
            taste::profile(&pool, 1).await.unwrap().preferences.version,
            0
        );
        pool.close().await;
    }

    /// Scanner identities and personal queue snapshots survive reopening.
    #[tokio::test]
    async fn scanner_identity_and_queue_survive_reopening() {
        let directory = TempDir::new().unwrap();
        let path = directory.path().join("catalog.db");
        let pool = connect(&path).await.unwrap();
        users::create(&pool, "listener", &crate::auth::digest("listener"))
            .await
            .unwrap();
        sqlx::query("INSERT INTO recordings (id,title) VALUES (1,'Curated')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO scan_recording_matches (mbid,recording_id) \
            VALUES (?,1)",
        )
        .bind("12345678-1234-1234-1234-123456789abc")
        .execute(&pool)
        .await
        .unwrap();
        queue::update(&pool, 1, 0, Some(&[1, 1]), Some(2), 1234)
            .await
            .unwrap();
        pool.close().await;
        let pool = connect(&path).await.unwrap();
        let metadata = metadata::get(
            &pool,
            crate::library::enrichment::EntityKind::Recording,
            1,
        )
        .await
        .unwrap();
        assert_eq!(metadata.version, 1);
        assert_eq!(metadata.name, "Curated");
        assert_eq!(
            metadata.mbid.as_deref(),
            Some("12345678-1234-1234-1234-123456789abc")
        );
        let queue = queue::get(&pool, 1).await.unwrap();
        assert_eq!(queue.version, 1);
        assert_eq!(queue.current_position, Some(2));
        assert_eq!(queue.position_ms, 1234);
        assert!(metadata::jobs(&pool, 50, 0).await.unwrap().is_empty());
        pool.close().await;
    }

    /// Accounts default to members; explicit roles and keys survive reopening.
    #[tokio::test]
    async fn accounts_default_to_members_and_roles_survive_reopening() {
        let directory = TempDir::new().unwrap();
        let path = directory.path().join("catalog.db");
        let pool = connect(&path).await.unwrap();
        sqlx::query("INSERT INTO users (id, name) VALUES (1, 'admin')")
            .execute(&pool)
            .await
            .unwrap();
        let digest = crate::auth::digest("personal-key");
        sqlx::query("INSERT INTO user_keys (user_id, digest) VALUES (1, ?)")
            .bind(&digest)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO recordings (id, title) VALUES (1, 'Track')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO recording_reactions \
            (user_id, recording_id, reaction, changed_at) \
            VALUES (1, 1, 'like', '2000-01-01T00:00:00.000Z')",
        )
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;
        let pool = connect(&path).await.unwrap();
        let user = users::authenticate(&pool, &digest).await.unwrap().unwrap();
        assert_eq!(user.role, crate::auth::Role::Member);
        assert_eq!(user.id, 1);
        users::set_role(&pool, "admin", crate::auth::Role::Admin)
            .await
            .unwrap();
        pool.close().await;
        let pool = connect(&path).await.unwrap();
        assert_eq!(
            users::authenticate(&pool, &digest)
                .await
                .unwrap()
                .unwrap()
                .role,
            crate::auth::Role::Admin
        );
        assert_eq!(
            reactions::favorites(&pool, 1, 50, 0).await.unwrap().len(),
            1
        );
        pool.close().await;
    }

    /// Resolve one test migration without adding test tables to the binary.
    async fn migrator(directory: &Path, sql: &str) -> Migrator {
        fs::write(directory.join("1_test.sql"), sql).unwrap();
        Migrator::new(directory).await.unwrap()
    }

    /// Every pooled connection receives the required SQLite pragmas.
    #[tokio::test]
    async fn creates_database_and_configures_connections() {
        let directory = TempDir::new().unwrap();
        let path = directory.path().join("music library.db");
        let pool = connect(&path).await.unwrap();
        assert!(path.is_file());

        // Hold the first connection to force acquisition of another one.
        let first = pool.acquire().await.unwrap();
        let mut second = pool.acquire().await.unwrap();
        let foreign_keys: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&mut *second)
            .await
            .unwrap();
        let journal: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&mut *second)
            .await
            .unwrap();
        let timeout: i64 = sqlx::query_scalar("PRAGMA busy_timeout")
            .fetch_one(&mut *second)
            .await
            .unwrap();
        assert_eq!(foreign_keys, 1);
        assert_eq!(journal, "wal");
        assert_eq!(timeout, 5000);

        drop(first);
        drop(second);
        pool.close().await;
    }

    /// Retire obsolete feeds and schedules without deleting saved tracks.
    #[tokio::test]
    async fn removes_legacy_provider_feeds_but_retains_wishlist_items() {
        let directory = TempDir::new().unwrap();
        let path = directory.path().join("library.db");
        let before = Migrator::with_migrations(
            MIGRATOR
                .iter()
                .filter(|migration| migration.version < 12)
                .cloned()
                .collect::<Vec<_>>(),
        );
        let pool = connect_with_migrations(&path, &before).await.unwrap();
        users::create(&pool, "listener", &crate::auth::digest("listener"))
            .await
            .unwrap();
        let source_url = "https://example.test/recording";
        let mut item = discovery::tests::suggestion(
            "lastfm",
            "saved-track",
            "Saved track",
            None,
        );
        item.candidate.url = Some(source_url.into());
        // Seed the actual pre-migration schema; current helpers expect newer fields.
        sqlx::query(
            "INSERT INTO discovery_candidates (id,identity_key,kind,document)
             VALUES (1,'lastfm:saved-track','recording',?)",
        )
        .bind(sqlx::types::Json(item.candidate))
        .execute(&pool)
        .await
        .unwrap();
        sqlx::raw_sql(
            r#"INSERT INTO discovery_feeds (id,user_id,request_key,request,title)
               VALUES (1,1,'legacy','{"kind":"personal_picks","provider":"lastfm"}','Legacy'),
                      (2,1,'chart','{"kind":"weekly_top"}','Weekly chart'),
                      (3,1,'personal','{"kind":"personal"}','Personal');
               INSERT INTO discovery_jobs (id,user_id,feed_id,status)
               VALUES (1,1,1,'completed'), (2,1,2,'running');
               INSERT INTO discovery_feed_items
                   (feed_id,candidate_id,position,weight,reasons)
               VALUES (1,1,1,1.0,'[]');
               INSERT INTO discovery_feedback
                   (user_id,candidate_id,version,hidden,wanted,changed_at)
               VALUES (1,1,1,0,1,'2026-01-01T00:00:00Z');
               INSERT INTO automation_schedules
                   (kind,owner_id,feed_id,enabled,interval_seconds)
               VALUES ('discovery',1,1,1,3600);"#,
        ).execute(&pool).await.unwrap();
        for provider in ["lastfm", "lastfm-artists", "listenbrainz-chart"] {
            discovery::cache(
                &pool,
                provider,
                "fixture",
                &serde_json::json!({}),
                60,
            )
            .await
            .unwrap();
        }
        pool.close().await;

        let pool = connect(&path).await.unwrap();
        assert!(discovery::feed(&pool, 1, 1).await.is_err());
        assert!(discovery::feed(&pool, 1, 2).await.is_err());
        assert!(discovery::feed(&pool, 1, 3).await.is_ok());
        let remaining_jobs: Vec<i64> =
            sqlx::query_scalar("SELECT id FROM discovery_jobs")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert!(remaining_jobs.is_empty());
        let schedules: i64 =
            sqlx::query_scalar("SELECT count(*) FROM automation_schedules")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(schedules, 0);
        let cached: Vec<String> = sqlx::query_scalar(
            "SELECT provider FROM discovery_provider_cache",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert!(cached.is_empty());
        let saved = discovery::wishlist(&pool, 1, 50, 0).await.unwrap();
        assert_eq!(saved.items[0].id, 1);
        assert_eq!(saved.items[0].candidate.url.as_deref(), Some(source_url));
    }

    #[tokio::test]
    async fn migrates_the_latest_chart_without_losing_wishlist_items() {
        let directory = TempDir::new().unwrap();
        let path = directory.path().join("library.db");
        let before = Migrator::with_migrations(
            MIGRATOR
                .iter()
                .filter(|migration| migration.version < 28)
                .cloned()
                .collect::<Vec<_>>(),
        );
        let pool = connect_with_migrations(&path, &before).await.unwrap();
        for user in ["alice", "bob"] {
            users::create(&pool, user, &crate::auth::digest(user))
                .await
                .unwrap();
        }
        let request = crate::discovery::FeedRequest::CountryChart {
            country: "us".into(),
        };
        let mut old_id = None;
        for (user, src) in [(1, "older"), (2, "latest")] {
            let job = discovery::admit(&pool, user, &request, 0)
                .await
                .unwrap()
                .job;
            let item =
                discovery::tests::suggestion("apple-music", src, src, None);
            discovery::complete(
                &pool,
                &job,
                discovery::tests::generated(vec![item]),
            )
            .await
            .unwrap();
            if user == 1 {
                let (_, saved) = discovery::contents(&pool, user, job.feed_id)
                    .await
                    .unwrap();
                let id = saved[0].id;
                sqlx::query(
                    "INSERT INTO discovery_feedback
                     (user_id,candidate_id,version,hidden,wanted,changed_at)
                     VALUES (?,?,1,0,1,'2026-01-01T00:00:00Z')",
                )
                .bind(user)
                .bind(id)
                .execute(&pool)
                .await
                .unwrap();
                old_id = Some(id);
            }
        }
        pool.close().await;

        let pool = connect(&path).await.unwrap();
        let (version, items) =
            discovery::collections::items(&pool, 1, "chart-us")
                .await
                .unwrap();
        assert_eq!(version, 1);
        assert_eq!(items[0].candidate.title, "latest");
        assert!(discovery::feeds(&pool, 1, 50, 0).await.unwrap().is_empty());
        let wishlist = discovery::wishlist(&pool, 1, 50, 0).await.unwrap();
        assert_eq!(Some(wishlist.items[0].id), old_id);
    }

    /// An empty SQLite database receives the full production schema.
    #[tokio::test]
    async fn initializes_empty_database_with_production_migrations() {
        let directory = TempDir::new().unwrap();
        let path = directory.path().join("library.db");
        let empty = Migrator::with_migrations(Vec::new());
        let pool = connect_with_migrations(&path, &empty).await.unwrap();
        pool.close().await;

        let pool = connect(&path).await.unwrap();
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM artists")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(count, 0);
        let versions: Vec<i64> = sqlx::query_scalar(
            "SELECT version FROM _sqlx_migrations \
             WHERE success = 1 ORDER BY version",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        let embedded: Vec<_> = MIGRATOR
            .iter()
            .filter(|migration| !migration.migration_type.is_down_migration())
            .map(|migration| migration.version)
            .collect();
        assert_eq!(versions, embedded);
        for query in [
            "SELECT count(*) FROM client_artists",
            "SELECT count(*) FROM client_releases",
            "SELECT count(*) FROM client_recordings",
            "SELECT count(*) FROM genres",
        ] {
            let count: i64 =
                sqlx::query_scalar(query).fetch_one(&pool).await.unwrap();
            assert_eq!(count, 0, "initial view must be empty: {query}");
        }
        let violations: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pragma_foreign_key_check",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(violations, 0);
        let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(integrity, "ok");
        pool.close().await;
    }

    /// Reopening an initialized database preserves data and migration history.
    #[tokio::test]
    async fn migrations_run_once_and_data_survives_reopening() {
        let directory = TempDir::new().unwrap();
        let path = directory.path().join("library.db");
        let migrations = migrator(
            directory.path(),
            "CREATE TABLE example (id INTEGER PRIMARY KEY);\n\
             INSERT INTO example (id) VALUES (42);",
        )
        .await;
        let pool = connect_with_migrations(&path, &migrations).await.unwrap();
        pool.close().await;

        let pool = connect_with_migrations(&path, &migrations).await.unwrap();
        let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM example")
            .fetch_all(&pool)
            .await
            .unwrap();
        let applied: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM _sqlx_migrations WHERE success = 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(ids, [42]);
        assert_eq!(applied, 1);
        pool.close().await;
    }

    /// A failed migration rolls back its SQL and does not poison the pool.
    #[tokio::test]
    async fn migration_failure_rolls_back_and_reports_path() {
        let directory = TempDir::new().unwrap();
        let path = directory.path().join("library.db");
        let migrations = migrator(
            directory.path(),
            "CREATE TABLE example (id INTEGER); INVALID SQL;",
        )
        .await;
        let error = connect_with_migrations(&path, &migrations)
            .await
            .unwrap_err();
        assert!(error.to_string().contains(&path.display().to_string()));
        assert!(error.to_string().contains("Failed to migrate"));

        let pool = connect(&path).await.unwrap();
        let tables: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE name = 'example'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(tables, 0);
        pool.close().await;
    }

    /// Editing an already applied migration is rejected on the next startup.
    #[tokio::test]
    async fn changed_migration_is_rejected() {
        let directory = TempDir::new().unwrap();
        let path = directory.path().join("library.db");
        let original = migrator(directory.path(), "SELECT 1;").await;
        let pool = connect_with_migrations(&path, &original).await.unwrap();
        pool.close().await;

        let changed = migrator(directory.path(), "SELECT 2;").await;
        let error =
            connect_with_migrations(&path, &changed).await.unwrap_err();
        assert!(format!("{error:#}").contains("previously applied"));
    }

    /// Missing parent directories are reported without creating them.
    #[tokio::test]
    async fn missing_parent_directory_is_an_error() {
        let directory = TempDir::new().unwrap();
        let path = directory.path().join("missing/library.db");
        let error = connect(&path).await.unwrap_err();
        assert!(error.to_string().contains(&path.display().to_string()));
        assert!(!path.parent().unwrap().exists());
    }

    /// Non-SQLite files are rejected rather than replaced or truncated.
    #[tokio::test]
    async fn invalid_database_file_is_preserved() {
        let directory = TempDir::new().unwrap();
        let path = directory.path().join("library.db");
        fs::write(&path, "not a database").unwrap();
        assert!(connect(&path).await.is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "not a database");
    }
}
