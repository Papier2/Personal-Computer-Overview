//! Now-playing card, used both as the `player.now_playing` dashboard panel
//! and as the mini-player window content.
//!
//! Renders only from `Bus::now_playing` and controls playback only through
//! `Bus::send`, so it works with any engine. The mini-player window frame
//! (vantage-app) draws the optional spectrum behind it. Adapts to its own
//! width: below ~300 px it drops shuffle/repeat and the volume slider.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Context, Entity, FontWeight, ImageSource, IntoElement, ObjectFit, ParentElement, Pixels, Render, Styled,
    StyledImage as _, Window, canvas, div, img, prelude::*, px,
};
use vantage_core::bus::{NowPlaying, PlaybackState, PlayerCommand, RepeatMode};
use vantage_core::format;
use vantage_ui::bus::Bus;
use vantage_ui::{ActiveTheme, Icon};

use crate::store::{PlayerHandle, repeat_label};
use crate::ui::{scrub_bar, tool_button};

pub struct NowPlayingView {
    now: Entity<Option<NowPlaying>>,
    mini: bool,
    /// Our laid-out width from the last frame, measured with a canvas.
    width: Rc<Cell<Pixels>>,
    /// Volume to restore when un-muting.
    unmute_to: f32,
}

impl NowPlayingView {
    pub fn new(mini: bool, cx: &mut Context<Self>) -> Self {
        let now = Bus::now_playing(cx);
        cx.observe(&now, |_, _, cx| cx.notify()).detach();
        Self { now, mini, width: Rc::new(Cell::new(px(400.))), unmute_to: 0.8 }
    }
}

/// Last playback error from the engine, if any (e.g. no output device).
fn engine_error(cx: &gpui::App) -> Option<String> {
    let store = cx.try_global::<PlayerHandle>()?.0.read(cx);
    store.status.read(cx).error.clone()
}

impl Render for NowPlayingView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let np = self.now.read(cx).clone();
        // In the mini window we know our size; drop the album line when short.
        let short = self.mini && window.viewport_size().height < px(96.);
        let narrow = self.width.get() < px(300.);
        let art_size = if narrow || short {
            px(52.)
        } else if self.mini {
            px(72.)
        } else {
            px(84.)
        };
        let width = self.width.clone();
        let measure = canvas(
            move |b, window, _| {
                if (b.size.width - width.get()).abs() > px(1.) {
                    width.set(b.size.width);
                    window.refresh();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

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
            Some(path) => art.child(img(ImageSource::from(path)).size_full().object_fit(ObjectFit::Cover)),
            None => art.child(Icon::Music.el().size(px(28.)).text_color(t.text_faint)),
        };

        let Some(n) = np else {
            let hint = engine_error(cx).unwrap_or_else(|| "Pick something in the Library panel".into());
            return div()
                .relative()
                .size_full()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(measure)
                .child(art)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .min_w_0()
                        .child(div().text_size(m.text_lg).text_color(t.text_muted).child("Nothing playing"))
                        .child(div().text_size(m.text_sm).text_color(t.text_faint).truncate().child(hint)),
                )
                .child(
                    div().flex_none().child(
                        tool_button("np-play", Icon::Play, px(18.), false, "Play", cx)
                            .on_click(|_, _, cx| Bus::send(cx, PlayerCommand::Play)),
                    ),
                )
                .into_any_element();
        };

        let dur = n.duration.unwrap_or(Duration::ZERO);
        let progress = if dur.is_zero() { 0.0 } else { n.position.as_secs_f32() / dur.as_secs_f32() };
        let playing = n.state == PlaybackState::Playing;
        let subtitle = match engine_error(cx) {
            Some(e) => div().text_color(t.warn).child(e),
            None if n.album.is_empty() || short => div().text_color(t.text_muted).child(n.artist.clone()),
            None => div().text_color(t.text_muted).child(format!("{} — {}", n.artist, n.album)),
        };

        let repeat_icon = div()
            .relative()
            .child(
                tool_button(
                    "np-repeat",
                    Icon::Repeat,
                    px(13.),
                    n.repeat != RepeatMode::Off,
                    repeat_label(n.repeat),
                    cx,
                )
                .on_click(|_, _, cx| Bus::send(cx, PlayerCommand::CycleRepeat)),
            )
            .when(n.repeat == RepeatMode::One, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom(px(1.))
                        .right(px(2.))
                        .text_size(px(8.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(t.accent)
                        .child("1"),
                )
            });

        let controls = div()
            .flex()
            .items_center()
            .gap(px(1.))
            .when(!narrow, |d| {
                d.child(
                    tool_button(
                        "np-shuffle",
                        Icon::Shuffle,
                        px(13.),
                        n.shuffle,
                        if n.shuffle { "Shuffle on" } else { "Shuffle off" },
                        cx,
                    )
                    .on_click(|_, _, cx| Bus::send(cx, PlayerCommand::ToggleShuffle)),
                )
            })
            .child(
                tool_button("np-prev", Icon::Previous, px(14.), false, "Previous", cx)
                    .on_click(|_, _, cx| Bus::send(cx, PlayerCommand::Previous)),
            )
            .child(
                div()
                    .id("np-playpause")
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(28.))
                    .rounded_full()
                    .bg(t.accent)
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.85))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| Bus::send(cx, PlayerCommand::PlayPause))
                    .child(
                        (if playing { Icon::Pause } else { Icon::Play })
                            .el()
                            .size(px(14.))
                            .text_color(t.background),
                    ),
            )
            .child(
                tool_button("np-next", Icon::Next, px(14.), false, "Next", cx)
                    .on_click(|_, _, cx| Bus::send(cx, PlayerCommand::Next)),
            )
            .when(!narrow, |d| d.child(repeat_icon));

        let volume = n.volume;
        let muted = volume <= 0.001;
        let unmute_to = self.unmute_to;
        let vol = div()
            .flex()
            .when(!narrow, |d| d.flex_1())
            .min_w(px(22.))
            .max_w(px(110.))
            .items_center()
            .gap(px(2.))
            .child(
                tool_button(
                    "np-mute",
                    if muted { Icon::VolumeMute } else { Icon::Volume },
                    px(13.),
                    false,
                    format!("Volume {:.0}%", volume * 100.0),
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if muted {
                        Bus::send(cx, PlayerCommand::SetVolume(unmute_to.max(0.05)));
                    } else {
                        this.unmute_to = volume;
                        Bus::send(cx, PlayerCommand::SetVolume(0.0));
                    }
                })),
            )
            .when(!narrow, |d| {
                d.child(scrub_bar("np-volume", volume, px(4.), t.text_muted, cx, |f, _, cx| {
                    Bus::send(cx, PlayerCommand::SetVolume(f))
                }))
            });

        let seek = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(m.text_xs)
            .text_color(t.text_faint)
            .font_family(t.mono_font_family.clone())
            .child(format::clock(n.position))
            .child(scrub_bar("np-seek", progress, px(4.), t.accent, cx, move |f, _, cx| {
                if !dur.is_zero() {
                    Bus::send(cx, PlayerCommand::Seek(dur.mul_f32(f)))
                }
            }))
            .child(if dur.is_zero() { "--:--".to_string() } else { format::clock(dur) });

        let body = div()
            .relative()
            .size_full()
            .flex()
            .items_center()
            .gap(px(if narrow { 8. } else { 12. }))
            .child(measure)
            .child(art)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(if short { 1. } else { 3. }))
                    .child(
                        div()
                            .text_size(m.text_lg)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text)
                            .truncate()
                            .child(n.title.clone()),
                    )
                    .child(subtitle.text_size(m.text_sm).truncate())
                    .child(
                        div().flex().items_center().justify_between().gap(px(8.)).child(controls).child(vol),
                    )
                    .child(seek),
            );

        body.into_any_element()
    }
}
