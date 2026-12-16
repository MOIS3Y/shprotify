//! Local account management and revocable hashed bearer credentials.

use crate::auth::{Role, User};
use serde::Serialize;
use sqlx::{SqliteExecutor, SqlitePool};
use utoipa::ToSchema;

/// Validated editable identity and contact fields.
pub(crate) struct Profile {
    /// Normalized sign-in name.
    pub(crate) name: String,
    /// Given name.
    pub(crate) first_name: Option<String>,
    /// Family name.
    pub(crate) last_name: Option<String>,
    /// Contact email address.
    pub(crate) email: Option<String>,
}

/// Account details visible to the owner and administrators.
#[derive(Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct ManagedUser {
    /// Stable account identity and current role.
    #[serde(flatten)]
    #[sqlx(flatten)]
    pub(crate) user: User,
    /// Given name.
    pub(crate) first_name: Option<String>,
    /// Family name.
    pub(crate) last_name: Option<String>,
    /// Contact email, independent of password login.
    pub(crate) email: Option<String>,
    /// Creation time in Unix seconds, if recorded.
    pub(crate) created_at: Option<i64>,
    /// Latest profile, role or password change in Unix seconds, if recorded.
    pub(crate) updated_at: Option<i64>,
    /// Latest successful password login in Unix seconds, if recorded.
    pub(crate) last_login_at: Option<i64>,
}

macro_rules! managed_columns {
    () => {
        "id, name, role, first_name, last_name, email, \
         created_at, updated_at, last_login_at"
    };
}

/// Create an account and first credential atomically.
pub(crate) async fn create(
    pool: &SqlitePool,
    name: &str,
    digest: &str,
) -> Result<User, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let user: User = sqlx::query_as(
        "INSERT INTO users (name, created_at, updated_at) \
         VALUES (?, unixepoch(), unixepoch()) RETURNING id, name, role",
    )
    .bind(name)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO user_keys (digest, user_id) VALUES (?, ?)")
        .bind(digest)
        .bind(user.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(user)
}

/// Issue an additional credential without replacing identity or preferences.
pub(crate) async fn issue(
    pool: &SqlitePool,
    name: &str,
    digest: &str,
) -> Result<User, super::keys::IssueError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let user: User =
        sqlx::query_as("SELECT id, name, role FROM users WHERE name = ?")
            .bind(name)
            .fetch_one(&mut *tx)
            .await?;
    super::keys::insert(&mut tx, user.id, "CLI key", digest).await?;
    tx.commit().await?;
    Ok(user)
}

/// Revoke all personal keys, retaining password sessions and personal data.
pub(crate) async fn revoke(
    pool: &SqlitePool,
    name: &str,
) -> Result<User, sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let user: User =
        sqlx::query_as("SELECT id, name, role FROM users WHERE name = ?")
            .bind(name)
            .fetch_one(&mut *tx)
            .await?;
    sqlx::query("DELETE FROM user_keys WHERE user_id = ?")
        .bind(user.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(user)
}

/// Resolve a key or unexpired session digest using current account rights.
pub(crate) async fn authenticate<'a>(
    executor: impl SqliteExecutor<'a>,
    digest: &str,
) -> Result<Option<User>, sqlx::Error> {
    sqlx::query_as(
        "SELECT u.id, u.name, u.role FROM users u \
        WHERE u.id IN (SELECT user_id FROM user_keys WHERE digest = ? \
        UNION ALL SELECT user_id FROM user_sessions \
        WHERE digest = ? AND expires_at > unixepoch())",
    )
    .bind(digest)
    .bind(digest)
    .fetch_optional(executor)
    .await
}

/// Reasons a member account could not be deleted.
pub(crate) enum DeleteError {
    /// The caller's credential is no longer active.
    Unauthorized,
    /// The caller no longer has administrator access.
    Forbidden,
    /// The account no longer exists.
    NotFound,
    /// An administrator account cannot be deleted.
    Protected,
    /// The confirmation differs from the current username.
    NameMismatch,
    /// An active download or import still owns work on disk.
    ActiveImports,
    /// The transaction failed in storage.
    Storage(sqlx::Error),
}

impl From<sqlx::Error> for DeleteError {
    fn from(error: sqlx::Error) -> Self {
        Self::Storage(error)
    }
}

/// Delete a member by ID, atomically checking credentials and confirmation.
/// A pending import journal must remain available to the importer.
pub(crate) async fn delete_member(
    pool: &SqlitePool,
    caller_digest: &str,
    id: i64,
    confirmation: &str,
) -> Result<(), DeleteError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let caller = authenticate(&mut *tx, caller_digest)
        .await?
        .ok_or(DeleteError::Unauthorized)?;
    if caller.role != Role::Admin {
        return Err(DeleteError::Forbidden);
    }
    let (name, role): (String, Role) =
        sqlx::query_as("SELECT name, role FROM users WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(DeleteError::NotFound)?;
    if role != Role::Member {
        return Err(DeleteError::Protected);
    }
    if name != confirmation {
        return Err(DeleteError::NameMismatch);
    }
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM download_jobs j WHERE j.user_id = ? AND (\
            j.status IN ('queued', 'running', 'verifying', 'importing') OR \
            EXISTS(SELECT 1 FROM download_imports i WHERE i.job_id = j.id)))",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if active {
        return Err(DeleteError::ActiveImports);
    }
    sqlx::query("DELETE FROM users WHERE id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Change permissions without replacing account, keys, or personal data.
pub(crate) async fn set_role(
    pool: &SqlitePool,
    name: &str,
    role: crate::auth::Role,
) -> Result<User, sqlx::Error> {
    sqlx::query_as(
        "UPDATE users SET role = ?1, \
         updated_at = CASE WHEN role <> ?1 THEN unixepoch() ELSE updated_at END \
         WHERE name = ?2 \
        RETURNING id, name, role",
    )
    .bind(role)
    .bind(name)
    .fetch_one(pool)
    .await
}

/// Create a password account without implicitly issuing a permanent key.
pub(crate) async fn create_password(
    pool: &SqlitePool,
    profile: &Profile,
    role: Role,
    hash: &str,
) -> Result<ManagedUser, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let user: ManagedUser = sqlx::query_as(concat!(
        "INSERT INTO users \
        (name, role, first_name, last_name, email, created_at, updated_at) \
        VALUES (?, ?, ?, ?, ?, unixepoch(), unixepoch()) RETURNING ",
        managed_columns!()
    ))
    .bind(&profile.name)
    .bind(role)
    .bind(&profile.first_name)
    .bind(&profile.last_name)
    .bind(&profile.email)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO user_passwords (user_id, hash) VALUES (?, ?)")
        .bind(user.user.id)
        .bind(hash)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(user)
}

/// Return managed accounts in stable identifier order.
pub(crate) async fn list(
    pool: &SqlitePool,
    limit: i64,
    offset: i64,
) -> Result<Vec<ManagedUser>, sqlx::Error> {
    sqlx::query_as(concat!(
        "SELECT ",
        managed_columns!(),
        " FROM users ORDER BY id LIMIT ? OFFSET ?"
    ))
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
}

/// Read account profile details for a stable account ID.
pub(crate) async fn profile(
    pool: &SqlitePool,
    id: i64,
) -> Result<Option<ManagedUser>, sqlx::Error> {
    sqlx::query_as(concat!(
        "SELECT ",
        managed_columns!(),
        " FROM users WHERE id = ?"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await
}

/// Read the optional email and private avatar preference.
pub(crate) async fn avatar(
    pool: &SqlitePool,
    id: i64,
) -> Result<Option<(Option<String>, bool)>, sqlx::Error> {
    sqlx::query_as("SELECT email,gravatar_enabled FROM users WHERE id=?")
        .bind(id)
        .fetch_optional(pool)
        .await
}

/// Change avatar consent only while the intended account has an email.
pub(crate) async fn set_gravatar(
    pool: &SqlitePool,
    id: i64,
    enabled: bool,
) -> Result<Option<(Option<String>, bool)>, sqlx::Error> {
    sqlx::query_as(
        "UPDATE users SET gravatar_enabled=?
         WHERE id=? AND (NOT ? OR length(trim(email))>0)
         RETURNING email,gravatar_enabled",
    )
    .bind(enabled)
    .bind(id)
    .bind(enabled)
    .fetch_optional(pool)
    .await
}

/// A user may update only contact fields. Never write the username or role
/// from a potentially stale session. Email changes reset Gravatar via trigger.
pub(crate) async fn update_contact(
    pool: &SqlitePool,
    id: i64,
    first: Option<&str>,
    last: Option<&str>,
    email: Option<&str>,
) -> Result<ManagedUser, sqlx::Error> {
    sqlx::query_as(concat!(
        "UPDATE users SET first_name = ?1, last_name = ?2, email = ?3,
         updated_at = CASE WHEN first_name IS NOT ?1 OR last_name IS NOT ?2
            OR email IS NOT ?3 THEN unixepoch() ELSE updated_at END
         WHERE id = ?4 RETURNING ",
        managed_columns!()
    ))
    .bind(first)
    .bind(last)
    .bind(email)
    .bind(id)
    .fetch_one(pool)
    .await
}

/// Save one edit atomically, including optional permissions and password.
pub(crate) async fn update_profile(
    pool: &SqlitePool,
    id: i64,
    profile: &Profile,
    role: Option<Role>,
    password_hash: Option<&str>,
) -> Result<ManagedUser, sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let account: ManagedUser = sqlx::query_as(concat!(
        "UPDATE users SET name = ?1, first_name = ?2, last_name = ?3, \
         email = ?4, role = COALESCE(?5, role), \
         updated_at = CASE WHEN name IS NOT ?1 OR first_name IS NOT ?2 \
            OR last_name IS NOT ?3 OR email IS NOT ?4 \
            OR role IS NOT COALESCE(?5, role) OR ?6 \
            THEN unixepoch() ELSE updated_at END \
         WHERE id = ?7 RETURNING ",
        managed_columns!()
    ))
    .bind(&profile.name)
    .bind(&profile.first_name)
    .bind(&profile.last_name)
    .bind(&profile.email)
    .bind(role)
    .bind(password_hash.is_some())
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if let Some(hash) = password_hash {
        super::sessions::replace_password(&mut tx, id, hash).await?;
    }
    tx.commit().await?;
    Ok(account)
}

/// Find an account by stable identifier, without password or token material.
pub(crate) async fn find(
    pool: &SqlitePool,
    id: i64,
) -> Result<Option<User>, sqlx::Error> {
    sqlx::query_as("SELECT id, name, role FROM users WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
}

/// Set the current role; local operator access can recover the last admin.
pub(crate) async fn set_role_by_id(
    pool: &SqlitePool,
    id: i64,
    role: Role,
) -> Result<User, sqlx::Error> {
    sqlx::query_as(
        "UPDATE users SET role = ?1, \
         updated_at = CASE WHEN role <> ?1 THEN unixepoch() ELSE updated_at END \
         WHERE id = ?2 RETURNING id, name, role",
    )
    .bind(role)
    .bind(id)
    .fetch_one(pool)
    .await
}

/// Issue a personal key atomically for an existing stable account identity.
pub(crate) async fn issue_by_id(
    pool: &SqlitePool,
    id: i64,
    name: &str,
    digest: &str,
) -> Result<User, super::keys::IssueError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let user: User =
        sqlx::query_as("SELECT id, name, role FROM users WHERE id = ?")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    super::keys::insert(&mut tx, user.id, name, digest).await?;
    tx.commit().await?;
    Ok(user)
}

/// Revoke all personal keys for an existing account, retaining its sessions.
pub(crate) async fn revoke_by_id(
    pool: &SqlitePool,
    id: i64,
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let _: i64 = sqlx::query_scalar("SELECT id FROM users WHERE id = ?")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM user_keys WHERE user_id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    //! Atomic key creation, uniqueness, and database credential hygiene.

    use super::*;

    /// A failed password insert rolls back account identity and permissions.
    #[tokio::test]
    async fn password_account_creation_is_atomic_and_does_not_issue_keys() {
        let directory = tempfile::tempdir().unwrap();
        let pool = crate::db::connect(&directory.path().join("catalog.db"))
            .await
            .unwrap();
        sqlx::query(
            "CREATE TRIGGER reject_password BEFORE INSERT ON user_passwords \
            WHEN new.hash = 'reject' BEGIN \
            SELECT RAISE(ABORT, 'fixture failure'); END",
        )
        .execute(&pool)
        .await
        .unwrap();
        let profile = Profile {
            name: "alice".into(),
            first_name: None,
            last_name: None,
            email: None,
        };
        assert!(
            create_password(&pool, &profile, Role::Admin, "reject")
                .await
                .is_err()
        );
        assert!(list(&pool, 50, 0).await.unwrap().is_empty());
        let alice = create_password(&pool, &profile, Role::Member, "hash")
            .await
            .unwrap();
        assert_eq!(
            find(&pool, alice.user.id).await.unwrap().unwrap().role,
            Role::Member
        );
        let keys: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM user_keys")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(keys, 0);
        assert!(
            create_password(&pool, &profile, Role::Admin, "other")
                .await
                .is_err()
        );
        assert_eq!(list(&pool, 50, 0).await.unwrap().len(), 1);
        let hash: String = sqlx::query_scalar(
            "SELECT hash FROM user_passwords WHERE user_id = ?",
        )
        .bind(alice.user.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(hash, "hash");
        assert!(list(&pool, 1, 1).await.unwrap().is_empty());
        pool.close().await;
    }

    /// Key failures leave no partial account; duplicate names stay unique.
    #[tokio::test]
    async fn stores_only_hashes_and_rolls_back_failed_account_creation() {
        let directory = tempfile::tempdir().unwrap();
        let pool = crate::db::connect(&directory.path().join("catalog.db"))
            .await
            .unwrap();
        let token = crate::auth::token().unwrap();
        let hash = crate::auth::digest(&token);
        create(&pool, "alice", &hash).await.unwrap();
        assert!(
            create(&pool, "alice", &crate::auth::digest("other"))
                .await
                .is_err()
        );
        assert!(create(&pool, "bob", &hash).await.is_err());
        let accounts: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(accounts, 1);
        let stored: String =
            sqlx::query_scalar("SELECT digest FROM user_keys")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(stored, hash);
        assert_ne!(stored, token);
        assert!(revoke(&pool, "missing").await.is_err());
        assert!(authenticate(&pool, &hash).await.unwrap().is_some());
        pool.close().await;
    }
}
