//! Small composable building blocks. Prefer these over ad-hoc styling so every
//! module shares spacing, type scale and colours.

use gpui::{
    App, Div, ElementId, FontWeight, Hsla, ParentElement, Pixels, SharedString, Stateful, Styled, div,
    prelude::*, px, relative,
};

use crate::icons::Icon;
use crate::theme::ActiveTheme;

/// True when a panel of this size should drop secondary details.
pub fn is_compact(width: Pixels, height: Pixels) -> bool {
    width < px(260.) || height < px(110.)
}

/// Small uppercase-ish label in the muted colour.
pub fn label(text: impl Into<SharedString>, cx: &App) -> Div {
    let t = cx.theme();
    div().text_size(t.metrics().text_xs).text_color(t.text_faint).whitespace_nowrap().child(text.into())
}

/// Monospace number/value text, so live values don't jitter.
pub fn mono(text: impl Into<SharedString>, cx: &App) -> Div {
    let t = cx.theme();
    div().font_family(t.mono_font_family.clone()).whitespace_nowrap().child(text.into())
}

/// A headline value with a small caption underneath, e.g. "42%" / "CPU".
pub fn stat(caption: impl Into<SharedString>, value: impl Into<SharedString>, cx: &App) -> Div {
    let t = cx.theme();
    let m = t.metrics();
    div()
        .flex()
        .flex_col()
        .gap(px(1.))
        .child(mono(value, cx).text_size(m.text_lg).font_weight(FontWeight::SEMIBOLD).text_color(t.text))
        .child(label(caption, cx))
}

/// Inline "key  value" row used in dense info lists.
pub fn kv(key: impl Into<SharedString>, value: impl Into<SharedString>, cx: &App) -> Div {
    let t = cx.theme();
    div()
        .flex()
        .justify_between()
        .gap_2()
        .text_size(t.metrics().text_sm)
        .child(div().text_color(t.text_muted).whitespace_nowrap().child(key.into()))
        .child(mono(value, cx).text_color(t.text).truncate())
}

/// Horizontal usage bar. `fraction` is clamped to 0..=1.
pub fn meter(fraction: f32, color: Hsla, cx: &App) -> Div {
    let t = cx.theme();
    let f = if fraction.is_finite() { fraction.clamp(0.0, 1.0) } else { 0.0 };
    div()
        .h(px(5.))
        .w_full()
        .rounded_full()
        .bg(t.surface_hover)
        .child(div().h_full().w(relative(f)).rounded_full().bg(color))
}

/// Coloured pill for tags/status, e.g. "68°C".
pub fn chip(text: impl Into<SharedString>, color: Hsla, cx: &App) -> Div {
    let t = cx.theme();
    div()
        .px(px(6.))
        .py(px(1.))
        .rounded(t.metrics().radius_small)
        .bg(color.opacity(0.14))
        .text_color(color)
        .text_size(t.metrics().text_xs)
        .font_family(t.mono_font_family.clone())
        .whitespace_nowrap()
        .child(text.into())
}

/// Square, borderless icon button. Add `.on_click(..)` at the call site.
pub fn icon_button(id: impl Into<ElementId>, icon: Icon, size: Pixels, cx: &App) -> Stateful<Div> {
    let t = cx.theme();
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size + px(8.))
        .rounded(t.metrics().radius_small)
        .text_color(t.text_muted)
        .cursor_pointer()
        .hover(|s| s.bg(t.surface_hover).text_color(t.text))
        .child(icon.el().size(size).text_color(t.text_muted))
}

/// Shown when data is unavailable (missing sensor, no permission, no device).
/// Always say *why* so users know it isn't a bug.
pub fn unavailable(reason: impl Into<SharedString>, cx: &App) -> Div {
    let t = cx.theme();
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .text_size(t.metrics().text_sm)
        .text_color(t.text_faint)
        .child(reason.into())
}
