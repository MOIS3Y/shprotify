//! Styled notification host built on the Dioxus Toast primitives.

use std::time::Duration;

use dioxus::prelude::*;
use dioxus_primitives::toast::{
    Toast, ToastCloseButton, ToastContent, ToastDescription, ToastProps,
    ToastPropsWithOwner, ToastProvider as PrimitiveProvider, ToastTitle,
    ToastType,
};

#[css_module("/src/controls/toast/style.css")]
struct Styles;

/// Render notifications above the application and across route changes.
#[component]
pub(crate) fn ToastProvider(children: Element) -> Element {
    rsx! {
        PrimitiveProvider {
            class: Styles::dx_toast_container,
            default_duration: Some(Duration::from_secs(5)),
            max_toasts: 3usize,
            render_toast: move |props: ToastPropsWithOwner| {
                rsx! { StyledToast { ..props } }
            },
            {children}
        }
    }
}

/// Announce errors as alerts and other notifications as status updates.
#[component]
fn StyledToast(props: ToastProps) -> Element {
    let role = if props.toast_type == ToastType::Error {
        "alert"
    } else {
        "status"
    };
    rsx! {
        Toast {
            id: props.id,
            index: props.index,
            title: props.title,
            description: props.description,
            toast_type: props.toast_type,
            on_close: props.on_close,
            permanent: props.permanent,
            duration: props.duration,
            class: Styles::dx_toast,
            ToastContent { class: Styles::dx_toast_content, role,
                ToastTitle { class: Styles::dx_toast_title }
                ToastDescription { class: Styles::dx_toast_description }
            }
            ToastCloseButton { class: Styles::dx_toast_close }
        }
    }
}
