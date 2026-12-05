//! Music player (Hummingbird-inspired). Owned by the Music Player workstream.
//!
//! SKELETON STATUS: this crate currently provides only the *interface* the
//! rest of the app relies on, so the dashboard and mini-player mode work end
//! to end:
//! * `player.now_playing` panel and the mini-player view, both driven purely
//!   by `Bus::now_playing` and sending `PlayerCommand`s via `Bus::send`.
//! * No audio engine yet: commands are drained and logged.
//!
//! The workstream replaces the command drain with a real engine (library
//! scan, decoding, queue, playlists, album art) that publishes `NowPlaying`
//! on the bus and calls `Bus::set_album_accent` when art changes.

pub mod mini;

use gpui::{App, AppContext as _};
use vantage_ui::bus::Bus;
use vantage_ui::{Icon, PanelDescriptor, PanelRegistry};

pub fn init(cx: &mut App) {
    if let Some(rx) = Bus::take_player_commands(cx) {
        // Placeholder engine: log and drop. Replace in Phase 3.
        cx.background_executor()
            .spawn(async move {
                while let Ok(cmd) = rx.recv_async().await {
                    log::info!("player (not implemented yet) got {cmd:?}");
                }
            })
            .detach();
    }
    PanelRegistry::register(
        cx,
        PanelDescriptor::new("player.now_playing", "Now playing", Icon::Music, (2, 1), |_, cx| {
            cx.new(|cx| mini::NowPlayingView::new(false, cx)).into()
        }),
    );
    PanelRegistry::register_mini(cx, |_, cx| cx.new(|cx| mini::NowPlayingView::new(true, cx)).into());
}
