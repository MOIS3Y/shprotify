//! Shared vinyl artwork and tonearm.

use dioxus::prelude::*;

/// Show the supplied artwork or the app logo. The parent controls motion.
#[component]
pub(crate) fn Turntable(
    #[props(default)] cover: Option<Element>,
    #[props(default)] progress: Option<f64>,
) -> Element {
    rsx! {
        div { class: "turntable", aria_hidden: "true",
            div { class: "turntable-record",
                if let Some(cover) = cover {
                    {cover}
                } else {
                    crate::theme::Logo { size: 40 }
                }
            }
            Tonearm { progress }
        }
    }
}

/// The surrounding record positions the arm and controls its motion.
#[component]
pub(crate) fn Tonearm(#[props(default)] progress: Option<f64>) -> Element {
    rsx! {
        svg { class: "tonearm", view_box: "0 0 212 212", fill: "currentColor",
            g {
                class: "turntable-arm",
                style: progress.map(|p| format!("--track-progress:{p:.6}")),
                circle { cx: "212", cy: "28", r: "15" }
                circle {
                    cx: "212", cy: "28", r: "11",
                    fill: "var(--color-black)",
                }
                path {
                    d: "M212 28L196 90L169 117", fill: "none",
                    stroke: "currentColor", stroke_width: "6",
                }
                circle { cx: "212", cy: "28", r: "6" }
                rect {
                    x: "158", y: "109", width: "28", height: "14",
                    rx: "2", transform: "rotate(-45 172 116)",
                    fill: "var(--color-accent)",
                }
            }
        }
    }
}
