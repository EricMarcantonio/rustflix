//! Offline screen: downloaded items that play without a server connection.

use dioxus::prelude::*;
use rustflix_domain::input::LayoutMode;
use rustflix_domain::ItemId;

use crate::components::empty_state::empty_state;
use crate::components::error_state::error_state;
use crate::components::loading_skeleton::loading_skeleton;
use crate::data::{Loadable, OfflineData};
use crate::focus::OFFLINE_ROW_LIMIT;
use crate::format::format_bytes;
use crate::theme;

/// Downloaded-library list.
///
/// `OfflineMediaItem` is self-describing, so this screen never needs the server: name, episode
/// context, size and resume position all come from the local catalogue.
#[component]
pub fn offline(
    data: OfflineData,
    #[props(default)] focus_id: Option<String>,
    #[props(default)] layout: LayoutMode,
    on_play: EventHandler<ItemId>,
    #[props(default)] on_open_downloads: EventHandler<()>,
) -> Element {
    let used_label = format!("{} on disk", format_bytes(data.used_bytes));
    let items = data.items;

    let page_style = format!(
        "display:flex;flex-direction:column;gap:{gap};padding:{padding};",
        gap = theme::space(4),
        padding = theme::scale_px(theme::PAGE_PADDING_PX, layout),
    );
    let title_style = theme::text(theme::FS_TITLE, theme::FW_SEMIBOLD, theme::TEXT_PRIMARY);
    let meta_style = theme::text(theme::FS_SMALL, theme::FW_REGULAR, theme::TEXT_SECONDARY);
    let name_style = theme::text(theme::FS_BODY, theme::FW_MEDIUM, theme::TEXT_PRIMARY);
    let row_base_style = format!(
        "display:flex;flex-direction:row;align-items:center;justify-content:space-between;\
         gap:{gap};padding:{padding};background:{surface};border:1px solid {border};\
         border-radius:{radius};margin-bottom:{margin};width:100%;text-align:left;cursor:pointer;",
        gap = theme::space(3),
        padding = theme::space(3),
        surface = theme::SURFACE,
        border = theme::BORDER,
        radius = theme::RADIUS_MD,
        margin = theme::space(2),
    );
    let header_style = format!(
        "display:flex;flex-direction:row;align-items:center;justify-content:space-between;gap:{};",
        theme::space(4)
    );
    let downloads_style = theme::ghost_button();

    let body = match items {
        Loadable::Loading => {
            rsx! { loading_skeleton { count: OFFLINE_ROW_LIMIT, poster: false, layout } }
        }
        Loadable::Failed { message } => rsx! { error_state { message } },
        Loadable::Ready(items) if items.is_empty() => rsx! {
            empty_state {
                title: "Nothing downloaded yet".to_owned(),
                body: "Movies and episodes you download are playable without a server.".to_owned(),
            }
        },
        Loadable::Ready(items) => rsx! {
            div {
                for (index, item) in items.into_iter().take(OFFLINE_ROW_LIMIT).enumerate() {
                    {
                        let style = format!(
                            "{row_base_style}{ring}",
                            ring = theme::focus_ring(
                                focus_id.as_deref() == Some(
                                    crate::focus::ids::list_row("offline", index).as_str()
                                )
                            ),
                        );
                        let id = item.item_id.clone();
                        let name = item.display_name();
                        let meta = format!(
                            "{} · {}",
                            format_bytes(item.size_bytes),
                            item.container.clone().unwrap_or_else(|| "file".to_owned())
                        );
                        rsx! {
                            button {
                                key: "{item.item_id}",
                                style: "{style}",
                                onclick: move |_| on_play.call(id.clone()),
                                span { style: "{name_style}", "{name}" }
                                span { style: "{meta_style}", "{meta}" }
                            }
                        }
                    }
                }
            }
        },
    };

    rsx! {
        div { style: "{page_style}",
            div { style: "{header_style}",
                h1 { style: "{title_style}", "Offline" }
                button {
                    style: "{downloads_style}",
                    onclick: move |_| on_open_downloads.call(()),
                    "Downloads"
                }
            }
            span { style: "{meta_style}", "{used_label}" }
            {body}
        }
    }
}
