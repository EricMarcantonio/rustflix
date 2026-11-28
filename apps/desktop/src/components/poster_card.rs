//! Poster card: artwork placeholder, title, subtitle, optional resume progress, focus ring.

use dioxus::prelude::*;
use rustflix_domain::input::LayoutMode;
use rustflix_domain::{ItemId, MediaItem};

use crate::theme;

/// Width of one poster in logical pixels.
pub const POSTER_WIDTH_PX: u32 = 150;
/// Height of one poster in logical pixels (2:3 aspect).
pub const POSTER_HEIGHT_PX: u32 = 225;

/// A single catalogue card.
///
/// The artwork itself comes from the API/storage layers later; until then the card renders a
/// deterministic tinted block derived from the item id, so no fake imagery is shipped.
#[component]
pub fn poster_card(
    item: MediaItem,
    #[props(default)] focused: bool,
    #[props(default)] layout: LayoutMode,
    #[props(default)] show_progress: bool,
    on_select: EventHandler<ItemId>,
) -> Element {
    let card_style = format!(
        "display:flex;flex-direction:column;gap:{gap};padding:0;background:transparent;\
         border:none;border-radius:{radius};cursor:pointer;text-align:left;width:{width}px;{ring}",
        gap = theme::space(2),
        radius = theme::RADIUS_MD,
        width = theme::scale_px(POSTER_WIDTH_PX, layout),
        ring = theme::focus_ring(focused),
    );
    let poster_style = format!(
        "display:flex;align-items:flex-end;justify-content:flex-start;\
         height:{height};border-radius:{radius};padding:{padding};\
         background:{tint};border:1px solid {border};overflow:hidden;",
        height = theme::scale_px(POSTER_HEIGHT_PX, layout),
        radius = theme::RADIUS_MD,
        padding = theme::space(2),
        tint = theme::poster_tint(item.id.as_str()),
        border = theme::BORDER,
    );
    let watermark_style = format!(
        "{}letter-spacing:0.18em;text-transform:uppercase;opacity:0.55;",
        theme::text(theme::FS_CAPTION, theme::FW_SEMIBOLD, theme::TEXT_SECONDARY)
    );
    let title_style = format!(
        "{}{}",
        theme::text(theme::FS_BODY, theme::FW_MEDIUM, theme::TEXT_PRIMARY),
        theme::truncate()
    );
    let subtitle_style = format!(
        "{}{}",
        theme::text(theme::FS_SMALL, theme::FW_REGULAR, theme::TEXT_SECONDARY),
        theme::truncate()
    );
    let track_style = format!("{}margin-top:{};", theme::progress_track(), theme::space(1));

    let subtitle = item.subtitle_line();
    let watermark = item.kind.as_str();
    let fraction = item.progress_fraction();
    let progress = fraction.map(|fraction| {
        let fill = theme::progress_fill(fraction);
        rsx! {
            div { style: "{track_style}", role: "progressbar",
                div { style: "{fill}" }
            }
        }
    });
    let id = item.id.clone();
    let name = item.name.clone();

    rsx! {
        button {
            style: "{card_style}",
            "aria-label": "{name}",
            onclick: move |_| on_select.call(id.clone()),
            div { style: "{poster_style}",
                span { style: "{watermark_style}", "{watermark}" }
            }
            div { style: "{title_style}", "{name}" }
            if !subtitle.is_empty() {
                div { style: "{subtitle_style}", "{subtitle}" }
            }
            if show_progress {
                {progress}
            }
        }
    }
}
