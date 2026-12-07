//! RecoGUI's visual palette and type scale.
//!
//! The tokens are the palette the original web UI used in `src/App.css`: a warm
//! paper surface, fine hairlines, and a single red signal for recording. Every
//! view in this module names a token instead of a raw color so the hierarchy
//! stays consistent across panes and dialogs.

use gpui_kit::{App, Hsla, Pixels, px, rgb};

/// Right-hand pane (transcript) background: the warm paper surface.
pub(super) fn panel() -> Hsla {
    rgb(0xfbfbf8).into()
}

/// Left-hand pane (sidebar and its top bar) background: one shade deeper.
pub(super) fn panel_alt() -> Hsla {
    rgb(0xeeeeea).into()
}

/// Primary text: titles, transcript body, and the selection indicator.
pub(super) fn ink() -> Hsla {
    rgb(0x171816).into()
}

/// Secondary text: date headings, timestamps, metadata, and status.
pub(super) fn muted() -> Hsla {
    rgb(0x74766f).into()
}

/// Weakest text: placeholder hints and disabled labels.
pub(super) fn faint() -> Hsla {
    rgb(0xa8aaa3).into()
}

/// Hairline between rows and between controls inside a pane.
pub(super) fn line() -> Hsla {
    rgb(0xcfd0ca).into()
}

/// Stronger hairline for pane and header boundaries.
pub(super) fn line_dark() -> Hsla {
    rgb(0xaeb0a9).into()
}

/// The recording signal: the round record button and the live indicator.
pub(super) fn signal() -> Hsla {
    rgb(0xd83a32).into()
}

/// Background of the selected history row.
pub(super) fn select() -> Hsla {
    rgb(0xdedfd9).into()
}

/// Background under the pointer.
pub(super) fn hover() -> Hsla {
    rgb(0xe8e9e4).into()
}

/// Destructive actions and error text.
pub(super) fn danger() -> Hsla {
    rgb(0xb32f29).into()
}

/// Ready engine dot and completed status.
pub(super) fn success() -> Hsla {
    rgb(0x4d7055).into()
}

/// Paper white, used for text on the signal button and its inner ring.
pub(super) fn white() -> Hsla {
    rgb(0xffffff).into()
}

/// Fully transparent, for unselected indicator borders.
pub(super) fn transparent() -> Hsla {
    rgb(0x000000).alpha(0.).into()
}

/// Pale marker behind a transcript search hit.
pub(super) fn highlight() -> Hsla {
    rgb(0xf6e6a8).into()
}

pub(super) const RADIUS_MD: Pixels = px(6.);
pub(super) const RADIUS_LG: Pixels = px(10.);

/// Teach the shared component widgets the same palette.
///
/// `Input` and `Dialog` draw their own text and surfaces from the global theme,
/// so aligning those tokens here is what keeps a dialog from looking like a
/// different application from the pane behind it. Runs after
/// `gpui_kit::init`, which installs the default theme.
pub(super) fn install(cx: &mut App) {
    gpui_kit::component::Theme::update(cx, |theme| {
        theme.colors.background = panel();
        theme.colors.foreground = ink();
        theme.colors.border = line();
        theme.colors.input = line();
        theme.colors.selection = select();
        theme.colors.accent = select();
        theme.colors.accent_foreground = ink();
        theme.colors.secondary = select();
        theme.colors.secondary_foreground = ink();
        theme.colors.muted_foreground = muted();
        theme.colors.caret = ink();
        theme.colors.primary = ink();
        theme.colors.primary_foreground = panel();
        theme.colors.danger = danger();
        theme.colors.danger_foreground = white();
        theme.colors.success = success();
        theme.colors.success_foreground = white();
        theme.colors.ring = line_dark();
        theme.radius = RADIUS_MD;
        theme.radius_lg = RADIUS_LG;
        theme.font_size = px(13.);
    });
}
