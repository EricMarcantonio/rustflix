//! Search screen: query box plus a result grid.

use dioxus::prelude::*;
use rustflix_domain::input::LayoutMode;
use rustflix_domain::ItemId;

use crate::components::empty_state::empty_state;
use crate::components::error_state::error_state;
use crate::components::loading_skeleton::loading_skeleton;
use crate::components::poster_card::poster_card;
use crate::data::{Loadable, SearchData};
use crate::focus::{ids, SEARCH_RESULT_LIMIT};
use crate::theme;

/// Number of skeleton cards shown while results load.
const SKELETON_CARDS: usize = 6;

/// Search screen.
///
/// The query box is local state; each keystroke is forwarded to `on_query`, and the caller decides
/// when to actually search. Results carry their own load state.
#[component]
pub fn search(
    data: SearchData,
    #[props(default)] focus_id: Option<String>,
    #[props(default)] layout: LayoutMode,
    on_query: EventHandler<String>,
    on_select: EventHandler<ItemId>,
) -> Element {
    let SearchData { query, results } = data;
    let mut query_signal = use_signal(|| query.clone());

    let page_style = format!(
        "display:flex;flex-direction:column;gap:{gap};padding:{padding};",
        gap = theme::space(4),
        padding = theme::scale_px(theme::PAGE_PADDING_PX, layout),
    );
    let title_style = theme::text(theme::FS_TITLE, theme::FW_SEMIBOLD, theme::TEXT_PRIMARY);
    let query_focused = focus_id.as_deref() == Some(ids::search_query().as_str());
    let field_style = format!(
        "{base}width:100%;max-width:{width};",
        base = theme::text_field(query_focused),
        width = theme::scale_px(520, layout)
    );
    let grid_style = format!(
        "display:flex;flex-direction:row;flex-wrap:wrap;gap:{gap};",
        gap = theme::space(4)
    );
    let hint_style = theme::text(theme::FS_SMALL, theme::FW_REGULAR, theme::TEXT_TERTIARY);

    let body = match results {
        Loadable::Loading => {
            rsx! { loading_skeleton { count: SKELETON_CARDS, poster: true, layout } }
        }
        Loadable::Failed { message } => rsx! { error_state { message } },
        Loadable::Ready(items) if items.is_empty() => rsx! {
            empty_state {
                title: "No results".to_owned(),
                body: "Search the server for titles, people or descriptions.".to_owned(),
            }
        },
        Loadable::Ready(items) => rsx! {
            div { style: "{grid_style}",
                for (index, item) in items.into_iter().take(SEARCH_RESULT_LIMIT).enumerate() {
                    {
                        let cell_id = ids::grid("search", index);
                        let focused = focus_id.as_deref() == Some(cell_id.as_str());
                        rsx! {
                            poster_card {
                                key: "{item.id}",
                                item: item.clone(),
                                focused,
                                layout,
                                show_progress: false,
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
            h1 { style: "{title_style}", "Search" }
            crate::components::focus_ring::focus_ring {
                focused: query_focused,
                input {
                    style: "{field_style}",
                    r#type: "text",
                    "aria-label": "Search the library",
                    placeholder: "Search the library",
                    value: "{query_signal}",
                    oninput: move |event| {
                        let value = event.value();
                        query_signal.set(value.clone());
                        on_query.call(value);
                    },
                }
            }
            span { style: "{hint_style}",
                "Searches run on the server; results appear as they arrive."
            }
            {body}
        }
    }
}
