//! Now-playing card, used both as a dashboard panel and as the mini-player.
//! Renders only from `Bus::now_playing`, so it works with any engine.

use std::time::Duration;

use gpui::{
    Context, Entity, FontWeight, IntoElement, ParentElement, Render, Styled, Window, div, img, prelude::*,
    px, relative,
};
use vantage_core::bus::{NowPlaying, PlaybackState, PlayerCommand};
use vantage_core::format;
use vantage_ui::bus::Bus;
use vantage_ui::widgets::icon_button;
use vantage_ui::{ActiveTheme, Icon};

pub struct NowPlayingView {
    now: Entity<Option<NowPlaying>>,
    mini: bool,
}

impl NowPlayingView {
    pub fn new(mini: bool, cx: &mut Context<Self>) -> Self {
        let now = Bus::now_playing(cx);
        cx.observe(&now, |_, _, cx| cx.notify()).detach();
        Self { now, mini }
    }
}

impl Render for NowPlayingView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let np = self.now.read(cx).clone();
        let art_size = if self.mini { px(72.) } else { px(84.) };

        let art = div()
            .size(art_size)
            .flex_none()
            .rounded(m.radius)
            .overflow_hidden()
            .bg(t.surface_hover)
            .flex()
            .items_center()
            .justify_center();
        let art = match np.as_ref().and_then(|n| n.art_path.clone()) {
            Some(path) => art.child(img(path).size_full()),
            None => art.child(Icon::Music.el().size(px(28.)).text_color(t.text_faint)),
        };

        let (title, artist, playing, progress, times) = match &np {
            Some(n) => {
                let dur = n.duration.unwrap_or(Duration::ZERO);
                let p = if dur.is_zero() { 0.0 } else { n.position.as_secs_f32() / dur.as_secs_f32() };
                (
                    n.title.clone(),
                    format!("{} — {}", n.artist, n.album),
                    n.state == PlaybackState::Playing,
                    p,
                    format!("{} / {}", format::clock(n.position), format::clock(dur)),
                )
            }
            None => (
                "Nothing playing".to_string(),
                "Music player arrives in Phase 3".to_string(),
                false,
                0.0,
                String::new(),
            ),
        };

        let controls = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(
                icon_button("prev", Icon::Previous, px(14.), cx)
                    .on_click(|_, _, cx| Bus::send(cx, PlayerCommand::Previous)),
            )
            .child(
                icon_button("playpause", if playing { Icon::Pause } else { Icon::Play }, px(18.), cx)
                    .on_click(|_, _, cx| Bus::send(cx, PlayerCommand::PlayPause)),
            )
            .child(
                icon_button("next", Icon::Next, px(14.), cx)
                    .on_click(|_, _, cx| Bus::send(cx, PlayerCommand::Next)),
            );

        div().size_full().flex().items_center().gap(px(12.)).child(art).child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(m.text_lg)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text)
                        .truncate()
                        .child(title),
                )
                .child(div().text_size(m.text_sm).text_color(t.text_muted).truncate().child(artist))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(controls)
                        .child(div().flex_1().h(px(4.)).rounded_full().bg(t.surface_hover).child(
                            div().h_full().w(relative(progress.clamp(0.0, 1.0))).rounded_full().bg(t.accent),
                        ))
                        .child(
                            div()
                                .text_size(m.text_xs)
                                .text_color(t.text_faint)
                                .font_family(t.mono_font_family.clone())
                                .child(times),
                        ),
                ),
        )
    }
}
