//! Modal dialog used for confirmations and the settings sub-panels.

use dioxus::prelude::*;

use crate::theme;

/// Centred modal over a scrim.
///
/// Renders nothing when `open` is false so the caller can keep the markup in place. Focus inside
/// the dialog is owned by the caller's focus graph.
#[component]
pub fn dialog(
    open: bool,
    title: String,
    children: Element,
    #[props(default)] confirm_label: Option<String>,
    #[props(default)] on_dismiss: EventHandler<()>,
    #[props(default)] on_confirm: EventHandler<()>,
) -> Element {
    if !open {
        return rsx! {};
    }

    let scrim_style = "position:fixed;left:0;top:0;right:0;bottom:0;\
         background:rgba(4, 6, 8, 0.72);display:flex;align-items:center;\
         justify-content:center;z-index:10;";
    let panel_style = format!(
        "{elevated}display:flex;flex-direction:column;gap:{gap};padding:{padding};\
         width:{width}px;border:1px solid {border};",
        elevated = theme::elevated(),
        gap = theme::space(3),
        padding = theme::space(5),
        width = 480,
        border = theme::BORDER_STRONG,
    );
    let title_style = theme::text(theme::FS_HEADING, theme::FW_SEMIBOLD, theme::TEXT_PRIMARY);
    let body_style = theme::text(theme::FS_BODY, theme::FW_REGULAR, theme::TEXT_SECONDARY);
    let actions_style = format!(
        "display:flex;flex-direction:row;justify-content:flex-end;gap:{};",
        theme::space(2)
    );
    let dismiss_style = theme::ghost_button();
    let confirm_style = theme::primary_button();
    let confirm = confirm_label.map(|label| {
        rsx! {
            button {
                style: "{confirm_style}",
                onclick: move |_| on_confirm.call(()),
                "{label}"
            }
        }
    });

    rsx! {
        div { style: "{scrim_style}", role: "presentation",
            div { style: "{panel_style}", role: "dialog", "aria-modal": "true", "aria-label": "{title}",
                h2 { style: "{title_style}", "{title}" }
                div { style: "{body_style}", {children} }
                div { style: "{actions_style}",
                    button {
                        style: "{dismiss_style}",
                        onclick: move |_| on_dismiss.call(()),
                        "Close"
                    }
                    {confirm}
                }
            }
        }
    }
}
