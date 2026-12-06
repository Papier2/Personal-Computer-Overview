//! The borderless mini-player window. Its content comes from whatever the
//! player module registered with `PanelRegistry::register_mini`; this file
//! draws the frame around it:
//!
//! * a card tinted toward the (album-art) accent,
//! * an optional faint spectrum behind the content (from `Bus::audio`),
//! * a border that glows gently with the beat when "React to audio" is on,
//! * hover-only expand/close buttons and a bottom-right resize grip.

use gpui::{
    AnyView, Bounds, Context, CursorStyle, Entity, IntoElement, MouseButton, ParentElement, Render,
    ResizeEdge, Styled, Window, canvas, div, fill, linear_color_stop, linear_gradient, point, prelude::*, px,
};
use vantage_core::bus::AudioLevels;
use vantage_core::config::ViewMode;
use vantage_ui::bus::Bus;
use vantage_ui::theme::mix;
use vantage_ui::widgets::{icon_button, tooltip, unavailable};
use vantage_ui::{ActiveTheme, Icon, PanelRegistry, Settings, UiPrefs};

pub struct MiniWindow {
    content: Option<AnyView>,
    audio: Entity<AudioLevels>,
    visualizer: bool,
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
        // Repaint with the audio only if something here uses it.
        let audio = Bus::audio(cx);
        cx.observe(&audio, |this: &mut Self, _, cx| {
            if this.visualizer || cx.theme().audio_reactive {
                cx.notify();
            }
        })
        .detach();
        Self { content, audio, visualizer: UiPrefs::get(cx).mini_visualizer }
    }
}

impl Render for MiniWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        self.visualizer = UiPrefs::get(cx).mini_visualizer;
        let body = match &self.content {
            Some(v) => v.clone().into_any_element(),
            None => unavailable("No mini-player registered", cx).into_any_element(),
        };
        let levels = self.audio.read(cx);
        let bars = if self.visualizer { levels.bars.clone() } else { Vec::new() };
        let active = !levels.bars.is_empty();

        let base = t.surface.opacity(t.opacity.max(0.85));
        let tinted = mix(t.surface, t.accent, 0.10).opacity(t.opacity.max(0.85));
        let border = if t.audio_reactive && active {
            mix(t.border_strong, t.accent_pulsed(), 0.35 + 0.45 * t.pulse)
        } else {
            t.border_strong
        };
        let radius = px(14.);

        div()
            .id("mini-root")
            .group("mini")
            .relative()
            .size_full()
            .rounded(radius)
            .border_1()
            .border_color(border)
            .bg(linear_gradient(90., linear_color_stop(base, 0.0), linear_color_stop(tinted, 1.0)))
            .overflow_hidden()
            .font_family(t.font_family.clone())
            .text_color(t.text)
            .text_size(m.text_md)
            // Drag the whole card to move the window (it has no title bar).
            // Double-click anywhere opens the dashboard again.
            .on_mouse_down(MouseButton::Left, |e, window, cx| {
                if e.click_count >= 2 {
                    crate::windows::switch_to(ViewMode::Dashboard, window, cx);
                } else {
                    window.start_window_move();
                }
            })
            .when(!bars.is_empty(), |d| {
                let color = t.accent;
                d.child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            let n = bars.len() as f32;
                            let gap = px(2.);
                            let bw = (bounds.size.width - gap * (n - 1.0)) / n;
                            let max_h = bounds.size.height * 0.5;
                            for (i, v) in bars.iter().enumerate() {
                                let h = max_h * v.clamp(0.0, 1.0);
                                if h < px(1.) {
                                    continue;
                                }
                                let x = bounds.origin.x + (bw + gap) * i as f32;
                                window.paint_quad(
                                    fill(
                                        Bounds::new(
                                            point(x, bounds.origin.y + bounds.size.height - h),
                                            gpui::size(bw, h),
                                        ),
                                        linear_gradient(
                                            180.,
                                            linear_color_stop(color.opacity(0.16), 0.0),
                                            linear_color_stop(color.opacity(0.02), 1.0),
                                        ),
                                    )
                                    .corner_radii(px(2.)),
                                );
                            }
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            })
            .child(div().relative().size_full().p(px(10.)).child(body))
            .child(
                div()
                    .absolute()
                    .top(px(4.))
                    .right(px(4.))
                    .flex()
                    .rounded(m.radius_small)
                    .bg(t.surface_raised.opacity(0.9))
                    .invisible()
                    .group_hover("mini", |s| s.visible())
                    .child(
                        icon_button("expand", Icon::Maximize, px(12.), cx)
                            .tooltip(tooltip("Open dashboard"))
                            .on_click(|_, window, cx| {
                                crate::windows::switch_to(ViewMode::Dashboard, window, cx)
                            }),
                    )
                    .child(icon_button("close", Icon::Close, px(12.), cx).tooltip(tooltip("Quit")).on_click(
                        |_, _, cx| {
                            Settings::save(cx);
                            cx.quit()
                        },
                    )),
            )
            .child(
                // Borderless windows get no resize frame from KWin: add a grip.
                div()
                    .id("mini-resize")
                    .absolute()
                    .right_0()
                    .bottom_0()
                    .size(px(14.))
                    .cursor(CursorStyle::ResizeUpLeftDownRight)
                    .invisible()
                    .group_hover("mini", |s| s.visible())
                    .child(Icon::ResizeCorner.el().size(px(10.)).text_color(t.text_faint))
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        cx.stop_propagation();
                        window.start_window_resize(ResizeEdge::BottomRight);
                    }),
            )
    }
}
