//! Settings screen.
//!
//! Everything here is presentational: the controls hold local state so the layout can be
//! reviewed, but nothing is persisted and no command is dispatched. `app-core` will own the real
//! settings once it is wired in.

use dioxus::prelude::*;
use rustflix_domain::input::LayoutMode;

use crate::focus::{ids, SETTINGS_SECTION_COUNT};
use crate::theme;

/// Section headings, in focus order. The index of each heading is its focus id suffix.
pub const SECTIONS: [&str; SETTINGS_SECTION_COUNT] =
    ["Server", "Playback", "Subtitles", "Appearance", "Storage"];

/// Settings screen.
#[component]
pub fn settings(
    server_label: String,
    user_label: String,
    #[props(default)] focus_id: Option<String>,
    #[props(default)] layout: LayoutMode,
    #[props(default)] on_back: EventHandler<()>,
) -> Element {
    let mut prefer_direct_play = use_signal(|| true);
    let mut subtitle_size = use_signal(|| "Medium");
    let mut reduced_motion = use_signal(|| false);

    let page_style = format!(
        "display:flex;flex-direction:column;gap:{gap};padding:{padding};",
        gap = theme::space(4),
        padding = theme::scale_px(theme::PAGE_PADDING_PX, layout),
    );
    let title_style = theme::text(theme::FS_TITLE, theme::FW_SEMIBOLD, theme::TEXT_PRIMARY);
    let section_style = format!(
        "display:flex;flex-direction:column;gap:{gap};padding:{padding};background:{surface};\
         border:1px solid {border};border-radius:{radius};",
        gap = theme::space(2),
        padding = theme::space(4),
        surface = theme::SURFACE,
        border = theme::BORDER,
        radius = theme::RADIUS_MD,
    );
    let heading_style = theme::text(theme::FS_HEADING, theme::FW_SEMIBOLD, theme::TEXT_PRIMARY);
    let body_style = theme::text(theme::FS_SMALL, theme::FW_REGULAR, theme::TEXT_SECONDARY);
    let inline_row_style = theme::inline_row();
    let back_row_style = format!("display:flex;flex-direction:row;gap:{};", theme::space(2));
    let note_style = theme::text(theme::FS_CAPTION, theme::FW_REGULAR, theme::TEXT_TERTIARY);
    let control_base = theme::ghost_button();
    let control = |index: usize| {
        format!(
            "{control_base}{ring}",
            ring = theme::focus_ring(
                focus_id.as_deref() == Some(ids::settings_section(index).as_str())
            )
        )
    };
    let back_style = theme::ghost_button();
    let subtitle_label = subtitle_size();

    rsx! {
        div { style: "{page_style}",
            h1 { style: "{title_style}", "Settings" }
            span { style: "{note_style}",
                "These controls are presentational until the settings store is wired in."
            }

            section { style: "{section_style}",
                h2 { style: "{heading_style}", "{SECTIONS[0]}" }
                span { style: "{body_style}", "Connected server: {server_label}" }
                span { style: "{body_style}", "Signed in as: {user_label}" }
                button {
                    style: "{control(0)}",
                    onclick: move |_| on_back.call(()),
                    "Reconnect / switch server"
                }
            }

            section { style: "{section_style}",
                h2 { style: "{heading_style}", "{SECTIONS[1]}" }
                label { style: "{inline_row_style}",
                    input {
                        style: "{control(1)}",
                        r#type: "checkbox",
                        checked: prefer_direct_play(),
                        onchange: move |_| prefer_direct_play.set(!prefer_direct_play()),
                    }
                    span { style: "{body_style}", "Prefer direct play over transcoding" }
                }
                span { style: "{note_style}",
                    "Playback engine selection lands with the playback spike (ADR-0003)."
                }
            }

            section { style: "{section_style}",
                h2 { style: "{heading_style}", "{SECTIONS[2]}" }
                div { style: "{inline_row_style}",
                    span { style: "{body_style}", "Subtitle size" }
                    button {
                        style: "{control(2)}",
                        onclick: move |_| {
                            let next = match subtitle_size() {
                                "Small" => "Medium",
                                "Medium" => "Large",
                                _ => "Small",
                            };
                            subtitle_size.set(next);
                        },
                        "{subtitle_label}"
                    }
                }
                span { style: "{note_style}", "Preferred language is chosen per stream on playback." }
            }

            section { style: "{section_style}",
                h2 { style: "{heading_style}", "{SECTIONS[3]}" }
                label { style: "{inline_row_style}",
                    input {
                        style: "{control(3)}",
                        r#type: "checkbox",
                        checked: reduced_motion(),
                        onchange: move |_| reduced_motion.set(!reduced_motion()),
                    }
                    span { style: "{body_style}", "Reduce motion" }
                }
                span { style: "{note_style}",
                    "Layout mode: {layout_label(layout)} (density scales with the target device)."
                }
            }

            section { style: "{section_style}",
                h2 { style: "{heading_style}", "{SECTIONS[4]}" }
                span { style: "{body_style}",
                    "Downloads and the artwork cache are cleared independently."
                }
                button { style: "{control(4)}", "Clear artwork cache" }
            }

            div { style: "{back_row_style}",
                button {
                    style: "{back_style}",
                    onclick: move |_| on_back.call(()),
                    "Back"
                }
            }
        }
    }
}

/// Human label for a layout mode.
pub fn layout_label(layout: LayoutMode) -> &'static str {
    match layout {
        LayoutMode::Desktop => "desktop",
        LayoutMode::Touch => "touch",
        LayoutMode::Tv => "TV (10-foot)",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_order_matches_focus_ids() {
        assert_eq!(SECTIONS.len(), SETTINGS_SECTION_COUNT);
        assert_eq!(SECTIONS[0], "Server");
        assert_eq!(SECTIONS[SETTINGS_SECTION_COUNT - 1], "Storage");
    }

    #[test]
    fn layout_labels_are_distinct() {
        assert_eq!(layout_label(LayoutMode::Desktop), "desktop");
        assert_ne!(
            layout_label(LayoutMode::Touch),
            layout_label(LayoutMode::Tv)
        );
    }
}
