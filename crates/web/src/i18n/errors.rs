//! Map stable API identifiers to messages without parsing English prose.

use super::{Language, label};
use shprotify_core::Error;

#[cfg(target_arch = "wasm32")]
pub(crate) fn error_message(error: &Error) -> String {
    describe(super::language(), error)
}

/// Domain reasons carry more information than generic HTTP codes. Preserve
/// detailed server diagnostics when there is no corresponding translation.
fn describe(lang: Language, error: &Error) -> String {
    let key = match error {
        Error::Http(api) => {
            return http_message(
                lang,
                api.reason(),
                api.code(),
                api.status().as_u16(),
                api.message(),
            );
        }
        Error::Timeout => "error-timeout",
        Error::Transport | Error::ClientInit => "error-transport",
        Error::SignInRequired => "error-unauthorized",
        Error::PlaylistChanged => "error-playlist-version-conflict",
        _ => return error.to_string(),
    };
    label(lang, key)
        .map(str::to_owned)
        .unwrap_or_else(|| error.to_string())
}

fn http_message(
    lang: Language,
    reason: Option<&str>,
    code: Option<&str>,
    status: u16,
    detail: Option<&str>,
) -> String {
    let translated = |id: &str| {
        label(lang, &format!("error-{}", id.replace(['.', '_'], "-")))
    };
    if let Some(text) = reason.and_then(translated) {
        return text.into();
    }
    let fallback = match status {
        400 => "bad_request",
        401 => "unauthorized",
        403 => "forbidden",
        404 => "not_found",
        409 => "conflict",
        413 => "payload_too_large",
        415 => "unsupported_media_type",
        429 => "too_many_requests",
        500..=599 => "internal_error",
        _ => "request",
    };
    let text = code.and_then(translated).or_else(|| translated(fallback));
    if let Some(detail) = detail.filter(|s| !s.is_empty()) {
        if lang == Language::English || text.is_none() {
            return detail.into();
        }
        if reason.is_some() || matches!(status, 400 | 409 | 422) {
            return format!("{} · {detail}", text.unwrap_or_default());
        }
    }
    text.unwrap_or("HTTP error").into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prefer_reasons_and_keep_unknown_diagnostics() {
        let ru = Language::Russian;
        assert_eq!(
            http_message(
                ru,
                Some("account.username_taken"),
                Some("conflict"),
                409,
                None
            ),
            label(ru, "error-account-username-taken").unwrap()
        );
        assert_eq!(
            http_message(ru, None, None, 404, None),
            label(ru, "error-not-found").unwrap()
        );
        assert!(
            http_message(
                ru,
                Some("future"),
                Some("conflict"),
                409,
                Some("details")
            )
            .contains("details")
        );
        assert_eq!(
            describe(ru, &Error::Timeout),
            label(ru, "error-timeout").unwrap()
        );
    }
}
