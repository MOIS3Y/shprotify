//! Browser origin, session storage, clipboard, and artwork URLs.

use crate::i18n::tr;
use shprotify_core::{Artwork, Connection, Credential, ServerAddress};

const SESSION_KEY: &str = "shprotify.session";

/// Connect to the current origin and try to restore the tab's credential.
///
/// The boolean indicates an expired or rejected saved credential. A
/// transient failure leaves storage available for a subsequent retry.
///
/// # Errors
///
/// Returns a message for origin, capability, or account lookup failures.
pub(crate) async fn connect() -> Result<(Connection, bool), String> {
    let origin = web_sys::window()
        .and_then(|window| window.location().origin().ok())
        .ok_or(tr("feedback-the-browser-origin-is-unavailable"))?;
    let address: ServerAddress = origin
        .parse()
        .map_err(|_| tr("feedback-the-browser-origin-is-invalid"))?;
    let mut connection = Connection::connect(address)
        .await
        .map_err(|error| crate::i18n::error_message(&error))?;
    let Some(credential) = load_session() else {
        return Ok((connection, false));
    };
    if session_expired(credential.expires_at) {
        return Ok((connection, true));
    }
    match connection.restore_session(credential).await {
        Ok(()) => Ok((connection, false)),
        Err(error) if error.is_unauthorized() => Ok((connection, true)),
        Err(error) => Err(crate::i18n::error_message(&error)),
    }
}

/// Compare a server-issued Unix expiry with the browser wall clock.
pub(crate) fn session_expired(expires_at: i64) -> bool {
    js_sys::Date::now() / 1000.0 >= expires_at as f64
}

/// Start a clipboard write within the current user gesture, if available.
pub(crate) fn write_clipboard(text: &str) -> Option<js_sys::Promise> {
    let window =
        web_sys::window().filter(web_sys::Window::is_secure_context)?;
    let clipboard = window.navigator().clipboard();
    let value: &wasm_bindgen::JsValue = clipboard.as_ref();
    (!value.is_null_or_undefined()).then(|| clipboard.write_text(text))
}

/// Allow an in-memory session when browser storage is blocked.
fn session_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.session_storage().ok()?
}

/// Treat a missing or malformed saved credential as signed out.
fn load_session() -> Option<Credential> {
    let saved = session_storage()?.get_item(SESSION_KEY).ok()??;
    serde_json::from_str(&saved).ok()
}

/// Write or clear the current tab's session storage entry.
///
/// When storage is unavailable, the in-memory connection can still be used.
pub(crate) fn save_session(credential: Option<&Credential>) {
    let Some(storage) = session_storage() else {
        return;
    };
    match credential
        .and_then(|credential| serde_json::to_string(credential).ok())
    {
        Some(saved) => {
            let _ = storage.set_item(SESSION_KEY, &saved);
        }
        None => {
            let _ = storage.remove_item(SESSION_KEY);
        }
    }
}

/// Owns the URL that represents a downloaded cover in the browser.
pub(crate) struct ImageUrl(String);

impl ImageUrl {
    /// Create an object URL using the server-supplied image media type.
    ///
    /// Returns `None` if the browser cannot create the blob or URL.
    pub(crate) fn new(artwork: Artwork) -> Option<Self> {
        let bytes = js_sys::Uint8Array::from(artwork.bytes.as_slice());
        let options = web_sys::BlobPropertyBag::new();
        options.set_type(&artwork.media_type);
        let blob = web_sys::Blob::new_with_u8_slice_sequence_and_options(
            &js_sys::Array::of1(&bytes),
            &options,
        )
        .ok()?;
        Self::from_blob(&blob)
    }

    /// Preview a local file without first copying its bytes into WASM.
    pub(crate) fn from_blob(blob: &web_sys::Blob) -> Option<Self> {
        web_sys::Url::create_object_url_with_blob(blob)
            .ok()
            .map(Self)
    }

    /// Borrow a URL valid for the lifetime of this image.
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl Drop for ImageUrl {
    fn drop(&mut self) {
        let _ = web_sys::Url::revoke_object_url(&self.0);
    }
}
