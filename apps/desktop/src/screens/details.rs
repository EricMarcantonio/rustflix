//! Details screen: movie and series layouts, episode list, play and download actions.

use dioxus::prelude::*;
use rustflix_domain::input::LayoutMode;
use rustflix_domain::ItemId;

use crate::components::badge::metadata_labels;
use crate::components::progress_bar::progress_bar;
use crate::data::DetailsData;
use crate::focus::{ids, DETAILS_EPISODE_LIMIT};
use crate::theme;

/// Width of the poster block on details in logical pixels.
const POSTER_WIDTH_PX: u32 = 200;
/// Height of the poster block on details in logical pixels.
const POSTER_HEIGHT_PX: u32 = 300;

/// Item details for a movie or a series.
#[component]
pub fn details(
    data: DetailsData,
    #[props(default)] focus_id: Option<String>,
    #[props(default)] layout: LayoutMode,
    on_play: EventHandler<ItemId>,
    on_download: EventHandler<ItemId>,
    on_episode: EventHandler<ItemId>,
    #[props(default)] on_back: EventHandler<()>,
) -> Element {
    let DetailsData {
        item,
        seasons,
        downloaded,
        resume_ticks,
    } = data;

    let focused_action =
        |name: &str| focus_id.as_deref() == Some(ids::action("details", name).as_str());
    let play_style = format!(
        "{}{}",
        theme::primary_button(),
        theme::focus_ring(focused_action("play"))
    );
    let download_style = format!(
        "{}{}",
        theme::secondary_button(),
        theme::focus_ring(focused_action("download"))
    );
    let back_style = theme::ghost_button();

    let page_style = format!(
        "display:flex;flex-direction:column;gap:{gap};padding:{padding};",
        gap = theme::space(5),
        padding = theme::scale_px(theme::PAGE_PADDING_PX, layout),
    );
    let header_style = format!(
        "display:flex;flex-direction:row;gap:{gap};align-items:flex-start;",
        gap = theme::space(5)
    );
    let poster_style = format!(
        "width:{width};height:{height};flex:0 0 auto;border-radius:{radius};\
         background:{tint};border:1px solid {border};",
        width = theme::scale_px(POSTER_WIDTH_PX, layout),
        height = theme::scale_px(POSTER_HEIGHT_PX, layout),
        radius = theme::RADIUS_MD,
        tint = theme::poster_tint(item.id.as_str()),
        border = theme::BORDER,
    );
    let info_style = format!(
        "display:flex;flex-direction:column;gap:{gap};flex:1 1 auto;",
        gap = theme::space(3)
    );
    let title_style = theme::text(theme::FS_DISPLAY, theme::FW_SEMIBOLD, theme::TEXT_PRIMARY);
    let heading_style = theme::text(theme::FS_HEADING, theme::FW_SEMIBOLD, theme::TEXT_PRIMARY);
    let body_style = theme::text(theme::FS_BODY, theme::FW_REGULAR, theme::TEXT_SECONDARY);
    let label_style = theme::text(theme::FS_SMALL, theme::FW_SEMIBOLD, theme::TEXT_TERTIARY);
    let badge_row_style = format!("display:flex;flex-direction:row;gap:{};", theme::space(2));
    let actions_style = format!(
        "display:flex;flex-direction:row;gap:{};align-items:center;",
        theme::space(3)
    );
    let season_style = format!(
        "display:flex;flex-direction:column;gap:{};margin-bottom:{};",
        theme::space(2),
        theme::space(4)
    );
    let episode_base_style = format!(
        "display:flex;flex-direction:row;align-items:center;justify-content:space-between;\
         gap:{gap};padding:{padding};background:{surface};border:1px solid {border};\
         border-radius:{radius};margin-bottom:{margin};width:100%;text-align:left;cursor:pointer;",
        gap = theme::space(3),
        padding = theme::space(2),
        surface = theme::SURFACE,
        border = theme::BORDER,
        radius = theme::RADIUS_SM,
        margin = theme::space(1),
    );

    let labels = metadata_labels(&item);
    let overview = item.overview.clone().unwrap_or_default();
    let subtitle = item.subtitle_line();
    let title = item.name.clone();
    let play_label = if resume_ticks.is_some() {
        "Resume"
    } else {
        "Play"
    };
    let download_label = if downloaded { "Downloaded" } else { "Download" };
    let play_id = item.id.clone();
    let download_id = item.id.clone();
    let fraction = resume_ticks
        .zip(item.run_time_ticks)
        .map(|(position, runtime)| position.max(0) as f32 / runtime.max(1) as f32)
        .unwrap_or(0.0);
    let resume_element = resume_ticks.map(|ticks| {
        let label = format!("{} watched", rustflix_domain::time::format_position(ticks));
        rsx! {
            progress_bar { fraction, label: Some(label) }
        }
    });

    let has_seasons = !seasons.is_empty();
    let mut episode_index = 0_usize;
    let season_list = seasons.into_iter().map(|group| {
        let heading = match &group.name {
            Some(name) => name.clone(),
            None => format!("Season {}", group.season),
        };
        rsx! {
            section { key: "{heading}", style: "{season_style}",
                h3 { style: "{heading_style}", "{heading}" }
                for episode in group.episodes {
                    if episode_index < DETAILS_EPISODE_LIMIT {
                        {
                            let index = episode_index;
                            episode_index += 1;
                            let style = format!(
                                "{episode_base_style}{ring}",
                                ring = theme::focus_ring(
                                    focus_id.as_deref() == Some(ids::episode(index).as_str())
                                )
                            );
                            let episode_id = episode.id.clone();
                            let name = episode.name.clone();
                            let meta = episode.subtitle_line();
                            rsx! {
                                button {
                                    key: "{episode.id}",
                                    style: "{style}",
                                    onclick: move |_| on_episode.call(episode_id.clone()),
                                    span { style: "{body_style}", "{name}" }
                                    span { style: "{label_style}", "{meta}" }
                                }
                            }
                        }
                    }
                }
            }
        }
    });

    rsx! {
        div { style: "{page_style}",
            div { style: "{header_style}",
                div { style: "{poster_style}" }
                div { style: "{info_style}",
                    h1 { style: "{title_style}", "{title}" }
                    div { style: "{badge_row_style}",
                        for label in labels {
                            crate::components::badge::badge { key: "{label}", label }
                        }
                        if !subtitle.is_empty() {
                            span { style: "{label_style}", "{subtitle}" }
                        }
                    }
                    if !overview.is_empty() {
                        p { style: "{body_style}", "{overview}" }
                    }
                    {resume_element}
                    div { style: "{actions_style}",
                        button {
                            style: "{play_style}",
                            onclick: move |_| on_play.call(play_id.clone()),
                            "{play_label}"
                        }
                        button {
                            style: "{download_style}",
                            onclick: move |_| on_download.call(download_id.clone()),
                            "{download_label}"
                        }
                        button {
                            style: "{back_style}",
                            onclick: move |_| on_back.call(()),
                            "Back"
                        }
                    }
                }
            }
            if has_seasons {
                for season in season_list {
                    {season}
                }
            } else {
                span { style: "{label_style}", "Movie — no episode list." }
            }
        }
    }
}
