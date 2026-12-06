//! Feral GameMode on the session bus. Every method used here is
//! unprivileged. Also finds the running Steam game among the user's own
//! processes (via `SteamAppId` in its environment) so it can be registered
//! or pinned to cores.

use anyhow::{Result, bail};
use zbus::blocking::Connection;
use zbus::zvariant::OwnedObjectPath;

const DEST: &str = "com.feralinteractive.GameMode";
const PATH: &str = "/com/feralinteractive/GameMode";
const IFACE: &str = "com.feralinteractive.GameMode";

#[derive(Debug, Clone, PartialEq)]
pub struct Game {
    pub pid: u32,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GameModeState {
    /// None = GameMode isn't installed/running.
    pub available: bool,
    pub registered: Vec<Game>,
    /// The running Steam game, if any (not necessarily in GameMode).
    pub steam_game: Option<Game>,
}

pub fn read(session: Option<&Connection>) -> GameModeState {
    let mut st = GameModeState { steam_game: running_steam_game(), ..Default::default() };
    let Some(session) = session else { return st };
    if let Ok(reply) = session.call_method(Some(DEST), PATH, Some(IFACE), "ListGames", &()) {
        st.available = true;
        if let Ok(list) = reply.body().deserialize::<Vec<(i32, OwnedObjectPath)>>() {
            st.registered = list
                .into_iter()
                .filter(|(pid, _)| *pid > 0)
                .map(|(pid, _)| Game { pid: pid as u32, name: proc_name(pid as u32) })
                .collect();
        }
    }
    st
}

pub fn register(session: &Connection, pid: u32) -> Result<()> {
    let me = std::process::id() as i32;
    let rc: i32 = session
        .call_method(Some(DEST), PATH, Some(IFACE), "RegisterGameByPID", &(me, pid as i32))?
        .body()
        .deserialize()?;
    match rc {
        0 => Ok(()),
        -2 => bail!("GameMode rejected this process (check its config's whitelist/blacklist)"),
        _ => bail!("GameMode couldn't register the game"),
    }
}

pub fn unregister(session: &Connection, pid: u32) -> Result<()> {
    let me = std::process::id() as i32;
    let _: i32 = session
        .call_method(Some(DEST), PATH, Some(IFACE), "UnregisterGameByPID", &(me, pid as i32))?
        .body()
        .deserialize()?;
    Ok(())
}

fn proc_name(pid: u32) -> String {
    std::fs::read_to_string(format!("/proc/{pid}/comm")).map(|s| s.trim().to_string()).unwrap_or_default()
}

/// Steam's own helper processes carry `SteamAppId` too; skip them.
const STEAM_HELPERS: &[&str] = &[
    "steam",
    "steamwebhelper",
    "reaper",
    "pressure-vessel",
    "pv-bwrap",
    "srt-bwrap",
    "wineserver",
    "wine64-preloader",
    "wine-preloader",
    "proton",
    "python3",
    "sh",
    "bash",
    "gamemoded",
    "explorer.exe",
    "services.exe",
    "winedevice.exe",
    "plugplay.exe",
    "rpcss.exe",
    "svchost.exe",
    "steam.exe",
    "tabtip.exe",
    "conhost.exe",
    "start.exe",
];

/// The user's own process that looks like the running game: has a
/// `SteamAppId` (or `STEAM_COMPAT_APP_ID`) != 0 and isn't a Steam/Proton
/// helper. Picks the one using the most memory.
pub fn running_steam_game() -> Option<Game> {
    // SAFETY: getuid has no preconditions.
    let me = unsafe { libc::getuid() };
    let mut best: Option<(u64, Game)> = None;
    for e in std::fs::read_dir("/proc").ok()?.flatten() {
        let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else { continue };
        use std::os::unix::fs::MetadataExt;
        if e.metadata().ok().map(|m| m.uid()) != Some(me) {
            continue;
        }
        let Ok(env) = std::fs::read(format!("/proc/{pid}/environ")) else { continue };
        let has_app = env.split(|b| *b == 0).any(|kv| {
            let kv = String::from_utf8_lossy(kv);
            (kv.starts_with("SteamAppId=") || kv.starts_with("STEAM_COMPAT_APP_ID="))
                && !kv.ends_with("=0")
                && !kv.ends_with('=')
        });
        if !has_app {
            continue;
        }
        let name = proc_name(pid);
        if STEAM_HELPERS.iter().any(|h| name.eq_ignore_ascii_case(h)) {
            continue;
        }
        let rss = std::fs::read_to_string(format!("/proc/{pid}/statm"))
            .ok()
            .and_then(|s| s.split_whitespace().nth(1).and_then(|v| v.parse::<u64>().ok()))
            .unwrap_or(0);
        if best.as_ref().is_none_or(|(r, _)| rss > *r) {
            best = Some((rss, Game { pid, name }));
        }
    }
    best.map(|(_, g)| g)
}
