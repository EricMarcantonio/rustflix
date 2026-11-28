//! Progress bar used by resume indicators and the download queue.

use dioxus::prelude::*;

use crate::theme;

/// A thin progress bar. `fraction` is clamped to `0.0..=1.0`; `label` is optional caption text
/// rendered above the track (percent, byte counts, ETA).
#[component]
pub fn progress_bar(fraction: f32, #[props(default)] label: Option<String>) -> Element {
    let track_style = theme::progress_track();
    let fill_style = theme::progress_fill(fraction);
    let label_style = format!(
        "{}margin-bottom:{};",
        theme::text(theme::FS_CAPTION, theme::FW_REGULAR, theme::TEXT_SECONDARY),
        theme::space(1)
    );
    let percent = (fraction.clamp(0.0, 1.0) * 100.0).round() as u32;
    let label_element = label.map(|label| {
        rsx! {
            span { style: "{label_style}", "{label}" }
        }
    });

    rsx! {
        div { style: "display:flex;flex-direction:column;width:100%;",
            {label_element}
            div {
                style: "{track_style}",
                role: "progressbar",
                "aria-valuemin": "0",
                "aria-valuemax": "100",
                "aria-valuenow": "{percent}",
                div { style: "{fill_style}" }
            }
        }
    }
}
