//! The borderless mini-player window. Its content comes from whatever the
//! player module registered with `PanelRegistry::register_mini`.

use gpui::{
    AnyView, Context, IntoElement, MouseButton, ParentElement, Render, Styled, Window, div, prelude::*, px,
};
use vantage_core::config::ViewMode;
use vantage_ui::widgets::{icon_button, unavailable};
use vantage_ui::{ActiveTheme, Icon, PanelRegistry, Settings};

pub struct MiniWindow {
    content: Option<AnyView>,
}

impl MiniWindow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let content = PanelRegistry::mini(cx).map(|build| build(window, cx));
        cx.observe_window_bounds(window, |_, window, cx| {
            let b = window.bounds().size;
            Settings::update_unsaved(cx, |c| {
                c.window.mini_width = f32::from(b.width);
                c.window.mini_height = f32::from(b.height);
            });
        })
        .detach();
        Self { content }
    }
}

impl Render for MiniWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let body = match &self.content {
            Some(v) => v.clone().into_any_element(),
            None => unavailable("No mini-player registered", cx).into_any_element(),
        };
        div()
            .id("mini-root")
            .group("mini")
            .size_full()
            .p(px(10.))
            .rounded(px(14.))
            .border_1()
            .border_color(t.border_strong)
            .bg(t.surface.opacity(t.opacity.max(0.85)))
            .font_family(t.font_family.clone())
            .text_color(t.text)
            .text_size(m.text_md)
            // Drag the whole card to move the window (it has no title bar).
            .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
            .child(body)
            .child(
                div()
                    .absolute()
                    .top(px(4.))
                    .right(px(4.))
                    .flex()
                    .invisible()
                    .group_hover("mini", |s| s.visible())
                    .child(
                        icon_button("expand", Icon::Maximize, px(12.), cx).on_click(|_, window, cx| {
                            crate::windows::switch_to(ViewMode::Dashboard, window, cx)
                        }),
                    )
                    .child(icon_button("close", Icon::Close, px(12.), cx).on_click(|_, _, cx| {
                        vantage_ui::Settings::save(cx);
                        cx.quit()
                    })),
            )
    }
}
