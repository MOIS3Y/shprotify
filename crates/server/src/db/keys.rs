//! Permanent credentials. Only the digest is stored, never the secret.

use serde::Serialize;
use sqlx::{SqliteConnection, SqlitePool};
use utoipa::ToSchema;

/// Safe to list even after initial delivery.
#[derive(Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct PersonalKey {
    id: i64,
    name: String,
    /// Unix seconds, unknown for keys issued before timestamps were recorded.
    created_at: Option<i64>,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum IssueError {
    #[error("The password session has ended")]
    Expired,
    #[error("An account can have at most 10 API keys")]
    Limit,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Apply the same limit to CLI, administrator and self-service issuance.
/// The count and write share one statement, even for concurrent requests.
pub(super) async fn insert(
    connection: &mut SqliteConnection,
    user: i64,
    name: &str,
    digest: &str,
) -> Result<PersonalKey, IssueError> {
    sqlx::query_as(
        "INSERT INTO user_keys (user_id, name, digest)
         SELECT ?1, ?2, ?3
         WHERE (SELECT COUNT(*) FROM user_keys WHERE user_id = ?1) < 10
         RETURNING id, name, created_at",
    )
    .bind(user)
    .bind(name)
    .bind(digest)
    .fetch_optional(connection)
    .await?
    .ok_or(IssueError::Limit)
}

/// A concurrent logout or password reset invalidates password verification.
pub(crate) async fn issue(
    pool: &SqlitePool,
    session: &str,
    name: &str,
    digest: &str,
) -> Result<PersonalKey, IssueError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let user = sqlx::query_scalar(
        "SELECT user_id FROM user_sessions
         WHERE digest = ? AND expires_at > unixepoch()",
    )
    .bind(session)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(IssueError::Expired)?;
    let key = insert(&mut tx, user, name, digest).await?;
    tx.commit().await?;
    Ok(key)
}

/// List the owner's keys, newest first.
pub(crate) async fn list(
    pool: &SqlitePool,
    user: i64,
) -> Result<Vec<PersonalKey>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, name, created_at FROM user_keys
         WHERE user_id = ? ORDER BY id DESC",
    )
    .bind(user)
    .fetch_all(pool)
    .await
}

/// A foreign ID is indistinguishable from an absent key.
pub(crate) async fn revoke(
    pool: &SqlitePool,
    user: i64,
    id: i64,
) -> Result<bool, sqlx::Error> {
    Ok(
        sqlx::query("DELETE FROM user_keys WHERE user_id = ? AND id = ?")
            .bind(user)
            .bind(id)
            .execute(pool)
            .await?
            .rows_affected()
            == 1,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{auth, db};

    /// Keep existing keys on upgrade, including their parent digests.
    #[tokio::test]
    async fn upgrades_keys_and_enforces_limit_across_issuers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        let old = sqlx::migrate::Migrator::with_migrations(
            db::MIGRATOR
                .iter()
                .filter(|m| m.version < 11)
                .cloned()
                .collect(),
        );
        let pool = db::connect_with_migrations(&path, &old).await.unwrap();
        let digest = auth::digest("old");
        let user = db::users::create(&pool, "alice", &digest).await.unwrap();
        pool.close().await;
        let pool = db::connect(&path).await.unwrap();
        let legacy = list(&pool, user.id).await.unwrap();
        assert_eq!(legacy.len(), 1);
        assert_eq!(legacy[0].created_at, None);
        assert!(
            db::users::authenticate(&pool, &digest)
                .await
                .unwrap()
                .is_some()
        );
        for i in 1..10 {
            db::users::issue(&pool, "alice", &auth::digest(&i.to_string()))
                .await
                .unwrap();
        }
        let next = auth::digest("next");
        assert!(matches!(
            db::users::issue_by_id(&pool, user.id, "Client", &next).await,
            Err(IssueError::Limit)
        ));
        assert!(revoke(&pool, user.id, legacy[0].id).await.unwrap());
        db::users::issue_by_id(&pool, user.id, "Client", &next)
            .await
            .unwrap();
        assert_eq!(list(&pool, user.id).await.unwrap().len(), 10);
        assert!(matches!(
            issue(&pool, "revoked", "TUI", &next).await,
            Err(IssueError::Expired)
        ));
        assert!(
            !db::sessions::change_password(&pool, "revoked", "invalid")
                .await
                .unwrap()
        );
    }
}
