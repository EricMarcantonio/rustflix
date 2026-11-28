//! Design tokens for the RustFlix desktop shell.
//!
//! One place for colour, radius, spacing and type so every component composes the same
//! vocabulary. Values are CSS fragments because the Dioxus native (blitz/stylo) renderer styles
//! elements through inline `style` attributes; there is no stylesheet in the binary and no
//! CSS-driven application logic (ADR-0009).
//!
//! Palette: graphite/near-black surfaces with a single muted teal focus accent. Text colours are
//! picked to keep WCAG AA contrast against [`BG`] and [`SURFACE`].

use rustflix_domain::input::LayoutMode;

// ── Colour ──────────────────────────────────────────────────────────────────────────────────

/// Application background, near-black graphite.
pub const BG: &str = "#0B0D0F";
/// Default surface for cards, rows and panels.
pub const SURFACE: &str = "#14181C";
/// Surface one step above [`SURFACE`] (dialogs, hovered cards, nav bar).
pub const ELEVATED: &str = "#1C2228";
/// Second elevation step, used sparingly for pressed/active surfaces.
pub const ELEVATED_2: &str = "#232A31";
/// Muted teal accent: focus rings, primary actions, progress fills.
pub const ACCENT: &str = "#2FD4C4";
/// Dimmed accent for borders and inactive teal detail.
pub const ACCENT_DIM: &str = "#1E8E85";
/// Translucent accent wash for selected chips and badges.
pub const ACCENT_SOFT: &str = "rgba(47, 212, 196, 0.16)";
/// Text colour used on top of [`ACCENT`] fills.
pub const ON_ACCENT: &str = "#08110F";
/// Primary text.
pub const TEXT_PRIMARY: &str = "#F2F5F7";
/// Secondary text (subtitles, metadata).
pub const TEXT_SECONDARY: &str = "#A7B2BC";
/// Tertiary text (captions, disabled labels); still AA on [`SURFACE`].
pub const TEXT_TERTIARY: &str = "#7C8894";
/// Hairline borders. Deliberately low contrast: structure comes from surfaces, not lines.
pub const BORDER: &str = "#232A31";
/// Border used when an element is focused or hovered.
pub const BORDER_STRONG: &str = "#33404A";
/// Destructive actions and error text.
pub const DANGER: &str = "#E2696B";
/// Completed downloads and success feedback.
pub const SUCCESS: &str = "#3FBF8F";
/// Warnings (insecure http, low disk space).
pub const WARNING: &str = "#E0B252";
/// Backdrop gradient terminal colour: the artwork fades into the page background.
pub const BACKDROP_FADE: &str = "rgba(11, 13, 15, 0.96)";
/// Backdrop gradient start: artwork is readable at the top-left, text sits under it.
pub const BACKDROP_START: &str = "rgba(11, 13, 15, 0.18)";

// ── Radii ────────────────────────────────────────────────────────────────────────────────────

/// Small radius: chips, badges, inputs.
pub const RADIUS_SM: &str = "6px";
/// Medium radius: cards, buttons.
pub const RADIUS_MD: &str = "10px";
/// Large radius: hero panels, dialogs.
pub const RADIUS_LG: &str = "16px";
/// Pill radius: status badges.
pub const RADIUS_PILL: &str = "999px";

// ── Type ─────────────────────────────────────────────────────────────────────────────────────

/// System font stack; no bundled webfont (the renderer has no network access).
pub const FONT_FAMILY: &str =
    "-apple-system, BlinkMacSystemFont, 'Segoe UI', 'Helvetica Neue', sans-serif";
/// Hero title.
pub const FS_DISPLAY: &str = "40px";
/// Screen titles.
pub const FS_TITLE: &str = "24px";
/// Section headings.
pub const FS_HEADING: &str = "18px";
/// Body copy and card titles.
pub const FS_BODY: &str = "15px";
/// Secondary metadata.
pub const FS_SMALL: &str = "13px";
/// Captions and badges.
pub const FS_CAPTION: &str = "11px";
/// Regular weight.
pub const FW_REGULAR: &str = "400";
/// Medium weight used for card and row titles.
pub const FW_MEDIUM: &str = "500";
/// Semibold weight used for buttons and headings.
pub const FW_SEMIBOLD: &str = "600";

// ── Spacing scale (4 px base) ────────────────────────────────────────────────────────────────

/// Base unit of the spacing scale in logical pixels.
pub const SPACING_UNIT_PX: u32 = 4;

const SPACING_STEPS: [&str; 8] = ["4px", "8px", "12px", "16px", "24px", "32px", "48px", "64px"];

/// Spacing token for a scale step (`1..=8`), clamped at both ends.
pub fn space(step: u8) -> &'static str {
    let index = usize::from(step.clamp(1, 8)) - 1;
    SPACING_STEPS[index]
}

/// Scales a CSS pixel value for the active [`LayoutMode`] (TV and touch are larger).
pub fn scale_px(value: u32, layout: LayoutMode) -> String {
    let scaled = (value as f32 * layout.scale()).round() as u32;
    format!("{scaled}px")
}

// ── Composed styles ──────────────────────────────────────────────────────────────────────────

/// Root page style: full-height dark canvas with the default text colour.
pub fn page() -> String {
    format!(
        "display:flex;flex-direction:column;min-height:100vh;width:100%;background:{BG};\
         font-family:{FONT_FAMILY};font-size:{FS_BODY};color:{TEXT_PRIMARY};"
    )
}

/// A plain surface panel.
pub fn surface() -> String {
    format!("background:{SURFACE};border-radius:{RADIUS_MD};")
}

/// An elevated surface panel (dialog, nav bar).
pub fn elevated() -> String {
    format!("background:{ELEVATED};border-radius:{RADIUS_LG};")
}

/// Text style fragment.
pub fn text(size: &str, weight: &str, color: &str) -> String {
    format!("font-size:{size};font-weight:{weight};line-height:1.35;color:{color};")
}

/// Focus ring fragment. Always visible when the element is the focused one and the user is
/// navigating by keyboard; never faked with a hover style.
pub fn focus_ring(focused: bool) -> String {
    if focused {
        format!("outline:2px solid {ACCENT};outline-offset:2px;")
    } else {
        "outline:2px solid rgba(0, 0, 0, 0);outline-offset:2px;".to_owned()
    }
}

/// Card surface, with a restrained lift plus focus ring when focused.
pub fn card(focused: bool) -> String {
    let border = if focused { ACCENT } else { BORDER };
    format!(
        "background:{SURFACE};border:1px solid {border};border-radius:{RADIUS_MD};\
         overflow:hidden;{}",
        focus_ring(focused)
    )
}

/// Primary action button (Play).
pub fn primary_button() -> String {
    format!(
        "background:{ACCENT};color:{ON_ACCENT};border:none;border-radius:{RADIUS_PILL};padding:10px 22px;\
         font-family:{FONT_FAMILY};font-size:{FS_BODY};font-weight:{FW_SEMIBOLD};cursor:pointer;"
    )
}

/// Secondary action button (Details, Download).
pub fn secondary_button() -> String {
    format!(
        "background:{ELEVATED};color:{TEXT_PRIMARY};border:1px solid {BORDER_STRONG};\
         border-radius:{RADIUS_PILL};padding:10px 22px;font-family:{FONT_FAMILY};\
         font-size:{FS_BODY};font-weight:{FW_MEDIUM};cursor:pointer;"
    )
}

/// Low-emphasis text button used inside rows and dialogs.
pub fn ghost_button() -> String {
    format!(
        "background:transparent;color:{TEXT_SECONDARY};border:1px solid transparent;\
         border-radius:{RADIUS_SM};padding:6px 10px;font-family:{FONT_FAMILY};\
         font-size:{FS_SMALL};font-weight:{FW_MEDIUM};cursor:pointer;"
    )
}

/// Filter chip; `active` marks the current filter.
pub fn chip(active: bool) -> String {
    let (background, color, border) = if active {
        (ACCENT_SOFT, ACCENT, ACCENT_DIM)
    } else {
        (ELEVATED, TEXT_SECONDARY, BORDER)
    };
    format!(
        "background:{background};color:{color};border:1px solid {border};border-radius:{RADIUS_PILL};\
         padding:6px 14px;font-family:{FONT_FAMILY};font-size:{FS_SMALL};font-weight:{FW_MEDIUM};\
         cursor:pointer;"
    )
}

/// Text input / password field.
pub fn text_field(focused: bool) -> String {
    let border = if focused { ACCENT } else { BORDER_STRONG };
    format!(
        "background:{BG};color:{TEXT_PRIMARY};border:1px solid {border};border-radius:{RADIUS_SM};\
         padding:10px 12px;font-family:{FONT_FAMILY};font-size:{FS_BODY};width:100%;"
    )
}

/// Progress bar track.
pub fn progress_track() -> String {
    format!(
        "background:{ELEVATED_2};border-radius:{RADIUS_PILL};height:4px;width:100%;overflow:hidden;"
    )
}

/// Progress bar fill. `fraction` is clamped to `0.0..=1.0`.
pub fn progress_fill(fraction: f32) -> String {
    let percent = (fraction.clamp(0.0, 1.0) * 100.0).round();
    format!("background:{ACCENT};height:4px;width:{percent}%;border-radius:{RADIUS_PILL};")
}

/// Horizontal scroller for media rows.
pub fn scroller() -> String {
    format!(
        "display:flex;flex-direction:row;gap:{};overflow-x:auto;padding:{} {};\
         scrollbar-width:thin;",
        space(4),
        space(1),
        space(1)
    )
}

/// Small metadata badge (year / rating / runtime).
pub fn badge() -> String {
    format!(
        "background:{ELEVATED};color:{TEXT_SECONDARY};border:1px solid {BORDER};\
         border-radius:{RADIUS_SM};padding:2px 8px;font-family:{FONT_FAMILY};font-size:{FS_CAPTION};\
         font-weight:{FW_MEDIUM};letter-spacing:0.04em;text-transform:uppercase;"
    )
}

/// Loading skeleton block; shape comes from the call site, colour from here.
pub fn skeleton() -> String {
    format!("background:{ELEVATED};border-radius:{RADIUS_MD};opacity:0.75;")
}

/// Hairline divider.
pub fn divider() -> String {
    format!("background:{BORDER};height:1px;width:100%;")
}

/// Text that must not wrap past its container.
pub fn truncate() -> String {
    "overflow:hidden;text-overflow:ellipsis;white-space:nowrap;".to_owned()
}

/// Backdrop gradient overlay: artwork stays visible at the top, text fades into the page.
pub fn backdrop_fade() -> String {
    format!(
        "background:linear-gradient(180deg, {BACKDROP_START} 0%, rgba(11, 13, 15, 0.72) 55%, {BACKDROP_FADE} 100%);"
    )
}

/// Deterministic muted tint for artwork placeholders.
///
/// Artwork is served by the API layer and cached by storage; until that is wired in, cards show
/// a tinted block. The tint is derived from the item id so the same item always renders the same
/// colour (no random flicker, no fake imagery).
pub fn poster_tint(seed: &str) -> &'static str {
    const TINTS: [&str; 5] = ["#1D2A31", "#242232", "#1B2B28", "#2A2427", "#22292C"];
    let hash = seed.bytes().fold(2_166_136_261_u32, |acc, byte| {
        (acc ^ u32::from(byte)).wrapping_mul(16_777_619)
    });
    TINTS[(hash as usize) % TINTS.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spacing_scale_is_clamped_and_present() {
        assert_eq!(space(1), "4px");
        assert_eq!(space(8), "64px");
        assert_eq!(space(0), "4px");
        assert_eq!(space(200), "64px");
        for step in 1..=8 {
            assert!(!space(step).is_empty());
        }
    }

    #[test]
    fn scaled_px_tracks_layout_mode() {
        assert_eq!(scale_px(16, LayoutMode::Desktop), "16px");
        assert_eq!(scale_px(16, LayoutMode::Tv), "23px");
        assert!(space(4).ends_with("px"));
    }

    #[test]
    fn focus_ring_is_visible_only_when_focused() {
        let focused = focus_ring(true);
        assert!(focused.contains(ACCENT));
        assert!(focused.contains("2px solid"));
        let unfocused = focus_ring(false);
        assert!(!unfocused.contains(ACCENT));
        assert_eq!(focused.lines().count(), unfocused.lines().count());
    }

    #[test]
    fn composed_styles_are_non_empty() {
        let styles = [
            page(),
            surface(),
            elevated(),
            text(FS_BODY, FW_REGULAR, TEXT_PRIMARY),
            card(true),
            card(false),
            primary_button(),
            secondary_button(),
            ghost_button(),
            chip(true),
            chip(false),
            text_field(true),
            progress_track(),
            progress_fill(0.5),
            scroller(),
            badge(),
            skeleton(),
            divider(),
            truncate(),
            backdrop_fade(),
        ];
        for style in styles {
            assert!(!style.trim().is_empty());
            assert!(
                style.contains(':'),
                "style fragment missing declaration: {style}"
            );
        }
    }

    #[test]
    fn progress_fill_clamps_fraction() {
        assert!(progress_fill(0.25).contains("25%"));
        assert!(progress_fill(-1.0).contains("width:0%"));
        assert!(progress_fill(4.0).contains("width:100%"));
    }

    #[test]
    fn poster_tint_is_deterministic() {
        assert_eq!(poster_tint("abc"), poster_tint("abc"));
        assert_ne!(poster_tint("abc"), poster_tint("xyz"));
        assert!(poster_tint("").starts_with('#'));
    }
}
