//! Audio visualisation (CAVA-inspired). Owned by the Audio Visualisation
//! workstream.
//!
//! SKELETON STATUS: draws whatever `AudioLevels` are on the bus. No capture
//! yet, so it shows an honest "not connected" state. The workstream adds a
//! PipeWire capture thread (monitor of the default sink) + FFT that publishes
//! `AudioLevels` to `Bus::audio` at display rate and `Bus::set_pulse`.

use gpui::{
    App, AppContext as _, Bounds, Context, Entity, IntoElement, ParentElement, Render, Styled, Window,
    canvas, div, fill, linear_color_stop, linear_gradient, point, px,
};
use vantage_core::bus::AudioLevels;
use vantage_ui::bus::Bus;
use vantage_ui::widgets::unavailable;
use vantage_ui::{ActiveTheme, Icon, PanelDescriptor, PanelRegistry};

pub fn init(cx: &mut App) {
    PanelRegistry::register(
        cx,
        PanelDescriptor::new("audio.spectrum", "Spectrum", Icon::Wave, (1, 1), |_, cx| {
            cx.new(SpectrumView::new).into()
        }),
    );
}

pub struct SpectrumView {
    levels: Entity<AudioLevels>,
}

impl SpectrumView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let levels = Bus::audio(cx);
        cx.observe(&levels, |_, _, cx| cx.notify()).detach();
        Self { levels }
    }
}

impl Render for SpectrumView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bars = self.levels.read(cx).bars.clone();
        if bars.is_empty() {
            return unavailable("Audio capture arrives in Phase 4", cx).into_any_element();
        }
        div()
            .size_full()
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds: Bounds<gpui::Pixels>, _, window, cx| {
                        let t = cx.theme().clone();
                        let n = bars.len() as f32;
                        let gap = px(2.);
                        let bw = (bounds.size.width - gap * (n - 1.0)) / n;
                        for (i, v) in bars.iter().enumerate() {
                            let h = bounds.size.height * v.clamp(0.01, 1.0);
                            let x = bounds.origin.x + (bw + gap) * i as f32;
                            window.paint_quad(
                                fill(
                                    Bounds::new(
                                        point(x, bounds.origin.y + bounds.size.height - h),
                                        gpui::size(bw, h),
                                    ),
                                    linear_gradient(
                                        180.,
                                        linear_color_stop(t.chart[4], 0.0),
                                        linear_color_stop(t.accent, 1.0),
                                    ),
                                )
                                .corner_radii(px(2.)),
                            );
                        }
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}
