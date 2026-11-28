//! Error state for one panel or row.

use dioxus::prelude::*;

use crate::theme;

/// Panel-sized error message with an optional retry action.
///
/// `message` must already be user-facing (`app-core` error `user_message()`), never a raw
/// transport error.
#[component]
pub fn error_state(message: String, #[props(default)] on_retry: EventHandler<()>) -> Element {
    let panel_style = format!(
        "display:flex;flex-direction:column;gap:{gap};padding:{padding};background:{surface};\
         border:1px solid {border};border-radius:{radius};",
        gap = theme::space(2),
        padding = theme::space(3),
        surface = theme::SURFACE,
        border = theme::BORDER,
        radius = theme::RADIUS_MD,
    );
    let text_style = theme::text(theme::FS_SMALL, theme::FW_REGULAR, theme::DANGER);
    let retry_style = theme::ghost_button();

    rsx! {
        div { style: "{panel_style}", role: "alert",
            span { style: "{text_style}", "{message}" }
            button {
                style: "{retry_style}",
                onclick: move |_| on_retry.call(()),
                "Try again"
            }
        }
    }
}
