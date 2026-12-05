//! Validated color overrides for the built-in browser client.

use std::{collections::BTreeMap, fmt::Write};

use serde::{Deserialize, Serialize};

/// The configurable roles declared in the browser's palette stylesheet.
const ROLES: &[&str] = &[
    // Application surfaces, typography, and focus.
    "background",
    "surface",
    "text",
    "muted_text",
    "border",
    "link",
    "accent",
    "accent_text",
    "focus",
    "sidebar_focus",
    // Component surfaces, borders, and text states.
    "control_base",
    "canvas",
    "recessed_surface",
    "control_surface",
    "hover_surface",
    "active_surface",
    "control_border",
    "strong_border",
    "component_text",
    "strong_text",
    "action",
    "action_text",
    "subtle_text",
    "control_text",
    "placeholder_text",
    "disabled_text",
    // Feedback states and reactions.
    "success",
    "success_surface",
    "warning",
    "warning_surface",
    "danger",
    "danger_surface",
    "danger_indicator",
    "danger_text",
    "info",
    "info_surface",
    "dislike",
    // Shadows, overlays, and controls on artwork.
    "shadow",
    "scrim",
    "artwork_surface",
    "artwork_text",
    "artwork_action",
    "artwork_action_text",
    "artwork_action_hover",
    // General-purpose color swatches.
    "white",
    "black",
    "gray",
    "red",
    "orange",
    "yellow",
    "lime",
    "green",
    "teal",
    "cyan",
    "blue",
    "indigo",
    "purple",
    "pink",
    "brown",
];

/// Partial palettes for the two color schemes.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct WebPalette {
    light: Palette,
    dark: Palette,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(try_from = "BTreeMap<String, HexColor>")]
struct Palette(BTreeMap<String, HexColor>);

impl TryFrom<BTreeMap<String, HexColor>> for Palette {
    type Error = String;

    fn try_from(colors: BTreeMap<String, HexColor>) -> Result<Self, String> {
        if let Some(role) =
            colors.keys().find(|role| !ROLES.contains(&role.as_str()))
        {
            return Err(format!("Unknown Web palette color {role:?}"));
        }
        Ok(Self(colors))
    }
}

/// A six-digit sRGB color, safe to interpolate into a CSS declaration.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(try_from = "String")]
struct HexColor(String);

impl TryFrom<String> for HexColor {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let valid = value.strip_prefix('#').is_some_and(|hex| {
            hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
        });
        if !valid {
            return Err("Web palette colors must use #RRGGBB");
        }
        Ok(Self(value))
    }
}

impl HexColor {
    /// Pick the foreground with greater sRGB contrast against this color.
    fn contrasting_text(&self) -> Self {
        let luminance: f64 = self.0.as_bytes()[1..]
            .as_chunks::<2>()
            .0
            .iter()
            .zip([0.2126, 0.7152, 0.0722])
            .map(|(hex, weight)| {
                let nibble = |byte: u8| {
                    f64::from(if byte.is_ascii_digit() {
                        byte - b'0'
                    } else {
                        byte.to_ascii_lowercase() - b'a' + 10
                    })
                };
                let value = (16.0 * nibble(hex[0]) + nibble(hex[1])) / 255.0;
                let linear = if value <= 0.04045 {
                    value / 12.92
                } else {
                    ((value + 0.055) / 1.055).powf(2.4)
                };
                weight * linear
            })
            .sum();
        let against_black = (luminance + 0.05) / 0.05;
        let against_white = 1.05 / (luminance + 0.05);
        Self(
            if against_black >= against_white {
                "#000000"
            } else {
                "#ffffff"
            }
            .into(),
        )
    }
}

impl WebPalette {
    /// Generate only the overrides. The CSS bundle provides the defaults.
    pub(crate) fn stylesheet(&self) -> Option<String> {
        if self.light.0.is_empty() && self.dark.0.is_empty() {
            return None;
        }
        let mut css = String::from(":root {\n");
        for (scheme, palette) in [("light", &self.light), ("dark", &self.dark)]
        {
            let colors = palette.with_foregrounds();
            for (name, value) in colors {
                let role = name.replace('_', "-");
                let _ =
                    writeln!(css, "  --palette-{scheme}-{role}: {};", value.0);
            }
        }
        css.push_str(
            "  color-scheme: light dark;\n\
               background-color: light-dark(\n\
                 var(--palette-light-background, transparent),\n\
                 var(--palette-dark-background, transparent)\n\
               );\n}\n",
        );
        Some(css)
    }
}

impl Palette {
    /// Keep a usable default label when an accent or control is overridden.
    fn with_foregrounds(&self) -> BTreeMap<String, HexColor> {
        let mut colors = self.0.clone();
        for (background, foreground) in [
            ("accent", "accent_text"),
            ("action", "action_text"),
            ("danger_surface", "danger_text"),
            ("artwork_surface", "artwork_text"),
            ("artwork_action", "artwork_action_text"),
        ] {
            if let Some(color) = self.0.get(background) {
                colors
                    .entry(foreground.into())
                    .or_insert_with(|| color.contrasting_text());
            }
        }
        colors
    }
}
