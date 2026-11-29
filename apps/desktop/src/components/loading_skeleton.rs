//! Loading skeletons.
//!
//! Skeletons keep the layout stable while a request is in flight. The row is a single
//! `role="status"` region labelled "Loading" — one announcement per panel instead of one per
//! block — and the blocks themselves are empty, so there is nothing else to read out.

use dioxus::prelude::*;
use rustflix_domain::input::LayoutMode;

use crate::components::poster_card::{POSTER_HEIGHT_PX, POSTER_WIDTH_PX};
use crate::theme;

/// A row of skeleton blocks. `poster` switches between poster-shaped and text-shaped blocks.
#[component]
pub fn loading_skeleton(
    #[props(default = 4)] count: usize,
    #[props(default)] poster: bool,
    #[props(default)] layout: LayoutMode,
) -> Element {
    let row_style = format!("display:flex;flex-direction:row;gap:{};", theme::space(3));
    let (width, height) = if poster {
        (
            theme::scale_px(POSTER_WIDTH_PX, layout),
            theme::scale_px(POSTER_HEIGHT_PX, layout),
        )
    } else {
        (theme::scale_px(240, layout), theme::scale_px(72, layout))
    };
    let block_style = format!(
        "{}width:{width};height:{height};flex:0 0 auto;",
        theme::skeleton()
    );

    rsx! {
        div {
            style: "{row_style}",
            role: "status",
            "aria-label": "Loading",
            for index in 0..count {
                div { key: "{index}", style: "{block_style}" }
            }
        }
    }
}
