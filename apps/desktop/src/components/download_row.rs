//! One row of the download queue: name, state, progress, primary action and remove.

use dioxus::prelude::*;
use rustflix_domain::input::LayoutMode;
use rustflix_domain::{DownloadJob, DownloadState, JobId};

use crate::components::download_badge::download_badge;
use crate::components::progress_bar::progress_bar;
use crate::data::DownloadAction;
use crate::focus::ids;
use crate::format::{format_bytes, format_progress};
use crate::theme;

/// A single queue row.
///
/// The five queue operations are exposed as callbacks; the domain
/// ([`DownloadAction::applies_to`]) decides which are legal for the current state, so the row
/// never offers an action the download manager would reject.
#[component]
pub fn download_row(
    index: usize,
    job: DownloadJob,
    #[props(default)] focus_id: Option<String>,
    #[props(default)] layout: LayoutMode,
    on_action: EventHandler<(JobId, DownloadAction)>,
) -> Element {
    let primary_id = ids::download_action(index, "primary");
    let remove_id = ids::download_action(index, "remove");
    let primary_focused = focus_id.as_deref() == Some(primary_id.as_str());
    let remove_focused = focus_id.as_deref() == Some(remove_id.as_str());

    let row_style = format!(
        "display:flex;flex-direction:column;gap:{gap};padding:{padding};background:{surface};\
         border:1px solid {border};border-radius:{radius};margin-bottom:{margin};",
        gap = theme::space(2),
        padding = theme::scale_px(12, layout),
        surface = theme::SURFACE,
        border = theme::BORDER,
        radius = theme::RADIUS_MD,
        margin = theme::space(2),
    );
    let header_style = format!(
        "display:flex;flex-direction:row;align-items:center;justify-content:space-between;gap:{};",
        theme::space(3)
    );
    let name_style = theme::text(theme::FS_BODY, theme::FW_MEDIUM, theme::TEXT_PRIMARY);
    let meta_style = theme::text(theme::FS_SMALL, theme::FW_REGULAR, theme::TEXT_SECONDARY);
    let error_style = theme::text(theme::FS_SMALL, theme::FW_REGULAR, theme::DANGER);
    let actions_style = format!(
        "display:flex;flex-direction:row;gap:{};align-items:center;",
        theme::space(2)
    );
    let primary_style = format!(
        "{}{}",
        theme::secondary_button(),
        theme::focus_ring(primary_focused)
    );
    let remove_style = format!(
        "{}{}",
        theme::ghost_button(),
        theme::focus_ring(remove_focused)
    );

    let progress_label = match job.state {
        DownloadState::Completed => {
            format!(
                "Downloaded · {}",
                format_bytes(job.progress.downloaded_bytes)
            )
        }
        _ => format_progress(&job.progress),
    };
    let fraction = job.progress.fraction().unwrap_or(0.0);
    let kind_label = job.kind.as_str();
    let item_name = job.item_name.clone();
    let state = job.state;
    let job_id = job.id;

    let error_element = job.last_error.clone().map(|error| {
        rsx! {
            span { style: "{error_style}", "{error}" }
        }
    });
    let primary_element = DownloadAction::primary_for(state).map(|action| {
        rsx! {
            button {
                style: "{primary_style}",
                onclick: move |_| on_action.call((job_id, action)),
                "{action.label()}"
            }
        }
    });

    rsx! {
        div { style: "{row_style}",
            div { style: "{header_style}",
                div { style: "display:flex;flex-direction:column;gap:2px;",
                    span { style: "{name_style}", "{item_name}" }
                    span { style: "{meta_style}", "{kind_label}" }
                }
                download_badge { state }
            }
            progress_bar { fraction, label: Some(progress_label) }
            {error_element}
            div { style: "{actions_style}",
                {primary_element}
                if DownloadAction::Remove.applies_to(state) {
                    button {
                        style: "{remove_style}",
                        onclick: move |_| on_action.call((job_id, DownloadAction::Remove)),
                        "Remove"
                    }
                }
            }
        }
    }
}
