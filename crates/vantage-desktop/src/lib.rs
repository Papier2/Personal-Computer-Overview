//! Desktop controls & KDE integration. Owned by the Linux/KDE Integration
//! workstream.
//!
//! Everything runs as the logged-in user through the same interfaces Plasma's
//! own applets use; nothing calls `sudo`/`pkexec`. Actions that polkit guards
//! (Wi-Fi toggle, reboot/shutdown on some setups) are *queried* first and
//! labelled "needs password" in the UI, and are invoked with
//! `interactive = true` so polkit shows its own prompt.
//!
//! * [`model`]   – GUI-free state and commands.
//! * [`audio`]   – volume/output device via `pactl` (PipeWire), `wpctl` fallback.
//! * [`system`]  – brightness, battery, Wi-Fi, Bluetooth, power profiles, power
//!   actions over D-Bus (`zbus`).
//! * [`games`]   – Steam library, running-game detection, GameMode, launching.
//! * [`mpris`]   – MPRIS server so KDE media controls drive `vantage-player`.
//! * [`service`] – the background thread tying it together.
//! * [`panels`]  – `desktop.controls`, `desktop.devices`, `desktop.power`,
//!   `desktop.gaming`.

pub mod audio;
mod dbus;
pub mod games;
pub mod model;
pub mod mpris;
pub mod panels;
pub mod service;
pub mod system;

use std::sync::Arc;

use gpui::{App, AppContext as _, Context, Entity, Global};
use vantage_ui::bus::Bus;

pub use games::GamingState;
pub use model::{DesktopCommand, DesktopState, PowerAction};

/// Live desktop state for panels (and, later, other modules such as a gaming
/// layout): `cx.global::<DesktopHandle>().0`.
pub struct DesktopStore {
    pub state: DesktopState,
    pub gaming: GamingState,
    /// True once the first gaming poll arrived.
    pub gaming_loaded: bool,
    service: service::Handle,
    visibility: Arc<service::Visibility>,
}

#[derive(Clone)]
pub struct DesktopHandle(pub Entity<DesktopStore>);
impl Global for DesktopHandle {}

impl DesktopStore {
    /// Sends a command to the service thread, applying an optimistic update
    /// first so sliders and toggles respond instantly.
    pub fn send(&mut self, c: DesktopCommand, cx: &mut Context<Self>) {
        self.apply_optimistic(&c);
        cx.notify();
        self.service.send(c);
    }

    fn apply_optimistic(&mut self, c: &DesktopCommand) {
        let s = &mut self.state;
        match c {
            DesktopCommand::SetVolume(v) => {
                if let Ok(a) = &mut s.audio {
                    let def = a.default_sink.clone();
                    if let Some(sink) = a.sinks.iter_mut().find(|k| k.name == def) {
                        sink.volume = *v;
                        sink.muted = false;
                    }
                }
            }
            DesktopCommand::ToggleMute => {
                if let Ok(a) = &mut s.audio {
                    let def = a.default_sink.clone();
                    if let Some(sink) = a.sinks.iter_mut().find(|k| k.name == def) {
                        sink.muted = !sink.muted;
                    }
                }
            }
            DesktopCommand::SetDefaultSink(n) => {
                if let Ok(a) = &mut s.audio {
                    a.default_sink = n.clone();
                }
            }
            DesktopCommand::SetBrightness { display, value } => {
                if let Ok(ds) = &mut s.displays
                    && let Some(d) = ds.iter_mut().find(|d| &d.id == display)
                {
                    d.brightness = *value;
                }
            }
            DesktopCommand::SetWifi(on) => {
                if let Ok(w) = &mut s.wifi {
                    w.enabled = *on;
                }
            }
            DesktopCommand::SetBluetooth(on) => {
                if let Ok(b) = &mut s.bluetooth {
                    b.powered = *on;
                }
            }
            DesktopCommand::SetPowerProfile(p) => {
                if let Ok(pp) = &mut s.power_profiles {
                    pp.active = p.clone();
                }
            }
            _ => {}
        }
    }

    pub(crate) fn visibility(&self) -> &Arc<service::Visibility> {
        &self.visibility
    }

    pub(crate) fn service(&self) -> &service::Handle {
        &self.service
    }
}

/// Starts the desktop service and the MPRIS bridge, and registers panels.
pub fn init(cx: &mut App) {
    let visibility = Arc::new(service::Visibility::default());
    let (handle, updates) = service::spawn(visibility.clone());
    let store = cx.new(|cx| {
        cx.spawn(async move |this, cx| {
            while let Ok(u) = updates.recv_async().await {
                let alive = this.update(cx, |s: &mut DesktopStore, cx| {
                    match u {
                        service::Update::State(st) => s.state = *st,
                        service::Update::Gaming(g) => {
                            s.gaming = g;
                            s.gaming_loaded = true;
                        }
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        DesktopStore {
            state: DesktopState::default(),
            gaming: GamingState::default(),
            gaming_loaded: false,
            service: handle,
            visibility,
        }
    });
    cx.set_global(DesktopHandle(store.clone()));
    if cx.has_global::<Bus>() {
        init_mpris(cx);
    }
    panels::register(store, cx);
}

/// Bridges `Bus::now_playing` ⇄ MPRIS.
fn init_mpris(cx: &mut App) {
    let (cmd_tx, cmd_rx) = flume::unbounded();
    let np_tx = mpris::spawn(cmd_tx);
    let now_playing = Bus::now_playing(cx);
    let _ = np_tx.send(now_playing.read(cx).clone());
    cx.observe(&now_playing, move |np, cx| {
        let _ = np_tx.send(np.read(cx).clone());
    })
    .detach();
    cx.spawn(async move |cx| {
        while let Ok(cmd) = cmd_rx.recv_async().await {
            if cx.update(|cx| Bus::send(cx, cmd)).is_err() {
                break;
            }
        }
    })
    .detach();
}
