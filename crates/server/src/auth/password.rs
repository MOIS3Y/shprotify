//! Salted Argon2id passwords; expensive work never runs on Tokio workers.

use crate::api::error::ApiError;
use anyhow::Context;
use argon2::{Argon2, PasswordHasher, PasswordVerifier, password_hash};
use tokio::sync::{Semaphore, SemaphorePermit};
use zeroize::Zeroizing;

/// Bound memory and blocking tasks, including work outliving cancelled HTTP.
static WORKERS: Semaphore = Semaphore::const_new(2);

/// Maximum UTF-8 password size; input is never silently truncated.
pub(crate) const MAX_BYTES: usize = 1024;

/// Older passwords could contain fewer than 12 characters in 12 bytes.
pub(crate) fn valid_existing(password: &str) -> bool {
    password.len() >= 12 && validate_input(password).is_ok()
}

/// Shared CLI and account password policy failures.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PasswordError {
    #[error("Use at least 12 characters for your password.")]
    TooShort,
    #[error("This password is too long. Try a shorter one.")]
    TooLong,
    #[error("Remove tabs, line breaks and other control characters.")]
    ControlCharacters,
}

/// Check new passwords without trimming or normalizing their contents.
pub(crate) fn validate_new(password: &str) -> Result<(), PasswordError> {
    validate_input(password)?;
    if password.chars().count() < 12 {
        return Err(PasswordError::TooShort);
    }
    Ok(())
}

fn validate_input(password: &str) -> Result<(), PasswordError> {
    if password.len() > MAX_BYTES {
        return Err(PasswordError::TooLong);
    }
    if password.chars().any(char::is_control) {
        return Err(PasswordError::ControlCharacters);
    }
    Ok(())
}

/// Admit HTTP password work without an unbounded queue of secrets.
pub(crate) fn admit() -> Result<SemaphorePermit<'static>, ApiError> {
    WORKERS.try_acquire().map_err(|_| ApiError::TooManyRequests)
}

/// Hash with Argon2id v19, 19 MiB, two passes, one lane and a random salt.
fn encode(password: &str) -> anyhow::Result<String> {
    let hash = Argon2::default()
        .hash_password(password.as_bytes())
        .context("Failed to hash password")?;
    Ok(hash.to_string())
}

/// Hash validated CLI input off-thread, clearing its buffer on completion.
pub(crate) async fn hash(
    password: Zeroizing<String>,
) -> anyhow::Result<String> {
    validate_new(&password)?;
    let permit = WORKERS.acquire().await?;
    hash_admitted(password, permit).await
}

/// Hash input after admission; cancellation does not release worker capacity.
pub(crate) async fn hash_admitted(
    password: Zeroizing<String>,
    permit: SemaphorePermit<'static>,
) -> anyhow::Result<String> {
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        encode(&password)
    })
    .await?
}

/// Verify a snapshot off-thread; unknown accounts still perform Argon2 work.
/// The permit stays with the blocking task if the request is cancelled.
pub(crate) async fn verify(
    password: Zeroizing<String>,
    hash: Option<String>,
    permit: SemaphorePermit<'static>,
) -> anyhow::Result<bool> {
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let Some(hash) = hash else {
            encode(&password)?;
            return Ok(false);
        };
        match Argon2::default().verify_password(password.as_bytes(), &*hash) {
            Ok(()) => Ok(true),
            Err(password_hash::Error::PasswordInvalid) => Ok(false),
            Err(error) => Err(anyhow::Error::new(error)
                .context("Failed to verify stored password")),
        }
    })
    .await?
}

/// Serialize tests that deliberately occupy the process-wide worker budget.
#[cfg(test)]
pub(crate) async fn test_guard() -> tokio::sync::MutexGuard<'static, ()> {
    static TESTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    TESTS.lock().await
}

#[cfg(test)]
mod tests {
    //! Password boundaries and fresh Argon2id salts.

    use super::*;

    /// Password bytes are preserved and invalid input is rejected explicitly.
    #[test]
    fn validates_password_boundaries() {
        for input in ["", "short", "long enough\n", &"a".repeat(1025)] {
            assert!(validate_new(input).is_err());
        }
        for input in ["  some spaces  ", "длинный пароль", &"x".repeat(1024)]
        {
            assert!(validate_new(input).is_ok());
        }
    }

    #[test]
    fn counts_unicode_scalars_but_bounds_utf8_bytes() {
        for ch in ["я", "🎵"] {
            assert!(validate_new(&ch.repeat(11)).is_err());
            assert!(validate_new(&ch.repeat(12)).is_ok());
        }
        assert!(validate_new(&"🎵".repeat(256)).is_ok());
        assert!(validate_new(&"🎵".repeat(257)).is_err());
        assert!(validate_new("long password\t").is_err());
    }

    /// Every encoding has a fresh salt and the selected Argon2id parameters.
    #[tokio::test]
    async fn hashes_use_random_salts() {
        let _guard = test_guard().await;
        let first = hash(Zeroizing::new("a strong password".into()))
            .await
            .unwrap();
        let second = hash(Zeroizing::new("a strong password".into()))
            .await
            .unwrap();
        assert_ne!(first, second);
        assert!(first.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"));
    }
}
