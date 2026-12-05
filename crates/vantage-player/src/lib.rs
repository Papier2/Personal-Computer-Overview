//! Music player (Hummingbird-inspired). Owned by the Music Player workstream.
//!
//! * [`library`]   – scans `~/Music` + configured dirs, reads tags/art (lofty),
//!   caches metadata, groups by album/artist/genre, search.
//! * [`engine`]    – playback thread (rodio → cpal/ALSA → PipeWire): queue,
//!   seek, volume, shuffle/repeat, resume of the last session.
//! * [`queue`]     – the play queue logic (pure, tested).
//! * [`playlists`] – `.m3u8` playlists in `~/.local/share/vantage/playlists`.
//! * [`art`]       – album-art accent colour for the theme.
//! * [`store`]     – GPUI state + bus/settings bridges, file watching.
//! * [`views`] / [`mini`] – library and queue panels, now-playing/mini-player.
//!
//! Settings live in `[modules.player]` (see [`settings::PlayerSettings`]).

pub mod art;
pub mod engine;
pub mod library;
pub mod mini;
pub mod playlists;
pub mod queue;
pub mod settings;
pub mod store;
pub mod ui;
pub mod views;

use gpui::{App, AppContext as _};
use vantage_ui::{Icon, PanelDescriptor, PanelRegistry};

pub fn init(cx: &mut App) {
    let store = store::PlayerStore::start(cx);
    let s = store.clone();
    PanelRegistry::register(
        cx,
        PanelDescriptor::new("player.library", "Library", Icon::Music, (2, 2), move |_, cx| {
            let s = s.clone();
            cx.new(|cx| views::LibraryPanel::new(s, cx)).into()
        }),
    );
    PanelRegistry::register(
        cx,
        PanelDescriptor::new("player.queue", "Queue", Icon::Layout, (1, 2), move |_, cx| {
            let s = store.clone();
            cx.new(|cx| views::QueuePanel::new(s, cx)).into()
        }),
    );
    PanelRegistry::register(
        cx,
        PanelDescriptor::new("player.now_playing", "Now playing", Icon::Music, (2, 1), |_, cx| {
            cx.new(|cx| mini::NowPlayingView::new(false, cx)).into()
        }),
    );
    PanelRegistry::register_mini(cx, |_, cx| cx.new(|cx| mini::NowPlayingView::new(true, cx)).into());
}
