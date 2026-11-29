//! Home screen: hero, then Continue Watching and the two "recently added" rows.

use dioxus::prelude::*;
use rustflix_domain::input::LayoutMode;
use rustflix_domain::ItemId;

use crate::components::empty_state::empty_state;
use crate::components::error_state::error_state;
use crate::components::media_row::media_row;
use crate::data::{HomeData, Loadable, CONTINUE_WATCHING_ROW_ID};
use crate::theme;

/// Height of the hero skeleton while the featured item loads.
const HERO_SKELETON_HEIGHT_PX: u32 = 320;

/// Home screen.
///
/// The hero and every row carry their own [`Loadable`], so one failing request never blanks the
/// screen.
#[component]
pub fn home(
    data: HomeData,
    #[props(default)] focus_id: Option<String>,
    #[props(default)] layout: LayoutMode,
    on_play: EventHandler<ItemId>,
    on_details: EventHandler<ItemId>,
    on_select: EventHandler<ItemId>,
    #[props(default)] on_retry: EventHandler<()>,
) -> Element {
    let content_style = format!(
        "display:flex;flex-direction:column;gap:{gap};padding:0 {padding} {padding} {padding};",
        gap = theme::space(4),
        padding = theme::scale_px(24, layout),
    );
    let hero_skeleton_style = format!(
        "{}height:{};width:100%;",
        theme::skeleton(),
        theme::scale_px(HERO_SKELETON_HEIGHT_PX, layout)
    );

    let hero = match data.hero {
        Loadable::Loading => rsx! { div { style: "{hero_skeleton_style}" } },
        Loadable::Failed { message } => rsx! { error_state { message } },
        Loadable::Ready(None) => rsx! {
            empty_state {
                title: "Nothing to feature yet".to_owned(),
                body: "Libraries with recently added items will appear here.".to_owned(),
            }
        },
        Loadable::Ready(Some(item)) => rsx! {
            crate::components::backdrop::backdrop {
                item,
                focus_id: focus_id.clone(),
                layout,
                on_play,
                on_details,
            }
        },
    };

    rsx! {
        div { style: "{content_style}",
            {hero}
            for (index, row) in data.rows.into_iter().enumerate() {
                media_row {
                    key: "{row.id}",
                    row_index: index,
                    title: row.title.to_owned(),
                    state: row.state,
                    focus_id: focus_id.clone(),
                    layout,
                    show_progress: row.id == CONTINUE_WATCHING_ROW_ID,
                    on_select,
                    on_retry,
                }
            }
        }
    }
}
