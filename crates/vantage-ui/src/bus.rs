//! Live cross-module state, held as GPUI entities on the [`Bus`] global.
//!
//! * Read: `Bus::now_playing(cx).read(cx)`; to re-render on change,
//!   `cx.observe(&Bus::now_playing(cx), |_, _, cx| cx.notify()).detach()`.
//! * Write: only the owning module writes (see `vantage_core::bus` docs).
//! * Player commands: anyone calls [`Bus::send`]; the player module calls
//!   [`Bus::take_player_commands`] once at init and drains the receiver.
//!
//! The types are defined GUI-free in `vantage_core::bus`.

use gpui::{App, AppContext as _, Entity, Global};
use vantage_core::bus::{AudioLevels, NowPlaying, PlayerCommand, Rgb};

use crate::theme::Theme;

pub struct Bus {
    now_playing: Entity<Option<NowPlaying>>,
    audio: Entity<AudioLevels>,
    player_tx: flume::Sender<PlayerCommand>,
    player_rx: Option<flume::Receiver<PlayerCommand>>,
}

impl Global for Bus {}

impl Bus {
    /// Called once by the app before any module `init`.
    pub fn init(cx: &mut App) {
        let (player_tx, player_rx) = flume::unbounded();
        let bus = Bus {
            now_playing: cx.new(|_| None),
            audio: cx.new(|_| AudioLevels::default()),
            player_tx,
            player_rx: Some(player_rx),
        };
        cx.set_global(bus);
    }

    pub fn now_playing(cx: &App) -> Entity<Option<NowPlaying>> {
        cx.global::<Self>().now_playing.clone()
    }

    pub fn audio(cx: &App) -> Entity<AudioLevels> {
        cx.global::<Self>().audio.clone()
    }

    /// Sends a command to the player. Silently dropped if no player is running.
    pub fn send(cx: &App, cmd: PlayerCommand) {
        let _ = cx.global::<Self>().player_tx.send(cmd);
    }

    /// The player module takes the receiving end exactly once.
    pub fn take_player_commands(cx: &mut App) -> Option<flume::Receiver<PlayerCommand>> {
        cx.global_mut::<Self>().player_rx.take()
    }

    /// Sets (or clears) the album-art accent and repaints every window.
    /// Respects the user's "dynamic accent" setting, keeps the colour
    /// readable on the current palette, and cross-fades when animations are on.
    pub fn set_album_accent(cx: &mut App, color: Option<Rgb>) {
        crate::theme::animate_accent(cx, color);
    }

    /// Sets the audio pulse (0..=1) used for audio-reactive accents.
    /// Does not force a repaint: animated views repaint on their own.
    pub fn set_pulse(cx: &mut App, pulse: f32) {
        cx.global_mut::<Theme>().pulse = pulse.clamp(0.0, 1.0);
    }
}
