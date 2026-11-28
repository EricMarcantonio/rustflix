//! Media row: section heading plus a horizontal scroller of poster cards, with its own
//! loading / error / empty states.

use dioxus::prelude::*;
use rustflix_domain::input::LayoutMode;
use rustflix_domain::{ItemId, MediaItem};

use crate::components::empty_state::empty_state;
use crate::components::error_state::error_state;
use crate::components::loading_skeleton::loading_skeleton;
use crate::components::poster_card::poster_card;
use crate::data::Loadable;
use crate::focus::{ids, ROW_CARD_LIMIT};
use crate::theme;

/// Number of skeleton cards shown while a row loads.
const SKELETON_CARDS: usize = 5;

/// One curated row of catalogue items.
#[component]
pub fn media_row(
    row_index: usize,
    title: String,
    state: Loadable<Vec<MediaItem>>,
    #[props(default)] focus_id: Option<String>,
    #[props(default)] layout: LayoutMode,
    #[props(default)] show_progress: bool,
    on_select: EventHandler<ItemId>,
    #[props(default)] on_retry: EventHandler<()>,
) -> Element {
    let heading_style = format!(
        "{}margin:0 0 {} 0;",
        theme::text(theme::FS_HEADING, theme::FW_SEMIBOLD, theme::TEXT_PRIMARY),
        theme::space(2)
    );
    let section_style = format!(
        "display:flex;flex-direction:column;margin-bottom:{};",
        theme::scale_px(20, layout)
    );
    let scroller_style = theme::scroller();

    let body = match state {
        Loadable::Loading => rsx! {
            loading_skeleton { count: SKELETON_CARDS, poster: true, layout }
        },
        Loadable::Failed { message } => rsx! {
            error_state {
                message,
                on_retry: move |_| on_retry.call(()),
            }
        },
        Loadable::Ready(items) if items.is_empty() => rsx! {
            empty_state {
                title: "Nothing here yet".to_owned(),
                body: "Items added to this shelf on the server will appear here.".to_owned(),
            }
        },
        Loadable::Ready(items) => rsx! {
            div { style: "{scroller_style}",
                for (index, item) in items.into_iter().take(ROW_CARD_LIMIT).enumerate() {
                    {
                        let card_id = ids::row_card(row_index, index);
                        let focused = focus_id.as_deref() == Some(card_id.as_str());
                        rsx! {
                            poster_card {
                                key: "{item.id}",
                                item: item.clone(),
                                focused,
                                layout,
                                show_progress,
                                on_select,
                            }
                        }
                    }
                }
            }
        },
    };

    rsx! {
        section { style: "{section_style}", "aria-label": "{title}",
            h2 { style: "{heading_style}", "{title}" }
            {body}
        }
    }
}
