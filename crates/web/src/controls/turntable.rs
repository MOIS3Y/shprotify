//! Decorative record player shared by sign-in and missing pages.

use dioxus::prelude::*;

/// Render the same disc and tonearm at either size. The page controls motion.
#[component]
pub(crate) fn Turntable() -> Element {
    rsx! {
        div { class: "turntable", aria_hidden: "true",
            div { class: "turntable-record",
                crate::theme::Logo { size: 40 }
            }
            svg { view_box: "0 0 212 212", fill: "currentColor",
                g { class: "turntable-arm",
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
}
