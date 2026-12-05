//! The desktop service thread: owns the D-Bus connections, polls state while
//! a desktop panel is visible, and executes commands from the UI.
//!
//! * Polls every [`POLL`] while at least one panel is on screen; idles (no
//!   D-Bus traffic, no process spawns) otherwise.
//! * Audio changes made elsewhere (volume keys, the KDE applet) arrive
//!   instantly via a `pactl subscribe` watcher thread.
//! * Only changed state is sent to the UI, so idle panels don't repaint.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use zbus::blocking::Connection;

use crate::games::{GameWatcher, GamingState};
use crate::model::{DesktopCommand, DesktopState};
use crate::{audio, games, system};

pub const POLL: Duration = Duration::from_secs(3);

pub enum Update {
    State(Box<DesktopState>),
    Gaming(GamingState),
}

/// How many panels of each kind are visible; panels bump these on creation
/// and drop them on `Drop`.
#[derive(Default)]
pub struct Visibility {
    pub controls: AtomicUsize,
    pub gaming: AtomicUsize,
}

enum Msg {
    Cmd(DesktopCommand),
    AudioChanged,
}

pub struct Handle {
    tx: flume::Sender<Msg>,
}

impl Handle {
    pub fn send(&self, c: DesktopCommand) {
        let _ = self.tx.send(Msg::Cmd(c));
    }
}

pub fn spawn(vis: Arc<Visibility>) -> (Handle, flume::Receiver<Update>) {
    let (tx, rx) = flume::unbounded();
    let (up_tx, up_rx) = flume::unbounded();
    let watch_tx = tx.clone();
    let _ = std::thread::Builder::new().name("vantage-desktop".into()).spawn(move || {
        Service::new(vis, up_tx).run(rx);
    });
    // Watcher thread: lives as long as pactl does (i.e. the session).
    let _ = std::thread::Builder::new().name("vantage-pactl-watch".into()).spawn(move || {
        if let Err(e) = audio::watch(|| watch_tx.send(Msg::AudioChanged).is_ok()) {
            log::debug!("audio change watcher unavailable: {e:#}");
        }
    });
    (Handle { tx }, up_rx)
}

struct Service {
    vis: Arc<Visibility>,
    out: flume::Sender<Update>,
    session: Option<Connection>,
    system: Option<Connection>,
    state: DesktopState,
    sent: Option<DesktopState>,
    games: GameWatcher,
    sent_games: Option<GamingState>,
}

impl Service {
    fn new(vis: Arc<Visibility>, out: flume::Sender<Update>) -> Self {
        let session = Connection::session().map_err(|e| log::warn!("no D-Bus session bus: {e}")).ok();
        let system = Connection::system().map_err(|e| log::warn!("no D-Bus system bus: {e}")).ok();
        Self {
            vis,
            out,
            session,
            system,
            state: DesktopState::default(),
            sent: None,
            games: GameWatcher::new(),
            sent_games: None,
        }
    }

    fn run(mut self, rx: flume::Receiver<Msg>) {
        let mut next_poll = Instant::now();
        loop {
            let timeout = next_poll.saturating_duration_since(Instant::now());
            match rx.recv_timeout(timeout) {
                Ok(Msg::Cmd(c)) => {
                    self.handle(c);
                    self.publish();
                }
                Ok(Msg::AudioChanged) => {
                    // Volume-key repeats send bursts; one read covers them.
                    std::thread::sleep(Duration::from_millis(30));
                    while let Ok(Msg::AudioChanged) = rx.try_recv() {}
                    if self.vis.controls.load(Ordering::Relaxed) > 0 {
                        self.state.audio = audio::read();
                        self.publish();
                    }
                }
                Err(flume::RecvTimeoutError::Timeout) => {
                    self.poll();
                    next_poll = Instant::now() + POLL;
                }
                Err(flume::RecvTimeoutError::Disconnected) => return,
            }
            if self.out.is_disconnected() {
                return;
            }
        }
    }

    fn poll(&mut self) {
        if self.vis.controls.load(Ordering::Relaxed) > 0 {
            self.poll_all();
            self.publish();
        }
        if self.vis.gaming.load(Ordering::Relaxed) > 0 {
            let g = self.games.poll(self.session.as_ref());
            if self.sent_games.as_ref() != Some(&g) {
                let _ = self.out.send(Update::Gaming(g.clone()));
                self.sent_games = Some(g);
            }
        }
    }

    fn poll_all(&mut self) {
        let s = &mut self.state;
        s.audio = audio::read();
        s.displays = system::read_brightness(self.session.as_ref());
        match &self.system {
            Some(sys) => {
                s.battery = system::read_battery(sys);
                s.peripherals = system::read_peripherals(sys);
                s.wifi = system::read_wifi(sys);
                s.bluetooth = system::read_bluetooth(sys);
                s.power_profiles = system::read_power_profiles(sys);
                s.power = system::read_power_caps(sys);
            }
            None => {
                let e = "No D-Bus system bus".to_string();
                s.battery = Err(e.clone());
                s.wifi = Err(e.clone());
                s.bluetooth = Err(e.clone());
                s.power_profiles = Err(e);
            }
        }
    }

    fn publish(&mut self) {
        if self.sent.as_ref() != Some(&self.state) {
            let _ = self.out.send(Update::State(Box::new(self.state.clone())));
            self.sent = Some(self.state.clone());
        }
    }

    fn handle(&mut self, c: DesktopCommand) {
        let sys = self.system.as_ref();
        let ses = self.session.as_ref();
        let need_sys = || sys.ok_or_else(|| anyhow::anyhow!("No D-Bus system bus"));
        let result: anyhow::Result<()> = match &c {
            DesktopCommand::SetVolume(v) => audio::set_volume(*v, self.state.audio.as_ref().ok()),
            DesktopCommand::ToggleMute => audio::toggle_mute(self.state.audio.as_ref().ok()),
            DesktopCommand::SetDefaultSink(n) => audio::set_default_sink(n),
            DesktopCommand::SetBrightness { display, value } => {
                system::set_brightness(ses, sys, display, *value)
            }
            DesktopCommand::SetWifi(on) => need_sys().and_then(|s| system::set_wifi(s, *on)),
            DesktopCommand::SetBluetooth(on) => match &self.state.bluetooth {
                Ok(bt) => need_sys().and_then(|s| system::set_bluetooth(s, &bt.adapter_path, *on)),
                Err(e) => Err(anyhow::anyhow!("{e}")),
            },
            DesktopCommand::SetPowerProfile(p) => need_sys().and_then(|s| system::set_power_profile(s, p)),
            DesktopCommand::Power(a) => system::power(ses, sys, *a),
            DesktopCommand::LaunchGame(id) => games::launch(*id),
            DesktopCommand::Refresh => Ok(()),
        };
        match result {
            Ok(()) => self.state.last_error = None,
            Err(e) => {
                log::warn!("{c:?} failed: {e:#}");
                self.state.last_error = Some(crate::dbus::short_error(&e));
            }
        }
        // Read back what actually happened.
        if self.vis.controls.load(Ordering::Relaxed) > 0 {
            match c {
                DesktopCommand::SetVolume(_)
                | DesktopCommand::ToggleMute
                | DesktopCommand::SetDefaultSink(_) => self.state.audio = audio::read(),
                DesktopCommand::SetBrightness { .. } => {
                    self.state.displays = system::read_brightness(self.session.as_ref())
                }
                DesktopCommand::LaunchGame(_) | DesktopCommand::Power(_) => {}
                _ => self.poll_all(),
            }
        }
    }
}
