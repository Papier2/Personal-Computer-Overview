//! The player's GPUI state: library, playlists and engine status, plus the
//! bridges to the shared bus (`NowPlaying`, album accent, `PlayerCommand`s)
//! and to `[modules.player]` settings.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use gpui::{App, AppContext as _, AsyncApp, Context, Entity, Global, WeakEntity};
use notify::{RecursiveMode, Watcher as _};
use vantage_core::bus::{PlayerCommand, RepeatMode};
use vantage_ui::Settings;
use vantage_ui::bus::Bus;

use crate::engine::{self, EngineConfig, EngineMsg, EngineStatus, Session};
use crate::library::{self, Library};
use crate::playlists::{self, Playlist};
use crate::settings::{self, PlayerSettings};

/// Quiet period after the last file-system event before re-scanning.
const WATCH_DEBOUNCE: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, PartialEq)]
pub enum ScanState {
    /// Loaded from cache, scan not finished yet.
    Starting,
    Scanning {
        done: usize,
        total: usize,
    },
    Idle,
}

enum ScanEvent {
    Progress(usize, usize),
    Done(Library),
}

pub struct PlayerStore {
    pub library: Arc<Library>,
    /// Bumped whenever `library` changes (views cache filtered lists by it).
    pub generation: u64,
    pub scan: ScanState,
    pub dirs: Vec<PathBuf>,
    shared_dirs: Arc<RwLock<Vec<PathBuf>>>,
    watch_enabled: bool,
    pub playlists: Vec<Playlist>,
    /// Live playback status; a separate entity so 4 Hz position updates
    /// don't re-render the library.
    pub status: Entity<EngineStatus>,
    engine: flume::Sender<EngineMsg>,
    shared_library: Arc<RwLock<Arc<Library>>>,
    rescan_tx: flume::Sender<()>,
    _watcher: Option<notify::RecommendedWatcher>,
    last_art: Option<Option<PathBuf>>,
}

#[derive(Clone)]
pub struct PlayerHandle(pub Entity<PlayerStore>);
impl Global for PlayerHandle {}

impl PlayerStore {
    pub fn start(cx: &mut App) -> Entity<Self> {
        let cfg: PlayerSettings =
            cx.try_global::<Settings>().map(|_| Settings::get(cx).module("player")).unwrap_or_default();
        let dirs = cfg.library_dirs();
        let cache_path = settings::cache_dir().join("library.json");
        let session_path = settings::state_dir().join("player-session.json");
        let art_dir = settings::art_dir();

        // Show the cached library instantly; the scan refreshes it.
        let cached = library::load_cache(&cache_path);
        let initial = Arc::new(Library::new(cached.clone()));
        let shared_library = Arc::new(RwLock::new(initial.clone()));

        let (engine_tx, status_rx) = engine::spawn(EngineConfig {
            volume: cfg.volume,
            shuffle: cfg.shuffle,
            repeat: cfg.repeat.into(),
            resume: if cfg.resume { Session::load(&session_path) } else { None },
            session_path,
            art_dir: art_dir.clone(),
            library: shared_library.clone(),
        });

        // Bus commands → engine.
        if let Some(rx) = Bus::take_player_commands(cx) {
            let tx = engine_tx.clone();
            cx.background_executor()
                .spawn(async move {
                    while let Ok(cmd) = rx.recv_async().await {
                        if tx.send(EngineMsg::Cmd(cmd)).is_err() {
                            break;
                        }
                    }
                })
                .detach();
        }

        let (rescan_tx, rescan_rx) = flume::unbounded::<()>();
        let shared_dirs = Arc::new(RwLock::new(dirs.clone()));
        let scan_rx = spawn_scanner(shared_dirs.clone(), cached, cache_path, art_dir, rescan_rx);
        let watcher = if cfg.watch { watch(&dirs, rescan_tx.clone()) } else { None };
        let _ = rescan_tx.send(());

        let status = cx.new(|_| EngineStatus::default());
        let store = cx.new(|cx: &mut Context<Self>| {
            cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                while let Ok(ev) = scan_rx.recv_async().await {
                    if this.update(cx, |s, cx| s.apply_scan(ev, cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
            cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                while let Ok(st) = status_rx.recv_async().await {
                    if this.update(cx, |s, cx| s.apply_status(st, cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
            Self {
                library: initial,
                generation: 1,
                scan: ScanState::Starting,
                dirs,
                shared_dirs,
                watch_enabled: cfg.watch,
                playlists: playlists::load_all(&settings::playlist_dir()),
                status,
                engine: engine_tx,
                shared_library,
                rescan_tx,
                _watcher: watcher,
                last_art: None,
            }
        });
        cx.set_global(PlayerHandle(store.clone()));
        store
    }

    fn apply_scan(&mut self, ev: ScanEvent, cx: &mut Context<Self>) {
        match ev {
            ScanEvent::Progress(done, total) => self.scan = ScanState::Scanning { done, total },
            ScanEvent::Done(lib) => {
                let lib = Arc::new(lib);
                if let Ok(mut s) = self.shared_library.write() {
                    *s = lib.clone();
                }
                self.library = lib;
                self.generation += 1;
                self.scan = ScanState::Idle;
            }
        }
        cx.notify();
    }

    fn apply_status(&mut self, st: EngineStatus, cx: &mut Context<Self>) {
        let now = st.now.clone();
        // Bus: NowPlaying for the mini-player, MPRIS bridge, etc.
        Bus::now_playing(cx).update(cx, |n, cx| {
            if *n != now {
                *n = now.clone();
                cx.notify();
            }
        });
        // Album-art accent, computed off the UI thread when art changes.
        let art = now.as_ref().and_then(|n| n.art_path.clone());
        if self.last_art.as_ref() != Some(&art) {
            self.last_art = Some(art.clone());
            match art {
                Some(path) => {
                    let task =
                        cx.background_executor().spawn(async move { crate::art::accent_from_file(&path) });
                    cx.spawn(async move |_, cx: &mut AsyncApp| {
                        let color = task.await;
                        cx.update(|cx| Bus::set_album_accent(cx, color)).ok();
                    })
                    .detach();
                }
                None => Bus::set_album_accent(cx, None),
            }
        }
        // Persist volume/shuffle/repeat when the user changes them.
        if let Some(n) = &now
            && cx.try_global::<Settings>().is_some()
        {
            let cfg: PlayerSettings = Settings::get(cx).module("player");
            let repeat: settings::RepeatSetting = n.repeat.into();
            if (cfg.volume - n.volume).abs() > 0.001 || cfg.shuffle != n.shuffle || cfg.repeat != repeat {
                let new = PlayerSettings { volume: n.volume, shuffle: n.shuffle, repeat, ..cfg };
                Settings::update_unsaved(cx, |c| {
                    let _ = c.set_module("player", &new);
                });
                Settings::save(cx);
            }
        }
        self.status.update(cx, |s, cx| {
            *s = st;
            cx.notify();
        });
    }

    // ---- actions used by the panels ----

    pub fn send(&self, msg: EngineMsg) {
        let _ = self.engine.send(msg);
    }

    pub fn command(&self, cmd: PlayerCommand) {
        self.send(EngineMsg::Cmd(cmd));
    }

    /// Replaces the queue with `tracks` (library indices) starting at `start`.
    pub fn play_tracks(&self, tracks: &[usize], start: usize) {
        self.command(PlayerCommand::PlayFiles { files: self.library.paths(tracks), start });
    }

    pub fn play_paths(&self, files: Vec<PathBuf>, start: usize) {
        self.command(PlayerCommand::PlayFiles { files, start });
    }

    /// Plays `tracks` shuffled (turns shuffle on).
    pub fn shuffle_tracks(&self, tracks: &[usize], status: &EngineStatus) {
        if !status.queue.shuffle {
            self.command(PlayerCommand::ToggleShuffle);
        }
        let start = if tracks.is_empty() {
            0
        } else {
            (std::process::id() as usize ^ (tracks.len() * 7919)) % tracks.len()
        };
        self.play_tracks(tracks, start);
    }

    pub fn enqueue(&self, files: Vec<PathBuf>) {
        self.command(PlayerCommand::Enqueue(files));
    }

    pub fn play_next(&self, files: Vec<PathBuf>) {
        self.send(EngineMsg::PlayNext(files));
    }

    pub fn rescan(&mut self, cx: &mut Context<Self>) {
        let _ = self.rescan_tx.send(());
        self.scan = ScanState::Scanning { done: 0, total: 0 };
        cx.notify();
    }

    /// Adds library folders (persisted in settings) and rescans.
    pub fn add_music_dirs(&mut self, new: Vec<PathBuf>, cx: &mut Context<Self>) {
        let mut cfg: PlayerSettings =
            cx.try_global::<Settings>().map(|_| Settings::get(cx).module("player")).unwrap_or_default();
        for d in new {
            if !cfg.music_dirs.contains(&d) {
                cfg.music_dirs.push(d);
            }
        }
        self.apply_dirs(cfg, cx);
    }

    /// Removes a library folder (the default ~/Music is switched off instead).
    pub fn remove_music_dir(&mut self, dir: &std::path::Path, cx: &mut Context<Self>) {
        let mut cfg: PlayerSettings =
            cx.try_global::<Settings>().map(|_| Settings::get(cx).module("player")).unwrap_or_default();
        let before = cfg.music_dirs.len();
        cfg.music_dirs.retain(|d| d.canonicalize().unwrap_or(d.clone()) != dir);
        if cfg.music_dirs.len() == before {
            cfg.include_music_dir = false;
        }
        self.apply_dirs(cfg, cx);
    }

    fn apply_dirs(&mut self, cfg: PlayerSettings, cx: &mut Context<Self>) {
        if cx.try_global::<Settings>().is_some() {
            Settings::update(cx, |c| {
                let _ = c.set_module("player", &cfg);
            });
        }
        self.dirs = cfg.library_dirs();
        if let Ok(mut d) = self.shared_dirs.write() {
            *d = self.dirs.clone();
        }
        self._watcher = if self.watch_enabled { watch(&self.dirs, self.rescan_tx.clone()) } else { None };
        self.rescan(cx);
    }

    pub fn create_playlist(
        &mut self,
        name: &str,
        tracks: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let mut p = playlists::new_playlist(&settings::playlist_dir(), name, &self.playlists);
        p.tracks = tracks;
        self.save_playlist(p, cx)
    }

    pub fn add_to_playlist(&mut self, idx: usize, tracks: Vec<PathBuf>, cx: &mut Context<Self>) {
        if let Some(mut p) = self.playlists.get(idx).cloned() {
            p.tracks.extend(tracks);
            self.save_playlist(p, cx);
        }
    }

    pub fn remove_from_playlist(&mut self, idx: usize, track: usize, cx: &mut Context<Self>) {
        if let Some(mut p) = self.playlists.get(idx).cloned()
            && track < p.tracks.len()
        {
            p.tracks.remove(track);
            self.save_playlist(p, cx);
        }
    }

    pub fn rename_playlist(&mut self, idx: usize, name: &str, cx: &mut Context<Self>) -> Option<usize> {
        let p = self.playlists.get(idx)?.clone();
        match playlists::rename(&p, name, &self.playlists) {
            Ok(renamed) => {
                self.playlists.remove(idx);
                self.save_playlist(renamed, cx)
            }
            Err(e) => {
                log::warn!("renaming playlist failed: {e}");
                Some(idx)
            }
        }
    }

    pub fn delete_playlist(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx < self.playlists.len() {
            let p = self.playlists.remove(idx);
            if let Err(e) = std::fs::remove_file(&p.file) {
                log::warn!("deleting {}: {e}", p.file.display());
            }
            cx.notify();
        }
    }

    /// Saves and inserts/replaces by file; returns its new index.
    fn save_playlist(&mut self, p: Playlist, cx: &mut Context<Self>) -> Option<usize> {
        if let Err(e) = playlists::save(&p, Some(&self.library)) {
            log::warn!("saving playlist {}: {e}", p.name);
            return None;
        }
        let file = p.file.clone();
        self.playlists.retain(|x| x.file != p.file);
        self.playlists.push(p);
        self.playlists.sort_by_key(|p| p.name.to_lowercase());
        cx.notify();
        self.playlists.iter().position(|p| p.file == file)
    }
}

/// Scanner thread: on each request (debounced), scans and reports.
fn spawn_scanner(
    dirs: Arc<RwLock<Vec<PathBuf>>>,
    cached: Vec<library::Track>,
    cache_path: PathBuf,
    art_dir: PathBuf,
    requests: flume::Receiver<()>,
) -> flume::Receiver<ScanEvent> {
    let (tx, rx) = flume::unbounded();
    std::thread::Builder::new()
        .name("vantage-library".into())
        .spawn(move || {
            let mut cache: HashMap<PathBuf, library::Track> =
                cached.into_iter().map(|t| (t.path.clone(), t)).collect();
            while requests.recv().is_ok() {
                // Coalesce bursts (file copies fire many events).
                while requests.recv_timeout(WATCH_DEBOUNCE).is_ok() {}
                let started = std::time::Instant::now();
                let dirs = dirs.read().map(|d| d.clone()).unwrap_or_default();
                let lib = library::scan(&dirs, &cache, &art_dir, |done, total| {
                    let _ = tx.send(ScanEvent::Progress(done, total));
                });
                log::info!(
                    "library: {} tracks in {} dirs scanned in {:?}",
                    lib.tracks.len(),
                    dirs.len(),
                    started.elapsed()
                );
                if let Err(e) = library::save_cache(&cache_path, &lib.tracks) {
                    log::warn!("saving library cache: {e}");
                }
                cache = lib.tracks.iter().map(|t| (t.path.clone(), t.clone())).collect();
                if tx.send(ScanEvent::Done(lib)).is_err() {
                    break;
                }
            }
        })
        .expect("spawn library thread");
    rx
}

/// inotify watcher on every library dir; relevant events request a rescan.
fn watch(dirs: &[PathBuf], rescan: flume::Sender<()>) -> Option<notify::RecommendedWatcher> {
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(ev) = res else { return };
        if ev.kind.is_access() {
            return;
        }
        let relevant = ev.paths.iter().any(|p| {
            library::is_audio(p)
                || p.extension().is_none()
                || matches!(p.extension().and_then(|e| e.to_str()), Some("jpg" | "jpeg" | "png" | "webp"))
        });
        if relevant {
            let _ = rescan.send(());
        }
    })
    .map_err(|e| log::warn!("library watching unavailable: {e}"))
    .ok()?;
    for d in dirs {
        if let Err(e) = watcher.watch(d, RecursiveMode::Recursive) {
            log::warn!("can't watch {}: {e}", d.display());
        }
    }
    Some(watcher)
}

/// Repeat mode label for tooltips/status.
pub fn repeat_label(r: RepeatMode) -> &'static str {
    match r {
        RepeatMode::Off => "Repeat off",
        RepeatMode::All => "Repeat all",
        RepeatMode::One => "Repeat one",
    }
}
