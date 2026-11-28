//! Small metadata badges: production year, community rating, run-time, episode label.

use dioxus::prelude::*;
use rustflix_domain::MediaItem;

use crate::theme;

/// Labels shown next to a title, in order: year, rating, run-time.
///
/// Empty values are omitted rather than rendered as placeholders.
pub fn metadata_labels(item: &MediaItem) -> Vec<String> {
    let mut labels = Vec::new();
    if let Some(year) = item.production_year {
        labels.push(year.to_string());
    }
    if let Some(rating) = item.community_rating.filter(|rating| *rating > 0.0) {
        labels.push(format!("{rating:.1}"));
    }
    if let Some(runtime) = item.run_time_ticks.filter(|ticks| *ticks > 0) {
        labels.push(rustflix_domain::time::format_runtime(runtime));
    }
    labels
}

/// One badge in the metadata row.
#[component]
pub fn badge(label: String, #[props(default)] accent: bool) -> Element {
    let style = if accent {
        format!(
            "background:{soft};color:{accent};border:1px solid {dim};border-radius:{radius};\
             padding:2px 8px;font-family:{family};font-size:{size};font-weight:{weight};\
             letter-spacing:0.04em;text-transform:uppercase;",
            soft = theme::ACCENT_SOFT,
            accent = theme::ACCENT,
            dim = theme::ACCENT_DIM,
            radius = theme::RADIUS_SM,
            family = theme::FONT_FAMILY,
            size = theme::FS_CAPTION,
            weight = theme::FW_SEMIBOLD,
        )
    } else {
        theme::badge()
    };

    rsx! {
        span { style: "{style}", "{label}" }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustflix_domain::{MediaItem, MediaKind};

    #[test]
    fn labels_skip_missing_metadata() {
        let mut item = MediaItem::new("a", "Movie", MediaKind::Movie);
        assert!(metadata_labels(&item).is_empty());

        item.production_year = Some(2021);
        item.community_rating = Some(7.24);
        item.run_time_ticks = Some(102 * 60 * rustflix_domain::time::TICKS_PER_SECOND);
        assert_eq!(metadata_labels(&item), vec!["2021", "7.2", "1h 42m"]);
    }
}
