//! Hero backdrop: artwork area with a restrained fade, title block and Play / Details actions.

use dioxus::prelude::*;
use rustflix_domain::input::LayoutMode;
use rustflix_domain::{ItemId, MediaItem};

use crate::components::badge::metadata_labels;
use crate::focus::ids;
use crate::theme;

/// Hero height in logical pixels.
pub const HERO_HEIGHT_PX: u32 = 380;
/// Maximum width of the text column so long titles do not run the full width of the window.
const TEXT_COLUMN_PX: u32 = 620;

/// Cinematic hero for the home screen.
///
/// The fade is the only gradient in the UI: artwork stays readable at the top and the text block
/// sits on a near-opaque wash at the bottom. No preview video plays here.
#[component]
pub fn backdrop(
    item: MediaItem,
    #[props(default)] focus_id: Option<String>,
    #[props(default)] layout: LayoutMode,
    on_play: EventHandler<ItemId>,
    on_details: EventHandler<ItemId>,
) -> Element {
    let hero_style = format!(
        "position:relative;width:100%;height:{height};border-radius:{radius};overflow:hidden;\
         background:{tint};margin-bottom:{margin};",
        height = theme::scale_px(HERO_HEIGHT_PX, layout),
        radius = theme::RADIUS_LG,
        tint = theme::poster_tint(item.id.as_str()),
        margin = theme::space(6),
    );
    let fade_style = format!(
        "position:absolute;left:0;right:0;bottom:0;top:0;{}",
        theme::backdrop_fade()
    );
    let text_column = format!(
        "position:absolute;left:0;bottom:0;padding:{padding};display:flex;\
         flex-direction:column;gap:{gap};max-width:{width}px;",
        padding = theme::scale_px(32, layout),
        gap = theme::space(2),
        width = theme::scale_px(TEXT_COLUMN_PX, layout),
    );
    let title_style = theme::text(theme::FS_DISPLAY, theme::FW_SEMIBOLD, theme::TEXT_PRIMARY);
    let overview_style = format!(
        "{}overflow:hidden;max-height:3.2em;margin:0;",
        theme::text(theme::FS_BODY, theme::FW_REGULAR, theme::TEXT_SECONDARY)
    );
    let badge_row_style = format!("display:flex;flex-direction:row;gap:{};", theme::space(2));
    let actions_style = format!(
        "display:flex;flex-direction:row;gap:{};margin-top:{};align-items:center;",
        theme::space(3),
        theme::space(3)
    );

    let play_focused = focus_id.as_deref() == Some(ids::hero_play().as_str());
    let details_focused = focus_id.as_deref() == Some(ids::hero_details().as_str());
    let play_style = format!(
        "{}{}",
        theme::primary_button(),
        theme::focus_ring(play_focused)
    );
    let details_style = format!(
        "{}{}",
        theme::secondary_button(),
        theme::focus_ring(details_focused)
    );

    let labels = metadata_labels(&item);
    let overview = item.overview.clone().unwrap_or_default();
    let title = item.name.clone();
    let play_id = item.id.clone();
    let details_id = item.id.clone();

    rsx! {
        header { style: "{hero_style}", "aria-label": "Featured item",
            div { style: "{fade_style}" }
            div { style: "{text_column}",
                h1 { style: "{title_style}", "{title}" }
                div { style: "{badge_row_style}",
                    for label in labels {
                        crate::components::badge::badge { key: "{label}", label }
                    }
                }
                if !overview.is_empty() {
                    p { style: "{overview_style}", "{overview}" }
                }
                div { style: "{actions_style}",
                    button {
                        style: "{play_style}",
                        onclick: move |_| on_play.call(play_id.clone()),
                        "Play"
                    }
                    button {
                        style: "{details_style}",
                        onclick: move |_| on_details.call(details_id.clone()),
                        "Details"
                    }
                }
            }
        }
    }
}
