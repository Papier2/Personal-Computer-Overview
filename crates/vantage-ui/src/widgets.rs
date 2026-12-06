//! Small composable building blocks. Prefer these over ad-hoc styling so every
//! module shares spacing, type scale and colours.

use std::rc::Rc;

use gpui::{
    AnyView, App, AppContext as _, ClickEvent, Context, Div, ElementId, FontWeight, Hsla, IntoElement,
    MouseButton, ParentElement, Pixels, Render, SharedString, Stateful, Styled, Window, div, prelude::*, px,
    relative,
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
        // Keep the press from reaching a draggable parent (the borderless
        // mini window starts a window move on mouse-down, which would
        // otherwise swallow the click).
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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

/// A small text tooltip. Use as `.tooltip(tooltip("Settings"))` on any
/// element with an id.
pub fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tooltip(text.clone())).into()
}

pub struct Tooltip(pub SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let m = t.metrics();
        div()
            .px(px(7.))
            .py(px(3.))
            .rounded(m.radius_small)
            .bg(t.surface_raised)
            .border_1()
            .border_color(t.border_strong)
            .shadow_md()
            .text_size(m.text_xs)
            .text_color(t.text)
            .font_family(t.font_family.clone())
            .child(self.0.clone())
    }
}

type SelectFn = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Segmented control: a row of mutually exclusive options.
/// `on_select` receives the index that was clicked.
pub fn segmented(
    id: impl Into<SharedString>,
    options: &[&str],
    selected: usize,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let t = cx.theme();
    let m = t.metrics();
    let id: SharedString = id.into();
    let on_select: SelectFn = Rc::new(on_select);
    let mut row = div().flex().p(px(2.)).gap(px(2.)).rounded(m.radius_small).bg(t.background);
    for (i, opt) in options.iter().enumerate() {
        let on_select = on_select.clone();
        let active = i == selected;
        row = row.child(
            div()
                .id(SharedString::from(format!("{id}-{i}")))
                .flex_1()
                .flex()
                .justify_center()
                .px(px(8.))
                .py(px(3.))
                .rounded(m.radius_small - px(1.))
                .text_size(m.text_sm)
                .whitespace_nowrap()
                .cursor_pointer()
                .when(active, |d| d.bg(t.surface_hover).text_color(t.text).font_weight(FontWeight::MEDIUM))
                .when(!active, |d| d.text_color(t.text_muted).hover(|s| s.text_color(t.text)))
                .on_click(move |_: &ClickEvent, window, cx| on_select(i, window, cx))
                .child(opt.to_string()),
        );
    }
    row
}

/// On/off switch. Add `.on_click(..)` at the call site.
pub fn toggle(id: impl Into<ElementId>, on: bool, cx: &App) -> Stateful<Div> {
    let t = cx.theme();
    let (w, h, knob) = (px(28.), px(16.), px(12.));
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .w(w)
        .h(h)
        .p(px(2.))
        .rounded_full()
        .cursor_pointer()
        .bg(if on { t.accent } else { t.border_strong })
        .when(on, |d| d.justify_end())
        .child(div().size(knob).rounded_full().bg(if on { t.background } else { t.text_muted }))
}

/// A labelled settings row: title (+ optional hint) on the left, control on the right.
pub fn setting_row(
    title: impl Into<SharedString>,
    hint: Option<&str>,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    let t = cx.theme();
    let m = t.metrics();
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .py(px(4.))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(div().text_size(m.text_sm).text_color(t.text).child(title.into()))
                .when_some(hint, |d, h| {
                    d.child(div().text_size(m.text_xs).text_color(t.text_faint).child(h.to_string()))
                }),
        )
        .child(control)
}

/// Section heading for settings-like lists.
pub fn section(title: impl Into<SharedString>, cx: &App) -> Div {
    let t = cx.theme();
    div()
        .pt(px(10.))
        .pb(px(2.))
        .text_size(t.metrics().text_xs)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.text_faint)
        .child(title.into())
}

/// Round colour swatch; `selected` draws a ring. Add `.on_click(..)`.
pub fn swatch(id: impl Into<ElementId>, color: Hsla, selected: bool, cx: &App) -> Stateful<Div> {
    let t = cx.theme();
    div()
        .id(id)
        .flex_none()
        .size(px(22.))
        .p(px(2.))
        .rounded_full()
        .border_2()
        .border_color(if selected { t.text } else { crate::theme::transparent() })
        .cursor_pointer()
        .hover(|s| s.border_color(t.text_muted))
        .child(div().size_full().rounded_full().bg(color))
}
