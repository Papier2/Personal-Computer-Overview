//! Small interactive pieces the player needs that `vantage-ui` doesn't have
//! yet: a minimal text field, a click/drag-to-seek bar and toggle buttons.
//! Candidates to move into `vantage-ui` (UI/UX workstream).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, ClipboardItem, Context, Div, ElementId, EventEmitter, FocusHandle, Focusable, Hsla,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Render,
    SharedString, Stateful, Styled, Window, canvas, div, prelude::*, px, relative,
};
use vantage_ui::widgets::tooltip;
use vantage_ui::{ActiveTheme, Icon};

// ---------- buttons ----------

/// Icon button that shows `active` state in the accent colour, with a
/// tooltip. Stops mouse-down propagation so it works inside draggable areas
/// (the mini-player window drags from anywhere).
pub fn tool_button(
    id: impl Into<ElementId>,
    icon: Icon,
    size: Pixels,
    active: bool,
    tip: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let t = cx.theme();
    let color = if active { t.accent } else { t.text_muted };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size + px(8.))
        .rounded(t.metrics().radius_small)
        .cursor_pointer()
        .hover(|s| s.bg(t.surface_hover))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .tooltip(tooltip(tip))
        .child(icon.el().size(size).text_color(color))
}

/// Small text button ("Play", "Shuffle", …).
pub fn text_button(
    id: impl Into<ElementId>,
    icon: Option<Icon>,
    label: impl Into<SharedString>,
    primary: bool,
    cx: &App,
) -> Stateful<Div> {
    let t = cx.theme();
    let m = t.metrics();
    let (bg, fg) = if primary { (t.accent, t.background) } else { (t.surface_hover, t.text) };
    let mut b = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .px(px(8.))
        .h(px(22.))
        .rounded(m.radius_small)
        .bg(bg)
        .text_color(fg)
        .text_size(m.text_sm)
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |s| s.bg(bg.opacity(0.85)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
    if let Some(icon) = icon {
        b = b.child(icon.el().size(px(11.)).text_color(fg));
    }
    b.child(label.into())
}

// ---------- seek / volume bar ----------

/// A horizontal bar that reports the clicked/dragged fraction (0..=1).
/// `hover_fraction` shows where a click would land.
pub fn scrub_bar(
    id: impl Into<ElementId>,
    fraction: f32,
    height: Pixels,
    color: Hsla,
    cx: &App,
    on_change: impl Fn(f32, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let t = cx.theme();
    let bounds: Rc<Cell<Bounds<Pixels>>> = Rc::default();
    let dragging: Rc<Cell<bool>> = Rc::default();
    let on_change = Rc::new(on_change);
    let f = if fraction.is_finite() { fraction.clamp(0.0, 1.0) } else { 0.0 };
    let frac_at = {
        let bounds = bounds.clone();
        move |x: Pixels| {
            let b = bounds.get();
            if b.size.width <= px(0.) { 0.0 } else { ((x - b.origin.x) / b.size.width).clamp(0.0, 1.0) }
        }
    };
    let id = id.into();
    div()
        .id(id.clone())
        .group(SharedString::from(format!("scrub-{id}")))
        .flex_1()
        .min_w(px(24.))
        .h(px(14.))
        .flex()
        .items_center()
        .cursor_pointer()
        .child({
            let bounds = bounds.clone();
            canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {}).absolute().size_full()
        })
        .child(
            div()
                .relative()
                .w_full()
                .h(height)
                .rounded_full()
                .bg(t.surface_hover)
                .child(div().h_full().w(relative(f)).rounded_full().bg(color))
                .child(
                    // Knob, visible on hover.
                    div()
                        .absolute()
                        .top(-(px(8.) - height) / 2.)
                        .left(relative(f))
                        .ml(px(-4.))
                        .size(px(8.))
                        .rounded_full()
                        .bg(t.text)
                        .invisible()
                        .group_hover(SharedString::from(format!("scrub-{id}")), |s| s.visible()),
                ),
        )
        .on_mouse_down(MouseButton::Left, {
            let on_change = on_change.clone();
            let frac_at = frac_at.clone();
            let dragging = dragging.clone();
            move |e: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                dragging.set(true);
                on_change(frac_at(e.position.x), window, cx);
            }
        })
        .on_mouse_move({
            let on_change = on_change.clone();
            let dragging = dragging.clone();
            move |e: &MouseMoveEvent, window, cx| {
                if dragging.get() {
                    if e.pressed_button == Some(MouseButton::Left) {
                        on_change(frac_at(e.position.x), window, cx);
                    } else {
                        dragging.set(false);
                    }
                }
            }
        })
        .on_mouse_up(MouseButton::Left, move |_, _, _| dragging.set(false))
}

// ---------- text field ----------

#[derive(Debug, Clone)]
pub enum FieldEvent {
    Changed(String),
    Submit(String),
    Cancel,
}

/// Single-line text input: typing, backspace (Ctrl = word), Ctrl+V paste,
/// Ctrl+A/Escape clear, Enter submits. No IME composition or selection yet.
pub struct TextField {
    pub text: String,
    placeholder: SharedString,
    focus: FocusHandle,
}

impl EventEmitter<FieldEvent> for TextField {}

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextField {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self { text: String::new(), placeholder: placeholder.into(), focus: cx.focus_handle() }
    }

    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }

    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.text = text.into();
        cx.emit(FieldEvent::Changed(self.text.clone()));
        cx.notify();
    }

    fn key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let ctrl = k.modifiers.control || k.modifiers.platform;
        let before = self.text.clone();
        match k.key.as_str() {
            "enter" => {
                cx.emit(FieldEvent::Submit(self.text.clone()));
                cx.stop_propagation();
                return;
            }
            "escape" => {
                if self.text.is_empty() {
                    cx.emit(FieldEvent::Cancel);
                } else {
                    self.text.clear();
                }
            }
            "backspace" if ctrl => {
                let trimmed = self.text.trim_end();
                let cut = trimmed.rfind(char::is_whitespace).map_or(0, |i| i + 1);
                self.text.truncate(cut);
            }
            "backspace" => {
                self.text.pop();
            }
            "a" if ctrl => self.text.clear(),
            "v" if ctrl => {
                if let Some(t) = cx.read_from_clipboard().and_then(|c: ClipboardItem| c.text()) {
                    self.text.push_str(t.lines().next().unwrap_or(""));
                }
            }
            _ if !ctrl => {
                if let Some(ch) = k.key_char.as_deref().filter(|c| !c.chars().any(char::is_control)) {
                    self.text.push_str(ch);
                } else {
                    return;
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        if self.text != before {
            cx.emit(FieldEvent::Changed(self.text.clone()));
        }
        cx.notify();
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let focused = self.focus.is_focused(window);
        let empty = self.text.is_empty();
        div()
            .id("text-field")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus);
                    cx.stop_propagation();
                }),
            )
            .flex()
            .items_center()
            .min_w(px(60.))
            .h(px(22.))
            .px(px(6.))
            .rounded(m.radius_small)
            .bg(t.surface_hover)
            .border_1()
            .border_color(if focused { t.accent } else { t.border })
            .text_size(m.text_sm)
            .cursor_text()
            .overflow_hidden()
            .child(
                div()
                    .flex_shrink()
                    .min_w_0()
                    .truncate()
                    .text_color(if empty { t.text_faint } else { t.text })
                    .child(if empty && !focused {
                        self.placeholder.clone()
                    } else {
                        self.text.clone().into()
                    }),
            )
            .when(focused, |d| d.child(div().w(px(1.)).h(px(13.)).bg(t.accent)))
    }
}
