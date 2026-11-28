//! Empty state for a shelf, grid or queue that legitimately has nothing to show.

use dioxus::prelude::*;

use crate::theme;

/// Quiet empty-state panel: a title, one explanatory line and an optional action.
#[component]
pub fn empty_state(
    title: String,
    body: String,
    #[props(default)] action_label: Option<String>,
    #[props(default)] on_action: EventHandler<()>,
) -> Element {
    let panel_style = format!(
        "display:flex;flex-direction:column;gap:{gap};padding:{padding};background:{surface};\
         border:1px dashed {border};border-radius:{radius};",
        gap = theme::space(2),
        padding = theme::space(5),
        surface = theme::SURFACE,
        border = theme::BORDER_STRONG,
        radius = theme::RADIUS_MD,
    );
    let title_style = theme::text(theme::FS_BODY, theme::FW_MEDIUM, theme::TEXT_PRIMARY);
    let body_style = theme::text(theme::FS_SMALL, theme::FW_REGULAR, theme::TEXT_SECONDARY);
    let action_style = theme::ghost_button();
    let action = action_label.map(|label| {
        rsx! {
            button {
                style: "{action_style}",
                onclick: move |_| on_action.call(()),
                "{label}"
            }
        }
    });

    rsx! {
        div { style: "{panel_style}",
            span { style: "{title_style}", "{title}" }
            span { style: "{body_style}", "{body}" }
            {action}
        }
    }
}
