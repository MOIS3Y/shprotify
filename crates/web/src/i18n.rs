//! Compile both locales into the browser bundle. Only parse a locale on
//! first use. Switching language leaves the session and player mounted.

use shprotify_i18n::{Catalog, Language};
use std::sync::OnceLock;

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(target_arch = "wasm32")]
pub(crate) use browser::{LanguagePicker, init, language};

macro_rules! resources {
    ($lang:literal) => {
        concat!(
            include_str!(concat!("../locales/", $lang, "/common.ftl")),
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
fn label(lang: Language, key: &str) -> Option<&'static str> {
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
