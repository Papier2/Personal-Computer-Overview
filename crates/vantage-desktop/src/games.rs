//! Game integration, user-level only:
//!
//! * **Steam library**: reads `libraryfolders.vdf` and `appmanifest_*.acf`
//!   from native (`~/.local/share/Steam`) and Flatpak
//!   (`~/.var/app/com.valvesoftware.Steam/…`) installs.
//! * **Running game**: Steam starts every game under its `reaper` helper with
//!   `SteamLaunch AppId=<id>` on the command line, so scanning
//!   `/proc/*/cmdline` (readable for our own processes) finds it without any
//!   Steam API.
//! * **GameMode**: Feral's `com.feralinteractive.GameMode` session service
//!   (installed on Nobara) reports how many games requested it.
//! * **Launching**: `xdg-open steam://rungameid/<id>`, which works for both
//!   native and Flatpak Steam and goes through Steam's own launch path.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct Game {
    pub app_id: u32,
    pub name: String,
    /// Unix seconds; 0 = never.
    pub last_played: u64,
    pub size_on_disk: u64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct GamingState {
    /// None = no Steam install found.
    pub steam_found: bool,
    /// Installed games, most recently played first.
    pub library: Vec<Game>,
    /// App ids currently running under Steam.
    pub running: Vec<u32>,
    /// Some(n) if GameMode is installed; n = games currently using it.
    pub gamemode_clients: Option<i32>,
}

impl GamingState {
    pub fn running_games(&self) -> impl Iterator<Item = (u32, &str)> {
        self.running.iter().map(|id| {
            let name = self
                .library
                .iter()
                .find(|g| g.app_id == *id)
                .map(|g| g.name.as_str())
                .unwrap_or("Unknown game");
            (*id, name)
        })
    }
}

// --------------------------------------------------------------- VDF parser

/// A Valve KeyValues ("VDF") node: either a string or a nested block.
#[derive(Debug, Clone, PartialEq)]
pub enum Vdf {
    Str(String),
    Block(Vec<(String, Vdf)>),
}

impl Vdf {
    /// Case-insensitive child lookup (Steam isn't consistent about case).
    pub fn get(&self, key: &str) -> Option<&Vdf> {
        match self {
            Vdf::Block(kv) => kv.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v),
            Vdf::Str(_) => None,
        }
    }

    pub fn str(&self, key: &str) -> Option<&str> {
        match self.get(key)? {
            Vdf::Str(s) => Some(s),
            Vdf::Block(_) => None,
        }
    }

    pub fn children(&self) -> &[(String, Vdf)] {
        match self {
            Vdf::Block(kv) => kv,
            Vdf::Str(_) => &[],
        }
    }
}

/// Parses text VDF into a root block. Tolerant: unknown syntax is skipped.
pub fn parse_vdf(src: &str) -> Vdf {
    let tokens = tokenize(src);
    let mut pos = 0;
    Vdf::Block(parse_block(&tokens, &mut pos))
}

#[derive(Debug, PartialEq)]
enum Tok {
    Str(String),
    Open,
    Close,
}

fn tokenize(src: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut chars = src.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' => out.push(Tok::Open),
            '}' => out.push(Tok::Close),
            '"' => {
                let mut s = String::new();
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some('n') => s.push('\n'),
                            Some('t') => s.push('\t'),
                            Some(o) => s.push(o),
                            None => {}
                        },
                        o => s.push(o),
                    }
                }
                out.push(Tok::Str(s));
            }
            '/' if chars.peek() == Some(&'/') => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            c if c.is_whitespace() => {}
            c => {
                // Unquoted token.
                let mut s = String::from(c);
                while let Some(&n) = chars.peek() {
                    if n.is_whitespace() || n == '{' || n == '}' || n == '"' {
                        break;
                    }
                    s.push(n);
                    chars.next();
                }
                out.push(Tok::Str(s));
            }
        }
    }
    out
}

fn parse_block(t: &[Tok], pos: &mut usize) -> Vec<(String, Vdf)> {
    let mut out = Vec::new();
    while *pos < t.len() {
        match &t[*pos] {
            Tok::Close => {
                *pos += 1;
                break;
            }
            Tok::Open => {
                *pos += 1; // stray brace
            }
            Tok::Str(k) => {
                let key = k.clone();
                *pos += 1;
                match t.get(*pos) {
                    Some(Tok::Str(v)) => {
                        out.push((key, Vdf::Str(v.clone())));
                        *pos += 1;
                    }
                    Some(Tok::Open) => {
                        *pos += 1;
                        out.push((key, Vdf::Block(parse_block(t, pos))));
                    }
                    _ => {}
                }
            }
        }
    }
    out
}

// ------------------------------------------------------------------- Steam

/// Steam data dirs that exist, deduplicated (`~/.steam/steam` is usually a
/// symlink to `~/.local/share/Steam`).
pub fn steam_roots(home: &Path) -> Vec<PathBuf> {
    let candidates = [
        home.join(".local/share/Steam"),
        home.join(".steam/steam"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
        home.join(".var/app/com.valvesoftware.Steam/data/Steam"),
    ];
    let mut out: Vec<PathBuf> = Vec::new();
    for c in candidates {
        if let Ok(real) = c.canonicalize()
            && real.join("steamapps").is_dir()
            && !out.contains(&real)
        {
            out.push(real);
        }
    }
    out
}

/// Library folders listed in `steamapps/libraryfolders.vdf` (always includes
/// the root itself).
pub fn library_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![root.to_path_buf()];
    if let Ok(src) = std::fs::read_to_string(root.join("steamapps/libraryfolders.vdf")) {
        let vdf = parse_vdf(&src);
        if let Some(folders) = vdf.get("libraryfolders") {
            for (_, f) in folders.children() {
                if let Some(p) = f.str("path") {
                    let p = PathBuf::from(p);
                    if !dirs.contains(&p) {
                        dirs.push(p);
                    }
                }
            }
        }
    }
    dirs
}

/// Steam runtime/tool "apps" that aren't games.
fn is_tool(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("proton")
        || n.starts_with("steam linux runtime")
        || n.starts_with("steamworks common")
        || n.starts_with("steamvr")
        || n.contains("redistributable")
}

pub fn parse_manifest(src: &str) -> Option<Game> {
    let vdf = parse_vdf(src);
    let st = vdf.get("AppState")?;
    let name = st.str("name")?.to_string();
    if is_tool(&name) {
        return None;
    }
    Some(Game {
        app_id: st.str("appid")?.parse().ok()?,
        name,
        last_played: st.str("LastPlayed").and_then(|s| s.parse().ok()).unwrap_or(0),
        size_on_disk: st.str("SizeOnDisk").and_then(|s| s.parse().ok()).unwrap_or(0),
    })
}

pub fn scan_library(home: &Path) -> (bool, Vec<Game>) {
    let roots = steam_roots(home);
    let mut games: HashMap<u32, Game> = HashMap::new();
    for root in &roots {
        for lib in library_dirs(root) {
            let Ok(entries) = std::fs::read_dir(lib.join("steamapps")) else { continue };
            for e in entries.flatten() {
                let name = e.file_name();
                let name = name.to_string_lossy();
                if !(name.starts_with("appmanifest_") && name.ends_with(".acf")) {
                    continue;
                }
                if let Some(g) = std::fs::read_to_string(e.path()).ok().and_then(|s| parse_manifest(&s)) {
                    games.insert(g.app_id, g);
                }
            }
        }
    }
    let mut list: Vec<Game> = games.into_values().collect();
    list.sort_by(|a, b| b.last_played.cmp(&a.last_played).then_with(|| a.name.cmp(&b.name)));
    (!roots.is_empty(), list)
}

/// Extracts the app id from a Steam launch command line (NUL-separated).
pub fn app_id_from_cmdline(cmdline: &[u8]) -> Option<u32> {
    let mut args = cmdline.split(|b| *b == 0).map(|a| std::str::from_utf8(a).unwrap_or(""));
    if !args.clone().any(|a| a == "SteamLaunch") {
        return None;
    }
    args.find_map(|a| a.strip_prefix("AppId=")).and_then(|id| id.parse().ok()).filter(|id| *id != 0)
}

/// App ids of games running right now.
pub fn running_app_ids() -> Vec<u32> {
    let mut ids = Vec::new();
    let Ok(procs) = std::fs::read_dir("/proc") else { return ids };
    for p in procs.flatten() {
        let fname = p.file_name();
        if !fname.to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if let Ok(cmd) = std::fs::read(p.path().join("cmdline"))
            && let Some(id) = app_id_from_cmdline(&cmd)
            && !ids.contains(&id)
        {
            ids.push(id);
        }
    }
    ids
}

pub fn gamemode_clients(session: &zbus::blocking::Connection) -> Option<i32> {
    crate::dbus::prop(
        session,
        "com.feralinteractive.GameMode",
        "/com/feralinteractive/GameMode",
        "com.feralinteractive.GameMode",
        "ClientCount",
    )
    .ok()
}

pub fn launch(app_id: u32) -> Result<()> {
    std::process::Command::new("xdg-open")
        .arg(format!("steam://rungameid/{app_id}"))
        .spawn()
        .context("xdg-open not found")?;
    Ok(())
}

/// Rescans the (slow-changing) library at most once a minute.
pub struct GameWatcher {
    home: Option<PathBuf>,
    last_scan: Option<Instant>,
    state: GamingState,
}

impl Default for GameWatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl GameWatcher {
    pub fn new() -> Self {
        Self { home: dirs::home_dir(), last_scan: None, state: GamingState::default() }
    }

    pub fn poll(&mut self, session: Option<&zbus::blocking::Connection>) -> GamingState {
        if self.last_scan.is_none_or(|t| t.elapsed() > Duration::from_secs(60))
            && let Some(home) = &self.home
        {
            let (found, library) = scan_library(home);
            self.state.steam_found = found;
            self.state.library = library;
            self.last_scan = Some(Instant::now());
        }
        let running = running_app_ids();
        // A newly started game updates LastPlayed: rescan soon after.
        if running.iter().any(|id| !self.state.running.contains(id)) {
            self.last_scan = None;
        }
        self.state.running = running;
        self.state.gamemode_clients = session.and_then(gamemode_clients);
        self.state.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIBRARY: &str = r#"
"libraryfolders"
{
	"0"
	{
		"path"		"/home/eric/.local/share/Steam"
		"label"		""
		"apps"
		{
			"228980"		"2015488523"
			"1245620"		"64923549212"
		}
	}
	"1"
	{
		"path"		"/run/media/eric/Games/SteamLibrary"
	}
}"#;

    const MANIFEST: &str = r#"
"AppState"
{
	"appid"		"1245620"
	"universe"		"1"
	"name"		"ELDEN RING"
	"StateFlags"		"4"
	"LastPlayed"		"1733350000"
	"SizeOnDisk"		"64923549212"
	"UserConfig" { "language" "english" }
}"#;

    #[test]
    fn vdf_library() {
        let v = parse_vdf(LIBRARY);
        let lf = v.get("libraryfolders").unwrap();
        assert_eq!(lf.children().len(), 2);
        assert_eq!(lf.get("1").unwrap().str("path"), Some("/run/media/eric/Games/SteamLibrary"));
        assert_eq!(lf.get("0").unwrap().get("apps").unwrap().str("228980"), Some("2015488523"));
    }

    #[test]
    fn vdf_escapes_and_comments() {
        let v = parse_vdf("// comment\n\"a\" \"x\\\"y\" \"b\" { \"c\" \"d\" }");
        assert_eq!(v.str("a"), Some("x\"y"));
        assert_eq!(v.get("b").unwrap().str("c"), Some("d"));
    }

    #[test]
    fn manifest() {
        let g = parse_manifest(MANIFEST).unwrap();
        assert_eq!(g.app_id, 1245620);
        assert_eq!(g.name, "ELDEN RING");
        assert_eq!(g.last_played, 1733350000);
        let proton = MANIFEST.replace("ELDEN RING", "Proton 9.0");
        assert!(parse_manifest(&proton).is_none(), "Proton is a tool, not a game");
    }

    #[test]
    fn cmdline_app_id() {
        let cmd = b"/home/e/.local/share/Steam/ubuntu12_32/reaper\0SteamLaunch\0AppId=1245620\0--\0/path/game.exe\0";
        assert_eq!(app_id_from_cmdline(cmd), Some(1245620));
        assert_eq!(app_id_from_cmdline(b"/usr/bin/foo\0AppId=5\0"), None);
        assert_eq!(app_id_from_cmdline(b"reaper\0SteamLaunch\0AppId=0\0"), None);
    }

    #[test]
    fn library_scan_dedupes_and_sorts() {
        let home = std::env::temp_dir().join(format!("vantage-steam-{}", std::process::id()));
        let apps = home.join(".local/share/Steam/steamapps");
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::write(apps.join("appmanifest_1245620.acf"), MANIFEST).unwrap();
        let older =
            MANIFEST.replace("1245620", "570").replace("ELDEN RING", "Dota 2").replace("1733350000", "100");
        std::fs::write(apps.join("appmanifest_570.acf"), older).unwrap();
        // ~/.steam/steam → same dir must not double-count.
        std::fs::create_dir_all(home.join(".steam")).unwrap();
        std::os::unix::fs::symlink(home.join(".local/share/Steam"), home.join(".steam/steam")).unwrap();
        let (found, games) = scan_library(&home);
        std::fs::remove_dir_all(&home).unwrap();
        assert!(found);
        assert_eq!(games.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["ELDEN RING", "Dota 2"]);
    }
}
