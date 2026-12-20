//! Private credentials for user-authorized ListenBrainz lookups.

use sqlx::SqlitePool;
use zeroize::Zeroizing;

/// Account status never selects the credential itself.
pub(crate) async fn connected(
    pool: &SqlitePool,
    user: i64,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM user_integrations
        WHERE user_id = ? AND provider = 'listenbrainz')",
    )
    .bind(user)
    .fetch_one(pool)
    .await
}

/// Only the account's own refresh may read its upstream token.
pub(crate) async fn token(
    pool: &SqlitePool,
    user: i64,
) -> sqlx::Result<Option<Zeroizing<String>>> {
    sqlx::query_scalar(
        "SELECT token FROM user_integrations
        WHERE user_id = ? AND provider = 'listenbrainz'",
    )
    .bind(user)
    .fetch_optional(pool)
    .await
    .map(|t| t.map(Zeroizing::new))
}

/// Recheck the session after remote validation. Logout or a password
/// change during the request must prevent the credential from being saved.
pub(crate) async fn save(
    pool: &SqlitePool,
    session: &str,
    token: &str,
) -> sqlx::Result<bool> {
    let result = sqlx::query(
        "INSERT INTO user_integrations(user_id, provider, token)
        SELECT user_id, 'listenbrainz', ? FROM user_sessions
        WHERE digest = ? AND expires_at > unixepoch()
        ON CONFLICT(user_id, provider) DO UPDATE SET
            token = excluded.token, updated_at = unixepoch()",
    )
    .bind(token)
    .bind(session)
    .execute(pool)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// Disconnect locally even if the administrator disabled the provider.
pub(crate) async fn disconnect(
    pool: &SqlitePool,
    user: i64,
) -> sqlx::Result<()> {
    sqlx::query(
        "DELETE FROM user_integrations
        WHERE user_id = ? AND provider = 'listenbrainz'",
    )
    .bind(user)
    .execute(pool)
    .await?;
    Ok(())
}
