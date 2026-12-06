//! Background thread: polls state every couple of seconds and runs user
//! actions, so D-Bus/socket/sysfs I/O never touches the UI thread. The GPUI
//! side is [`ControlStore`], updated over a channel (same pattern as
//! `vantage-sysmon`).

use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use gpui::{App, AppContext as _, Entity};
use zbus::blocking::Connection;

use crate::cpufreq::{self, CpuTuning, GpuTuning};
use crate::gamemode::{self, GameModeState};
use crate::lact::{self, Edit, LactState};
use crate::mangohud::{self, FpsSummary};
use crate::tuned::{self, TunedState};

#[derive(Debug, Clone, Default)]
pub struct ControlState {
    /// None = tuned not running / not installed; see `tuned_error`.
    pub tuned: Option<TunedState>,
    pub tuned_error: String,
    pub cpu: CpuTuning,
    pub gpus: Vec<GpuTuning>,
    pub gamemode: GameModeState,
    pub mangohud: Option<FpsSummary>,
    pub lact: LactState,
    /// A LACT change is applied and waits for Keep/Revert until this time.
    pub lact_pending_until: Option<Instant>,
    /// Last action result: (text, is_error).
    pub message: Option<(String, bool)>,
}

#[derive(Debug, Clone)]
pub enum Action {
    SwitchTuned(String),
    GameModeRegister(u32),
    GameModeUnregister(u32),
    /// pid, cpus (empty = all)
    Affinity(u32, Vec<usize>),
    Lact {
        gpu: String,
        edit: Edit,
    },
    LactConfirm(bool),
    Refresh,
}

/// LACT's default `apply_settings_timer`.
const LACT_CONFIRM_WINDOW: Duration = Duration::from_secs(5);

pub struct ControlStore {
    pub state: ControlState,
    tx: flume::Sender<Action>,
}

impl ControlStore {
    pub fn start(cx: &mut App) -> Entity<Self> {
        let (act_tx, act_rx) = flume::unbounded::<Action>();
        let (state_tx, state_rx) = flume::bounded::<ControlState>(2);
        thread::Builder::new()
            .name("vantage-control".into())
            .spawn(move || run(act_rx, state_tx))
            .expect("spawn control thread");
        cx.new(|cx| {
            cx.spawn(async move |this, cx| {
                while let Ok(s) = state_rx.recv_async().await {
                    if this
                        .update(cx, |st: &mut ControlStore, cx| {
                            st.state = s;
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
            Self { state: ControlState::default(), tx: act_tx }
        })
    }

    pub fn act(&self, a: Action) {
        let _ = self.tx.send(a);
    }
}

fn run(actions: flume::Receiver<Action>, out: flume::Sender<ControlState>) {
    let system = Connection::system().map_err(|e| log::warn!("control: no system bus: {e}")).ok();
    let session = Connection::session().map_err(|e| log::warn!("control: no session bus: {e}")).ok();
    let sock = Path::new(lact::SOCKET);
    let sys = Path::new("/sys");
    let mut st = ControlState::default();
    let mut last_mango: Option<Instant> = None;

    loop {
        // Poll.
        match system.as_ref().map(tuned::read) {
            Some(Ok(t)) => {
                st.tuned = Some(t);
                st.tuned_error.clear();
            }
            Some(Err(e)) => {
                st.tuned = None;
                st.tuned_error = short(&e);
            }
            None => {
                st.tuned = None;
                st.tuned_error = "no system D-Bus".into();
            }
        }
        st.cpu = cpufreq::cpu(sys);
        st.gpus = cpufreq::gpus(sys);
        st.gamemode = gamemode::read(session.as_ref());
        st.lact = lact::read(sock);
        if st.lact_pending_until.is_some_and(|t| Instant::now() > t) {
            st.lact_pending_until = None;
            st.message = Some(("GPU change not confirmed: LACT reverted it".into(), true));
        }
        if last_mango.is_none_or(|t| t.elapsed() > Duration::from_secs(30)) {
            st.mangohud = mangohud::log_dir().and_then(|d| mangohud::latest(&d));
            last_mango = Some(Instant::now());
        }
        if out.send(st.clone()).is_err() {
            return;
        }

        // Wait for an action or the next poll.
        let timeout =
            if st.lact_pending_until.is_some() { Duration::from_millis(500) } else { Duration::from_secs(2) };
        let action = match actions.recv_timeout(timeout) {
            Ok(a) => a,
            Err(flume::RecvTimeoutError::Timeout) => continue,
            Err(flume::RecvTimeoutError::Disconnected) => return,
        };
        let result: anyhow::Result<String> = match action {
            Action::Refresh => Ok(String::new()),
            Action::SwitchTuned(name) => match &system {
                Some(c) => tuned::switch(c, &name).map(|_| format!("tuned profile: {name}")),
                None => Err(anyhow::anyhow!("no system D-Bus")),
            },
            Action::GameModeRegister(pid) => match &session {
                Some(c) => gamemode::register(c, pid).map(|_| "GameMode on for the game".into()),
                None => Err(anyhow::anyhow!("no session D-Bus")),
            },
            Action::GameModeUnregister(pid) => match &session {
                Some(c) => gamemode::unregister(c, pid).map(|_| "GameMode off for the game".into()),
                None => Err(anyhow::anyhow!("no session D-Bus")),
            },
            Action::Affinity(pid, cpus) => crate::affinity::set(pid, &cpus).map(|n| {
                if cpus.is_empty() {
                    format!("Game may use all cores ({n} threads)")
                } else {
                    format!("Game pinned to {} CPUs ({n} threads)", cpus.len())
                }
            }),
            Action::Lact { gpu, edit } => match st.lact.gpus.iter().find(|g| g.id == gpu) {
                Some(g) => lact::apply(sock, g, &edit).map(|_| {
                    st.lact_pending_until = Some(Instant::now() + LACT_CONFIRM_WINDOW);
                    "Applied. Keep it?".into()
                }),
                None => Err(anyhow::anyhow!("GPU not found")),
            },
            Action::LactConfirm(keep) => {
                st.lact_pending_until = None;
                lact::confirm(sock, keep)
                    .map(|_| if keep { "GPU settings saved".into() } else { "GPU settings reverted".into() })
            }
        };
        st.message = match result {
            Ok(m) if m.is_empty() => st.message.take(),
            Ok(m) => Some((m, false)),
            Err(e) => Some((short(&e), true)),
        };
    }
}

fn short(e: &anyhow::Error) -> String {
    let s = format!("{e:#}");
    if s.contains("ServiceUnknown") || s.contains("was not provided by any .service files") {
        return "not installed or not running".into();
    }
    if s.contains("NotAuthorized") || s.contains("AccessDenied") || s.contains("PermissionDenied") {
        return "not allowed for this user (polkit denied)".into();
    }
    s.lines().next().unwrap_or("").chars().take(140).collect()
}
