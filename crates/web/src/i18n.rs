//! Compile both locales into the browser bundle. Only parse a locale on
//! first use. Switching language leaves the session and player mounted.

use shprotify_i18n::{Catalog, Language};
use std::sync::OnceLock;

#[cfg(target_arch = "wasm32")]
mod browser;
mod errors;
pub(crate) mod year;
#[cfg(target_arch = "wasm32")]
pub(crate) use browser::{LanguagePicker, init, language};
#[cfg(target_arch = "wasm32")]
pub(crate) use errors::error_message;

macro_rules! resources {
    ($lang:literal) => {
        concat!(
            include_str!(concat!("../locales/", $lang, "/account.ftl")),
            "\n",
            include_str!(concat!("../locales/", $lang, "/admin.ftl")),
            "\n",
            include_str!(concat!("../locales/", $lang, "/audio.ftl")),
            "\n",
            include_str!(concat!("../locales/", $lang, "/common.ftl")),
            "\n",
            include_str!(concat!("../locales/", $lang, "/discovery.ftl")),
            "\n",
            include_str!(concat!("../locales/", $lang, "/favorites.ftl")),
            "\n",
            include_str!(concat!("../locales/", $lang, "/feedback.ftl")),
            "\n",
            include_str!(concat!("../locales/", $lang, "/history.ftl")),
            "\n",
            include_str!(concat!("../locales/", $lang, "/imports.ftl")),
            "\n",
            include_str!(concat!("../locales/", $lang, "/insights.ftl")),
            "\n",
            include_str!(concat!("../locales/", $lang, "/library.ftl")),
            "\n",
            include_str!(concat!("../locales/", $lang, "/metadata.ftl")),
            "\n",
            include_str!(concat!("../locales/", $lang, "/nav.ftl")),
            "\n",
            include_str!(concat!("../locales/", $lang, "/player.ftl")),
            "\n",
            include_str!(concat!("../locales/", $lang, "/playlists.ftl")),
            "\n",
            include_str!(concat!("../locales/", $lang, "/shares.ftl")),
            "\n",
            include_str!(concat!("../locales/", $lang, "/wishlist.ftl")),
            "\n",
        )
    };
}

const EN: &str = resources!("en");
const RU: &str = resources!("ru");

fn catalog(lang: Language) -> &'static Catalog {
    static ENGLISH: OnceLock<Catalog> = OnceLock::new();
    static RUSSIAN: OnceLock<Catalog> = OnceLock::new();
    match lang {
        Language::English => ENGLISH.get_or_init(|| Catalog::new(lang, EN)),
        Language::Russian => RUSSIAN.get_or_init(|| Catalog::new(lang, RU)),
    }
}

/// Prefer the user's language. A missing translation never breaks rendering.
pub(crate) fn label(lang: Language, key: &str) -> Option<&'static str> {
    catalog(lang)
        .text(key)
        .or_else(|| catalog(Language::English).text(key))
}

/// Return a borrowed label for component props and accessibility attributes.
#[cfg(target_arch = "wasm32")]
pub(crate) fn tr(key: &'static str) -> &'static str {
    label(language(), key).unwrap_or(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn translations_match() {
        shprotify_i18n::validate(Language::Russian, EN, RU).unwrap();
        assert_eq!(label(Language::Russian, "language"), Some("Язык"));
        assert_eq!(label(Language::English, "language"), Some("Language"));
    }
}

/// Format complete sentences with named arguments so translations can
/// change word order and select plural forms.
#[cfg(target_arch = "wasm32")]
pub(crate) fn message(
    key: &str,
    args: &shprotify_i18n::FluentArgs<'_>,
) -> String {
    catalog(language())
        .format(key, args)
        .or_else(|| catalog(Language::English).format(key, args))
        .unwrap_or_else(|| key.to_owned())
}

#[cfg(target_arch = "wasm32")]
macro_rules! msg {
    ($key:expr, $($name:literal => $value:expr),+ $(,)?) => {{
        let mut args = shprotify_i18n::FluentArgs::new();
        $(args.set($name, $value);)+
        $crate::i18n::message($key, &args)
    }};
}

#[cfg(target_arch = "wasm32")]
pub(crate) use msg;
