//! Bounded, fixed-origin requests for opted-in account avatars.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::body::Bytes;
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex, Semaphore};

use crate::library::artwork;

use super::Transport;

const MAX_BYTES: usize = 64 * 1024;
const CACHE_LIMIT: usize = 128;

/// A Gravatar client with a bounded in-memory image cache.
#[derive(Clone)]
pub(crate) struct Gravatar {
    client: reqwest::Client,
    cache: Arc<Mutex<HashMap<String, CachedAvatar>>>,
    requests: Arc<Semaphore>,
}

/// Validated image bytes with the detected media type.
pub(crate) type Image = (&'static str, Bytes);

struct CachedAvatar {
    expires: Instant,
    image: Option<Image>,
}

impl Gravatar {
    /// Build the fixed-origin client and initialize the memory cache.
    pub(crate) fn new() -> Result<Self, reqwest::Error> {
        Ok(Self {
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .timeout(Duration::from_secs(4))
                .build()?,
            cache: Default::default(),
            requests: Arc::new(Semaphore::new(4)),
        })
    }

    /// Fetch or reuse an image for a consenting email address.
    pub(crate) async fn image(&self, email: &str) -> Option<Image> {
        let hash = email_hash(email);
        {
            let cache = self.cache.lock().await;
            if let Some(item) = cache.get(&hash)
                && item.expires > Instant::now()
            {
                return item.image.clone();
            }
        }
        let _slot = self.requests.try_acquire().ok()?;
        let image = self.fetch(&hash).await;
        let mut cache = self.cache.lock().await;
        let now = Instant::now();
        cache.retain(|_, item| item.expires > now);
        if cache.len() >= CACHE_LIMIT
            && let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, item)| item.expires)
                .map(|(key, _)| key.clone())
        {
            cache.remove(&oldest);
        }
        let ttl = if image.is_some() { 3600 } else { 60 };
        cache.insert(
            hash,
            CachedAvatar {
                expires: now + Duration::from_secs(ttl),
                image: image.clone(),
            },
        );
        image
    }

    async fn fetch(&self, hash: &str) -> Option<Image> {
        let response = self
            .client
            .get(format!("https://gravatar.com/avatar/{hash}"))
            .query(&[("s", "128"), ("d", "404"), ("r", "g")])
            .send()
            .await
            .ok()?;
        let data = Transport::bytes(response, MAX_BYTES).await.ok()?;
        let image =
            tokio::task::spawn_blocking(move || artwork::validate(data))
                .await
                .ok()?
                .ok()?;
        Some((image.mime, Bytes::from(image.data)))
    }
}

fn email_hash(email: &str) -> String {
    Sha256::digest(email.trim().to_lowercase().as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_uses_normalized_email() {
        let hash = email_hash("  MyEmailAddress@example.com  ");
        assert_eq!(
            hash,
            "84059b07d4be67b806386c0aad8070a23f18836bbaae342275dc0a83414c32ee"
        );
    }
}
