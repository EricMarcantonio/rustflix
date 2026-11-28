//! Focus ring wrapper.
//!
//! The ring is drawn only for the element that currently owns keyboard/D-pad focus, so it never
//! appears on hover and never disappears while navigating with keys.

use dioxus::prelude::*;

use crate::theme;

/// Wraps `children` and paints the focus ring when `focused`.
#[component]
pub fn focus_ring(focused: bool, children: Element) -> Element {
    let style = format!(
        "display:inline-flex;border-radius:{};{}",
        theme::RADIUS_SM,
        theme::focus_ring(focused)
    );

    rsx! {
        div { style: "{style}", {children} }
    }
}
