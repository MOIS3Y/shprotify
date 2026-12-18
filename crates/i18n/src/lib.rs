//! Fluent messages shared by Shprotify clients.
//!
//! Each client adds its own resources and chooses how to persist a locale.
//! Keep the English catalog available for missing or malformed translations.

use fluent_bundle::{FluentResource, concurrent::FluentBundle};
use fluent_syntax::ast::{Entry, PatternElement};
use unic_langid::LanguageIdentifier;

pub use fluent_bundle::FluentArgs;

/// Supported UI languages. English is the reference catalog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    English,
    Russian,
}

impl Language {
    /// Match regional variants such as ru-RU without guessing a language
    /// from a time zone. Unknown tags leave the choice to the caller.
    pub fn from_tag(tag: &str) -> Option<Self> {
        match tag.parse::<LanguageIdentifier>().ok()?.language.as_str() {
            "en" => Some(Self::English),
            "ru" => Some(Self::Russian),
            _ => None,
        }
    }

    /// Stable language tag for storage and accessibility metadata.
    pub fn tag(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Russian => "ru",
        }
    }

    fn shared(self) -> &'static str {
        match self {
            Self::English => concat!(
                include_str!("../locales/en/errors.ftl"),
                "\n",
                include_str!("../locales/en/achievements.ftl"),
                "\n",
                include_str!("../locales/en/year.ftl")
            ),
            Self::Russian => concat!(
                include_str!("../locales/ru/errors.ftl"),
                "\n",
                include_str!("../locales/ru/achievements.ftl"),
                "\n",
                include_str!("../locales/ru/year.ftl")
            ),
        }
    }
}

/// A parsed set of shared and application-specific messages for one locale.
pub struct Catalog(FluentBundle<FluentResource>);

impl Catalog {
    /// Parse resources once. Retain valid messages even if a translation
    /// file is damaged. Tests validate every resource before distribution.
    pub fn new(language: Language, client: &str) -> Self {
        let locale = language.tag().parse().unwrap_or_default();
        let mut bundle = FluentBundle::new_concurrent(vec![locale]);
        for source in [language.shared(), client] {
            let resource = FluentResource::try_new(source.to_owned())
                .unwrap_or_else(|(partial, _)| partial);
            let _ = bundle.add_resource(resource);
        }
        Self(bundle)
    }

    /// Borrow a plain label without allocating on each render.
    pub fn text(&self, key: &str) -> Option<&str> {
        let value = self.0.get_message(key)?.value()?;
        match value.elements.as_slice() {
            [PatternElement::TextElement { value }] => Some(value),
            _ => None,
        }
    }

    /// Format a complete message. Return None on missing arguments or
    /// resolution errors so the caller can try its fallback language.
    pub fn format(&self, key: &str, args: &FluentArgs<'_>) -> Option<String> {
        let value = self.0.get_message(key)?.value()?;
        let mut errors = Vec::new();
        let result = self.0.format_pattern(value, Some(args), &mut errors);
        errors.is_empty().then(|| result.into_owned())
    }
}

/// Validate both common and client resources with the same parser as the UI.
/// Used by client tests to catch collisions and changed arguments across files.
///
/// # Errors
///
/// Reports syntax errors, duplicate keys and differences from English.
pub fn validate(
    language: Language,
    english: &str,
    translation: &str,
) -> Result<(), String> {
    let source = keys(Language::English, english)?;
    let target = keys(language, translation)?;
    let differences: Vec<_> = source
        .keys()
        .chain(target.keys())
        .filter(|key| source.get(*key) != target.get(*key))
        .collect();
    if differences.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "Missing, extra or mismatched messages: {differences:?}"
        ))
    }
}

use std::collections::{BTreeMap, BTreeSet};

/// Compare variables independently of plural form count and word order.
fn keys(
    language: Language,
    client: &str,
) -> Result<BTreeMap<String, BTreeSet<String>>, String> {
    let mut keys = BTreeMap::new();
    for source in [language.shared(), client] {
        let resource = FluentResource::try_new(source.to_owned())
            .map_err(|(_, errors)| format!("{errors:?}"))?;
        for entry in resource.entries() {
            let Entry::Message(message) = entry else {
                continue;
            };
            let id = message.id.name;
            let mut vars = BTreeSet::new();
            let value = message
                .value
                .as_ref()
                .ok_or_else(|| format!("Empty message: {id}"))?;
            variables(value, &mut vars)?;
            if keys.insert(id.to_owned(), vars).is_some() {
                return Err(format!("Duplicate message: {id}"));
            }
        }
    }
    Ok(keys)
}

/// This project uses standalone messages with variables and selectors.
/// Reject unsupported expressions rather than overlooking a variable.
fn variables(
    value: &fluent_syntax::ast::Pattern<&str>,
    vars: &mut BTreeSet<String>,
) -> Result<(), String> {
    use fluent_syntax::ast::{Expression, InlineExpression};
    for part in &value.elements {
        let PatternElement::Placeable { expression } = part else {
            continue;
        };
        let expr = match expression {
            Expression::Inline(expr) => expr,
            Expression::Select { selector, variants } => {
                for variant in variants {
                    variables(&variant.value, vars)?;
                }
                selector
            }
        };
        match expr {
            InlineExpression::VariableReference { id } => {
                vars.insert(id.name.to_owned());
            }
            InlineExpression::StringLiteral { .. }
            | InlineExpression::NumberLiteral { .. } => {}
            _ => return Err(format!("Unsupported expression: {expr:?}")),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_catalogs_match() {
        validate(Language::Russian, "", "").unwrap();
        assert_eq!(Language::from_tag("ru-KZ"), Some(Language::Russian));
        assert_eq!(Language::from_tag("de-DE"), None);
    }

    #[test]
    fn rejects_conflicts_and_argument_drift() {
        for value in ["a = bad\na = worse", "a = { $other }", "a = {", ""] {
            assert!(validate(Language::Russian, "a = { $n }", value).is_err());
        }
    }

    #[test]
    fn russian_repeat_cards_use_the_same_plural_with_or_without_artist() {
        let catalog = Catalog::new(Language::Russian, "");
        for (plays, unit) in [
            (1, "раз"),
            (2, "раза"),
            (5, "раз"),
            (12, "раз"),
            (21, "раз"),
            (22, "раза"),
        ] {
            let mut args = FluentArgs::new();
            args.set("plays", plays);
            args.set("artist", "Сова");
            for key in ["year-repeat-caption", "year-repeat-artist"] {
                let text = catalog.format(key, &args).unwrap();
                let mut words = text.split(|c: char| !c.is_alphabetic());
                assert!(words.any(|word| word == unit), "{text}");
            }
        }
    }

    #[test]
    fn russian_plurals_and_missing_arguments() {
        let catalog = Catalog::new(
            Language::Russian,
            "tracks = { $n ->\n [one] трек\n [few] трека\n *[many] треков\n}",
        );
        assert!(catalog.format("tracks", &FluentArgs::new()).is_none());
        for (n, expected) in [
            (0, "треков"),
            (1, "трек"),
            (2, "трека"),
            (11, "треков"),
            (21, "трек"),
            (24, "трека"),
        ] {
            let mut args = FluentArgs::new();
            args.set("n", n);
            assert_eq!(
                catalog.format("tracks", &args).as_deref(),
                Some(expected)
            );
        }
    }
}
