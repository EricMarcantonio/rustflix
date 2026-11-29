//! Library screen: filter chips plus a poster grid. Used for both Movies and Series.

use dioxus::prelude::*;
use rustflix_domain::input::LayoutMode;
use rustflix_domain::ItemId;

use crate::components::empty_state::empty_state;
use crate::components::error_state::error_state;
use crate::components::loading_skeleton::loading_skeleton;
use crate::components::poster_card::poster_card;
use crate::data::{LibraryData, Loadable};
use crate::focus::{ids, LIBRARY_CELL_LIMIT, LIBRARY_CHIP_COUNT};
use crate::theme;

/// Number of skeleton cards shown while a grid loads.
const SKELETON_CARDS: usize = 6;

/// Poster grid with filter chips.
///
/// `grid_name` must match the name used by [`crate::focus::focus_groups`] (`"movies"` or
/// `"series"`) so card focus ids line up with the focus graph.
#[component]
pub fn library(
    title: String,
    grid_name: String,
    data: LibraryData,
    #[props(default)] focus_id: Option<String>,
    #[props(default)] layout: LayoutMode,
    on_chip: EventHandler<&'static str>,
    on_select: EventHandler<ItemId>,
) -> Element {
    let LibraryData {
        chips,
        active_chip,
        items,
    } = data;

    let page_style = format!(
        "display:flex;flex-direction:column;gap:{gap};padding:{padding};",
        gap = theme::space(4),
        padding = theme::scale_px(theme::PAGE_PADDING_PX, layout),
    );
    let title_style = theme::text(theme::FS_TITLE, theme::FW_SEMIBOLD, theme::TEXT_PRIMARY);
    let chips_style = format!(
        "display:flex;flex-direction:row;flex-wrap:wrap;gap:{};",
        theme::space(2)
    );
    let grid_style = format!(
        "display:flex;flex-direction:row;flex-wrap:wrap;gap:{gap};",
        gap = theme::space(4),
    );

    let body = match items {
        Loadable::Loading => {
            rsx! { loading_skeleton { count: SKELETON_CARDS, poster: true, layout } }
        }
        Loadable::Failed { message } => rsx! { error_state { message } },
        Loadable::Ready(items) if items.is_empty() => rsx! {
            empty_state {
                title: "No items match this filter".to_owned(),
                body: "Try another filter, or check that the library is visible to your user."
                    .to_owned(),
            }
        },
        Loadable::Ready(items) => rsx! {
            div { style: "{grid_style}",
                for (index, item) in items.into_iter().take(LIBRARY_CELL_LIMIT).enumerate() {
                    {
                        let cell_id = ids::grid(&grid_name, index);
                        let focused = focus_id.as_deref() == Some(cell_id.as_str());
                        rsx! {
                            poster_card {
                                key: "{item.id}",
                                item: item.clone(),
                                focused,
                                layout,
                                show_progress: true,
                                on_select,
                            }
                        }
                    }
                }
            }
        },
    };

    rsx! {
        div { style: "{page_style}",
            h1 { style: "{title_style}", "{title}" }
            div { style: "{chips_style}",
                for (index, chip) in chips.iter().take(LIBRARY_CHIP_COUNT).enumerate() {
                    {
                        let chip_id = ids::chip(index);
                        let style = format!(
                            "{base}{ring}",
                            base = theme::chip(chip.id == active_chip),
                            ring = theme::focus_ring(
                                focus_id.as_deref() == Some(chip_id.as_str())
                            ),
                        );
                        let filter = chip.id;
                        let label = chip.label;
                        rsx! {
                            button {
                                key: "{filter}",
                                style: "{style}",
                                onclick: move |_| on_chip.call(filter),
                                "{label}"
                            }
                        }
                    }
                }
            }
            {body}
        }
    }
}
