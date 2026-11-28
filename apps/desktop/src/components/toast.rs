//! Toast host: transient confirmations and failures stacked at the bottom-right of the window.

use dioxus::prelude::*;

use crate::data::{ToastKind, ToastMessage};
use crate::theme;

fn kind_style(kind: ToastKind) -> String {
    let accent = match kind {
        ToastKind::Info => theme::TEXT_SECONDARY,
        ToastKind::Success => theme::SUCCESS,
        ToastKind::Error => theme::DANGER,
    };
    format!(
        "background:{elevated};border:1px solid {border};border-left:3px solid {accent};\
         border-radius:{radius};padding:{padding};display:flex;flex-direction:row;\
         align-items:center;gap:{gap};min-width:{width}px;",
        elevated = theme::ELEVATED,
        border = theme::BORDER,
        radius = theme::RADIUS_SM,
        padding = theme::space(3),
        gap = theme::space(3),
        width = 260,
    )
}

/// Renders the current toast stack. Each toast can be dismissed by id.
#[component]
pub fn toast_host(messages: Vec<ToastMessage>, on_dismiss: EventHandler<u64>) -> Element {
    let host_style = format!(
        "position:fixed;right:{inset};bottom:{inset};display:flex;flex-direction:column;\
         gap:{gap};z-index:20;",
        inset = theme::space(5),
        gap = theme::space(2),
    );
    let text_style = theme::text(theme::FS_SMALL, theme::FW_REGULAR, theme::TEXT_PRIMARY);
    let dismiss_style = theme::ghost_button();

    rsx! {
        div { style: "{host_style}", role: "status", "aria-live": "polite",
            for message in messages {
                {
                    let row_style = kind_style(message.kind);
                    let id = message.id;
                    rsx! {
                        div { key: "{id}", style: "{row_style}",
                            span { style: "{text_style}", "{message.text}" }
                            button {
                                style: "{dismiss_style}",
                                onclick: move |_| on_dismiss.call(id),
                                "Dismiss"
                            }
                        }
                    }
                }
            }
        }
    }
}
