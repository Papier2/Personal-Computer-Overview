//! Playback engine: one OS thread that owns the audio output (rodio over
//! cpal/ALSA, which PipeWire serves on Nobara), the [`Queue`] and the current
//! track. Driven by [`EngineMsg`]s; reports [`EngineStatus`] ~4×/s while
//! playing and after every change otherwise.
//!
//! The output device is opened on first play and released after a minute
//! paused/stopped, so an idle player holds no audio stream.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use rodio::{Decoder, OutputStream, OutputStreamBuilder, Sink, Source as _};
use serde::{Deserialize, Serialize};
use vantage_core::bus::{NowPlaying, PlaybackState, PlayerCommand, RepeatMode};

use crate::library::{self, Library, Track};
use crate::queue::Queue;

const TICK: Duration = Duration::from_millis(250);
const RELEASE_DEVICE_AFTER: Duration = Duration::from_secs(60);
const SAVE_SESSION_EVERY: Duration = Duration::from_secs(15);
/// "Previous" restarts the track instead when past this point.
const RESTART_THRESHOLD: Duration = Duration::from_secs(3);

/// Everything the engine accepts: bus commands plus queue editing that only
/// the player's own panels use.
#[derive(Debug, Clone)]
pub enum EngineMsg {
    Cmd(PlayerCommand),
    PlayNext(Vec<PathBuf>),
    Jump(usize),
    Remove(usize),
    Move { from: usize, to: usize },
    ClearQueue,
}

/// The queue as the UI needs it. Shared via `Arc` so per-tick status
/// updates don't copy it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct QueueSnapshot {
    pub items: Vec<PathBuf>,
    /// Item indices in play order, starting with the current track.
    pub play_order: Vec<usize>,
    pub current: Option<usize>,
    pub shuffle: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EngineStatus {
    pub now: Option<NowPlaying>,
    pub current_path: Option<PathBuf>,
    pub queue: Arc<QueueSnapshot>,
    /// Last playback problem (unplayable file, no audio device), for the UI.
    pub error: Option<String>,
}

/// Persisted queue/position so the player resumes where it left off.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Session {
    pub items: Vec<PathBuf>,
    pub current: Option<usize>,
    pub position_ms: u64,
}

impl Session {
    pub fn load(path: &Path) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(path).ok()?).ok()
    }

    fn save(&self, path: &Path) {
        let write = || -> anyhow::Result<()> {
            if let Some(d) = path.parent() {
                std::fs::create_dir_all(d)?;
            }
            let tmp = path.with_extension("tmp");
            std::fs::write(&tmp, serde_json::to_vec(self)?)?;
            std::fs::rename(tmp, path)?;
            Ok(())
        };
        if let Err(e) = write() {
            log::warn!("saving player session: {e}");
        }
    }
}

pub struct EngineConfig {
    pub volume: f32,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub resume: Option<Session>,
    pub session_path: PathBuf,
    pub art_dir: PathBuf,
    /// The current library, for metadata lookups (falls back to reading tags).
    pub library: Arc<RwLock<Arc<Library>>>,
}

pub fn spawn(cfg: EngineConfig) -> (flume::Sender<EngineMsg>, flume::Receiver<EngineStatus>) {
    let (tx, rx) = flume::unbounded();
    let (status_tx, status_rx) = flume::unbounded();
    std::thread::Builder::new()
        .name("vantage-player".into())
        .spawn(move || Engine::new(cfg, status_tx).run(rx))
        .expect("spawn player thread");
    (tx, status_rx)
}

/// Perceived loudness is roughly logarithmic; squaring gives a slider that
/// feels even across its range.
fn amplitude(volume: f32) -> f32 {
    let v = volume.clamp(0.0, 1.0);
    v * v
}

struct Engine {
    queue: Queue,
    stream: Option<OutputStream>,
    sink: Option<Sink>,
    state: PlaybackState,
    volume: f32,
    track: Option<Track>,
    /// Position to start from when the current track isn't loaded in a sink
    /// (restored session, device released, seek while unloaded).
    pending_pos: Duration,
    idle_since: Option<Instant>,
    error: Option<String>,
    status_tx: flume::Sender<EngineStatus>,
    queue_snapshot: Arc<QueueSnapshot>,
    last_status: Option<EngineStatus>,
    last_save: Instant,
    session_path: PathBuf,
    art_dir: PathBuf,
    library: Arc<RwLock<Arc<Library>>>,
}

impl Engine {
    fn new(cfg: EngineConfig, status_tx: flume::Sender<EngineStatus>) -> Self {
        let mut queue = Queue::default();
        queue.repeat = cfg.repeat;
        let mut pending_pos = Duration::ZERO;
        if let Some(s) = cfg.resume.filter(|s| !s.items.is_empty()) {
            let items: Vec<PathBuf> = s.items;
            let start = s.current.unwrap_or(0).min(items.len() - 1);
            queue.replace(items, start);
            if s.current.is_some() {
                pending_pos = Duration::from_millis(s.position_ms);
            }
        }
        queue.set_shuffle(cfg.shuffle);
        let mut e = Self {
            queue,
            stream: None,
            sink: None,
            state: PlaybackState::Stopped,
            volume: cfg.volume.clamp(0.0, 1.0),
            track: None,
            pending_pos,
            idle_since: None,
            error: None,
            status_tx,
            queue_snapshot: Arc::default(),
            last_status: None,
            last_save: Instant::now(),
            session_path: cfg.session_path,
            art_dir: cfg.art_dir,
            library: cfg.library,
        };
        if e.queue.current().is_some() {
            // Show the restored track, paused, without opening the device.
            e.track = e.queue.current().cloned().map(|p| e.lookup(&p));
            e.state = PlaybackState::Paused;
        }
        e
    }

    fn run(mut self, rx: flume::Receiver<EngineMsg>) {
        self.publish(true);
        loop {
            match rx.recv_timeout(TICK) {
                Ok(msg) => {
                    self.handle(msg);
                    // Apply bursts (e.g. volume drags) before publishing.
                    while let Ok(msg) = rx.try_recv() {
                        self.handle(msg);
                    }
                    self.publish(true);
                }
                Err(flume::RecvTimeoutError::Timeout) => {
                    self.tick();
                    self.publish(false);
                }
                Err(flume::RecvTimeoutError::Disconnected) => break,
            }
        }
        self.save_session();
    }

    fn lookup(&self, path: &Path) -> Track {
        if let Some(t) = self.library.read().ok().and_then(|l| l.get(path).cloned()) {
            return t;
        }
        library::read_track(path, &self.art_dir)
    }

    fn position(&self) -> Duration {
        match &self.sink {
            Some(s) => s.get_pos(),
            None => self.pending_pos,
        }
    }

    fn ensure_stream(&mut self) -> Result<(), String> {
        if self.stream.is_none() {
            let mut stream = OutputStreamBuilder::open_default_stream()
                .map_err(|e| format!("No audio output device: {e}"))?;
            stream.log_on_drop(false);
            self.stream = Some(stream);
        }
        Ok(())
    }

    /// Loads the queue's current track into a fresh sink at `at`.
    /// Returns false if it couldn't be played.
    fn load_current(&mut self, play: bool, at: Duration) -> bool {
        self.sink = None; // dropping a Sink stops it
        let Some(path) = self.queue.current().cloned() else {
            self.track = None;
            self.state = PlaybackState::Stopped;
            return false;
        };
        self.track = Some(self.lookup(&path));
        self.pending_pos = at;
        if !play {
            self.state = PlaybackState::Paused;
            return true;
        }
        if let Err(e) = self.ensure_stream() {
            log::warn!("{e}");
            self.error = Some(e);
            self.state = PlaybackState::Paused;
            return false;
        }
        let decoder = File::open(&path)
            .map_err(|e| e.to_string())
            .and_then(|f| Decoder::try_from(f).map_err(|e| e.to_string()));
        let decoder = match decoder {
            Ok(d) => d,
            Err(e) => {
                log::warn!("can't play {}: {e}", path.display());
                self.error = Some(format!(
                    "Can't play {}: {e}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                ));
                return false;
            }
        };
        if let Some(t) = &mut self.track
            && t.duration_ms == 0
        {
            t.duration_ms = decoder.total_duration().map_or(0, |d| d.as_millis() as u64);
        }
        let sink = Sink::connect_new(self.stream.as_ref().unwrap().mixer());
        sink.set_volume(amplitude(self.volume));
        sink.append(decoder);
        if !at.is_zero()
            && let Err(e) = sink.try_seek(at)
        {
            log::debug!("seek on load failed: {e}");
        }
        sink.play();
        self.sink = Some(sink);
        self.pending_pos = Duration::ZERO;
        self.state = PlaybackState::Playing;
        self.idle_since = None;
        self.error = None;
        true
    }

    /// Loads and plays the current track, skipping unplayable files.
    fn play_current_or_skip(&mut self, at: Duration) {
        let mut tries = self.queue.len();
        while !self.load_current(true, at) {
            // Device errors won't be fixed by skipping.
            if self.stream.is_none() || tries == 0 || self.queue.next(false).is_none() {
                self.sink = None;
                if self.queue.current().is_none() {
                    self.state = PlaybackState::Stopped;
                    self.track = None;
                }
                return;
            }
            tries -= 1;
        }
    }

    fn play(&mut self) {
        if self.queue.current().is_none() && self.queue.restart().is_none() {
            return;
        }
        match &self.sink {
            Some(s) => {
                s.play();
                self.state = PlaybackState::Playing;
                self.idle_since = None;
            }
            None => self.play_current_or_skip(self.pending_pos),
        }
    }

    fn pause(&mut self) {
        if let Some(s) = &self.sink {
            s.pause();
        }
        if self.state == PlaybackState::Playing {
            self.state = PlaybackState::Paused;
            self.idle_since = Some(Instant::now());
        }
        self.save_session();
    }

    fn handle(&mut self, msg: EngineMsg) {
        log::debug!("player: {msg:?}");
        match msg {
            EngineMsg::Cmd(cmd) => return self.command(cmd),
            EngineMsg::PlayNext(items) => {
                let was_empty = self.queue.current().is_none();
                self.queue.play_next(items);
                if was_empty {
                    self.queue.restart();
                    self.play_current_or_skip(Duration::ZERO);
                }
            }
            EngineMsg::Jump(i) => {
                if self.queue.jump(i).is_some() {
                    self.play_current_or_skip(Duration::ZERO);
                }
            }
            EngineMsg::Remove(i) => {
                if self.queue.remove(i) {
                    if self.state == PlaybackState::Playing {
                        self.play_current_or_skip(Duration::ZERO);
                    } else {
                        self.load_current(false, Duration::ZERO);
                    }
                }
            }
            EngineMsg::Move { from, to } => self.queue.move_item(from, to),
            EngineMsg::ClearQueue => {
                self.queue.clear();
                self.stop();
            }
        }
        self.save_session();
    }

    fn stop(&mut self) {
        self.sink = None;
        self.pending_pos = Duration::ZERO;
        if self.queue.current().is_none() {
            self.track = None;
        }
        self.state = PlaybackState::Stopped;
        self.idle_since = Some(Instant::now());
    }

    fn command(&mut self, cmd: PlayerCommand) {
        match cmd {
            PlayerCommand::PlayPause => {
                if self.state == PlaybackState::Playing {
                    self.pause()
                } else {
                    self.play()
                }
            }
            PlayerCommand::Play => self.play(),
            PlayerCommand::Pause => self.pause(),
            PlayerCommand::Stop => self.stop(),
            PlayerCommand::Next => {
                let playing = self.state == PlaybackState::Playing;
                if self.queue.next(false).is_some() {
                    if playing {
                        self.play_current_or_skip(Duration::ZERO);
                    } else {
                        self.load_current(false, Duration::ZERO);
                    }
                } else {
                    self.stop();
                }
            }
            PlayerCommand::Previous => {
                let playing = self.state == PlaybackState::Playing;
                if self.position() > RESTART_THRESHOLD || self.queue.current().is_none() {
                    self.seek(Duration::ZERO);
                    if self.queue.current().is_none() {
                        self.queue.restart();
                        self.load_current(playing, Duration::ZERO);
                    }
                } else if self.queue.previous().is_some() {
                    if playing {
                        self.play_current_or_skip(Duration::ZERO);
                    } else {
                        self.load_current(false, Duration::ZERO);
                    }
                }
            }
            PlayerCommand::Seek(pos) => self.seek(pos),
            PlayerCommand::SetVolume(v) => {
                self.volume = v.clamp(0.0, 1.0);
                if let Some(s) = &self.sink {
                    s.set_volume(amplitude(self.volume));
                }
            }
            PlayerCommand::ToggleShuffle => self.queue.set_shuffle(!self.queue.shuffle()),
            PlayerCommand::CycleRepeat => {
                self.queue.repeat = match self.queue.repeat {
                    RepeatMode::Off => RepeatMode::All,
                    RepeatMode::All => RepeatMode::One,
                    RepeatMode::One => RepeatMode::Off,
                }
            }
            PlayerCommand::PlayFiles { files, start } => {
                self.queue.replace(files, start);
                self.play_current_or_skip(Duration::ZERO);
            }
            PlayerCommand::Enqueue(files) => {
                let was_empty = self.queue.is_empty();
                self.queue.enqueue(files);
                if was_empty {
                    self.queue.restart();
                    self.play_current_or_skip(Duration::ZERO);
                }
            }
        }
        self.save_session_if_due(true);
    }

    fn seek(&mut self, pos: Duration) {
        let dur = self.track.as_ref().map(Track::duration).filter(|d| !d.is_zero());
        let pos = dur.map_or(pos, |d| pos.min(d.saturating_sub(Duration::from_millis(250))));
        match &self.sink {
            Some(s) => {
                if let Err(e) = s.try_seek(pos) {
                    log::warn!("seek failed: {e}");
                }
            }
            None => self.pending_pos = pos,
        }
    }

    fn tick(&mut self) {
        if self.state == PlaybackState::Playing && self.sink.as_ref().is_some_and(Sink::empty) {
            // Track finished on its own.
            if self.queue.next(true).is_some() {
                self.play_current_or_skip(Duration::ZERO);
            } else {
                self.sink = None;
                self.state = PlaybackState::Stopped;
                self.track = None;
                self.idle_since = Some(Instant::now());
            }
            self.save_session();
        }
        if let Some(since) = self.idle_since
            && since.elapsed() > RELEASE_DEVICE_AFTER
            && (self.sink.is_some() || self.stream.is_some())
        {
            log::debug!("player idle, releasing audio device");
            self.pending_pos = self.position();
            self.sink = None;
            self.stream = None;
            self.idle_since = None;
        }
        self.save_session_if_due(false);
    }

    fn save_session_if_due(&mut self, queue_changed: bool) {
        if queue_changed || self.last_save.elapsed() > SAVE_SESSION_EVERY {
            self.save_session();
        }
    }

    fn save_session(&mut self) {
        self.last_save = Instant::now();
        Session {
            items: self.queue.items().to_vec(),
            current: self.queue.current_index(),
            position_ms: self.position().as_millis() as u64,
        }
        .save(&self.session_path);
    }

    fn snapshot(&mut self) -> EngineStatus {
        let q = QueueSnapshot {
            items: self.queue.items().to_vec(),
            play_order: self.queue.play_order(),
            current: self.queue.current_index(),
            shuffle: self.queue.shuffle(),
        };
        if *self.queue_snapshot != q {
            self.queue_snapshot = Arc::new(q);
        }
        let now = self.track.as_ref().map(|t| NowPlaying {
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: t.album.clone(),
            art_path: t.art.clone(),
            position: self.position(),
            duration: (t.duration_ms > 0).then(|| t.duration()),
            state: self.state,
            volume: self.volume,
            shuffle: self.queue.shuffle(),
            repeat: self.queue.repeat,
        });
        EngineStatus {
            now,
            current_path: self.queue.current().cloned(),
            queue: self.queue_snapshot.clone(),
            error: self.error.clone(),
        }
    }

    fn publish(&mut self, changed: bool) {
        // Periodic updates only matter while the position moves.
        if !changed && self.state != PlaybackState::Playing {
            return;
        }
        let status = self.snapshot();
        if self.last_status.as_ref() != Some(&status) {
            self.last_status = Some(status.clone());
            let _ = self.status_tx.send(status);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_curve() {
        assert_eq!(amplitude(0.0), 0.0);
        assert_eq!(amplitude(1.0), 1.0);
        assert_eq!(amplitude(2.0), 1.0);
        assert!((amplitude(0.5) - 0.25).abs() < 1e-6);
    }

    /// Queue/state logic without an audio device: restoring a session shows
    /// the track paused, commands that don't need output work.
    #[test]
    fn restored_session_is_paused_and_editable() {
        let dir = std::env::temp_dir().join(format!("vantage-engine-{}", std::process::id()));
        let (tx, _rx) = flume::unbounded();
        let mut e = Engine::new(
            EngineConfig {
                volume: 0.5,
                shuffle: false,
                repeat: RepeatMode::Off,
                resume: Some(Session {
                    items: vec!["/a.mp3".into(), "/b.mp3".into()],
                    current: Some(1),
                    position_ms: 5000,
                }),
                session_path: dir.join("session.json"),
                art_dir: dir.join("art"),
                library: Arc::default(),
            },
            tx,
        );
        let s = e.snapshot();
        let now = s.now.unwrap();
        assert_eq!(now.title, "b");
        assert_eq!(now.state, PlaybackState::Paused);
        assert_eq!(now.position, Duration::from_secs(5));
        e.command(PlayerCommand::Seek(Duration::from_secs(9)));
        assert_eq!(e.position(), Duration::from_secs(9));
        e.command(PlayerCommand::CycleRepeat);
        e.command(PlayerCommand::ToggleShuffle);
        let s = e.snapshot();
        assert_eq!(s.now.as_ref().unwrap().repeat, RepeatMode::All);
        assert!(s.queue.shuffle);
        e.handle(EngineMsg::Remove(0));
        assert_eq!(e.snapshot().queue.items, vec![PathBuf::from("/b.mp3")]);
        e.handle(EngineMsg::ClearQueue);
        assert!(e.snapshot().now.is_none());
        // Session was persisted along the way.
        let saved = Session::load(&dir.join("session.json")).unwrap();
        assert!(saved.items.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// End-to-end playback through a real audio device. Ignored by default (CI
/// has no sound card). Run locally with
/// `cargo test -p vantage-player -- --ignored` on a machine with sound.
#[cfg(test)]
mod device_tests {
    use super::*;

    pub fn write_wav(path: &Path, secs: f32) {
        let rate = 44_100u32;
        let n = (rate as f32 * secs) as u32;
        let mut data = Vec::with_capacity(44 + n as usize * 2);
        data.extend_from_slice(b"RIFF");
        data.extend_from_slice(&(36 + n * 2).to_le_bytes());
        data.extend_from_slice(b"WAVEfmt ");
        data.extend_from_slice(&16u32.to_le_bytes());
        data.extend_from_slice(&1u16.to_le_bytes()); // PCM
        data.extend_from_slice(&1u16.to_le_bytes()); // mono
        data.extend_from_slice(&rate.to_le_bytes());
        data.extend_from_slice(&(rate * 2).to_le_bytes());
        data.extend_from_slice(&2u16.to_le_bytes());
        data.extend_from_slice(&16u16.to_le_bytes());
        data.extend_from_slice(b"data");
        data.extend_from_slice(&(n * 2).to_le_bytes());
        for i in 0..n {
            let s = ((i as f32 / rate as f32 * 440.0 * std::f32::consts::TAU).sin() * 8000.0) as i16;
            data.extend_from_slice(&s.to_le_bytes());
        }
        std::fs::write(path, data).unwrap();
    }

    #[test]
    fn wav_metadata_and_decode() {
        let dir = std::env::temp_dir().join(format!("vantage-wav-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("tone.wav");
        write_wav(&p, 1.5);
        let t = library::read_track(&p, &dir.join("art"));
        assert_eq!(t.title, "tone");
        assert!((1400..=1600).contains(&t.duration_ms), "{}", t.duration_ms);
        let d = Decoder::try_from(File::open(&p).unwrap()).unwrap();
        assert_eq!(d.sample_rate(), 44_100);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    #[ignore]
    fn plays_through_device() {
        let dir = std::env::temp_dir().join(format!("vantage-play-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
        write_wav(&a, 1.0);
        write_wav(&b, 1.0);
        let (tx, rx) = spawn(EngineConfig {
            volume: 0.5,
            shuffle: false,
            repeat: RepeatMode::Off,
            resume: None,
            session_path: dir.join("s.json"),
            art_dir: dir.join("art"),
            library: Arc::default(),
        });
        tx.send(EngineMsg::Cmd(PlayerCommand::PlayFiles { files: vec![a, b.clone()], start: 0 })).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut saw_b_playing = false;
        let mut stopped_after_b = false;
        while Instant::now() < deadline {
            let Ok(s) = rx.recv_timeout(Duration::from_secs(1)) else { continue };
            assert_eq!(s.error, None);
            if s.current_path.as_ref() == Some(&b)
                && s.now.as_ref().is_some_and(|n| n.state == PlaybackState::Playing)
            {
                saw_b_playing = true;
            }
            if saw_b_playing && s.now.is_none() {
                stopped_after_b = true;
                break;
            }
        }
        assert!(saw_b_playing, "advanced to the second track");
        assert!(stopped_after_b, "stopped at the end of the queue");
        std::fs::remove_dir_all(&dir).ok();
    }
}
