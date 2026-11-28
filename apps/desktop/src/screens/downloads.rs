//! Downloads screen: queue rows with pause/resume/cancel/retry/remove and storage accounting.

use dioxus::prelude::*;
use rustflix_domain::input::LayoutMode;
use rustflix_domain::JobId;

use crate::components::download_row::download_row;
use crate::components::empty_state::empty_state;
use crate::components::error_state::error_state;
use crate::components::loading_skeleton::loading_skeleton;
use crate::components::progress_bar::progress_bar;
use crate::data::{DownloadAction, DownloadsData, Loadable};
use crate::focus::DOWNLOAD_ROW_LIMIT;
use crate::theme;

/// Queue screen.
///
/// Row actions are forwarded unchanged; the download manager owns the state machine and will
/// reject actions that are not legal for a job, so the UI never needs to guess. Removing a row is
/// the one destructive action, so it goes through a confirmation dialog first.
#[component]
pub fn downloads(
    data: DownloadsData,
    #[props(default)] focus_id: Option<String>,
    #[props(default)] layout: LayoutMode,
    on_action: EventHandler<(JobId, DownloadAction)>,
    #[props(default)] on_open_offline: EventHandler<()>,
) -> Element {
    let mut pending_remove = use_signal(|| Option::<JobId>::None);
    let mut pending_name = use_signal(String::new);

    let storage_line = data.storage_line();
    let usage_fraction = data.usage_fraction().unwrap_or(0.0);
    let jobs = data.jobs;

    let page_style = format!(
        "display:flex;flex-direction:column;gap:{gap};padding:{padding};",
        gap = theme::space(4),
        padding = theme::scale_px(24, layout),
    );
    let title_style = theme::text(theme::FS_TITLE, theme::FW_SEMIBOLD, theme::TEXT_PRIMARY);
    let storage_style = theme::text(theme::FS_SMALL, theme::FW_REGULAR, theme::TEXT_SECONDARY);
    let confirm_style = theme::text(theme::FS_BODY, theme::FW_REGULAR, theme::TEXT_SECONDARY);
    let header_style = format!(
        "display:flex;flex-direction:row;align-items:center;justify-content:space-between;gap:{};",
        theme::space(4)
    );
    let offline_style = theme::ghost_button();
    let fraction = usage_fraction;

    let body = match jobs {
        Loadable::Loading => {
            rsx! { loading_skeleton { count: DOWNLOAD_ROW_LIMIT, poster: false, layout } }
        }
        Loadable::Failed { message } => rsx! { error_state { message } },
        Loadable::Ready(jobs) if jobs.is_empty() => rsx! {
            empty_state {
                title: "Nothing queued".to_owned(),
                body: "Downloads you start from a details screen appear here.".to_owned(),
            }
        },
        Loadable::Ready(jobs) => rsx! {
            div {
                for (index, job) in jobs.into_iter().take(DOWNLOAD_ROW_LIMIT).enumerate() {
                    {
                        let row_name = job.item_name.clone();
                        rsx! {
                            download_row {
                                key: "{job.id}",
                                index,
                                job,
                                focus_id: focus_id.clone(),
                                layout,
                                on_action: move |(job_id, action): (JobId, DownloadAction)| {
                                    if action == DownloadAction::Remove {
                                        pending_name.set(row_name.clone());
                                        pending_remove.set(Some(job_id));
                                    } else {
                                        on_action.call((job_id, action));
                                    }
                                },
                            }
                        }
                    }
                }
            }
        },
    };

    let remove_name = pending_name();
    let dialog_element = pending_remove().map(|_job_id| {
        rsx! {
            crate::components::dialog::dialog {
                open: true,
                title: "Remove download".to_owned(),
                confirm_label: Some("Remove".to_owned()),
                on_dismiss: move |_| pending_remove.set(None),
                on_confirm: move |_| {
                    if let Some(job_id) = pending_remove() {
                        on_action.call((job_id, DownloadAction::Remove));
                    }
                    pending_remove.set(None);
                },
                span { style: "{confirm_style}",
                    "Removing a download deletes its file from the download directory."
                }
                if !remove_name.is_empty() {
                    span { style: "{confirm_style}", "{remove_name}" }
                }
            }
        }
    });

    rsx! {
        div { style: "{page_style}",
            div { style: "{header_style}",
                h1 { style: "{title_style}", "Downloads" }
                button {
                    style: "{offline_style}",
                    onclick: move |_| on_open_offline.call(()),
                    "Offline library"
                }
            }
            div { style: "display:flex;flex-direction:column;gap:4px;width:100%;max-width:520px;",
                progress_bar { fraction, label: Some(storage_line) }
            }
            span { style: "{storage_style}",
                "Downloads are stored in the app download directory; artwork is cached separately."
            }
            {body}
            {dialog_element}
        }
    }
}
