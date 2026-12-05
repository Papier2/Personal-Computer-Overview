//! MPRIS server: makes Vantage's player show up in KDE's media controls
//! (the Media Player applet, lock screen, KDE Connect, media keys).
//!
//! Bridges the bus both ways on a dedicated thread with its own blocking zbus
//! connection:
//! * `NowPlaying` updates arrive on a channel → properties + change signals.
//! * MPRIS method calls → [`PlayerCommand`]s on a channel, which `lib.rs`
//!   forwards to `vantage_ui::bus::Bus::send` on the UI thread.
//!
//! The bus name is only claimed once something has played, so KDE doesn't
//! show an empty "Vantage" entry when the player isn't in use.

use std::collections::HashMap;
use std::hash::{Hash as _, Hasher as _};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use vantage_core::bus::{NowPlaying, PlaybackState, PlayerCommand, RepeatMode};
use zbus::blocking::connection;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{fdo, interface};

const PATH: &str = "/org/mpris/MediaPlayer2";
const NO_TRACK: &str = "/org/mpris/MediaPlayer2/TrackList/NoTrack";

/// Starts the MPRIS thread. Send `NowPlaying` snapshots in; receive player
/// commands out. The thread ends when the returned sender is dropped.
pub fn spawn(commands: flume::Sender<PlayerCommand>) -> flume::Sender<Option<NowPlaying>> {
    let (tx, rx) = flume::unbounded::<Option<NowPlaying>>();
    let spawned = std::thread::Builder::new().name("vantage-mpris".into()).spawn(move || {
        if let Err(e) = run(rx, commands) {
            log::warn!("MPRIS server stopped: {e:#}");
        }
    });
    if let Err(e) = spawned {
        log::warn!("couldn't start MPRIS thread: {e}");
    }
    tx
}

fn run(
    rx: flume::Receiver<Option<NowPlaying>>,
    commands: flume::Sender<PlayerCommand>,
) -> anyhow::Result<()> {
    // Wait until something is actually loaded.
    let first = loop {
        match rx.recv()? {
            Some(np) => break np,
            None => continue,
        }
    };
    let player = Player { np: Some(first), at: Instant::now(), tx: commands.clone() };
    let mut builder = connection::Builder::session()?.serve_at(PATH, Root)?.serve_at(PATH, player)?;
    builder = builder.name("org.mpris.MediaPlayer2.vantage")?;
    let conn = match builder.build() {
        Ok(c) => c,
        Err(e) => {
            // Another Vantage instance owns the name: use a per-instance one,
            // as the MPRIS spec suggests.
            log::info!("MPRIS name taken ({e}); using an instance name");
            let player = Player { np: None, at: Instant::now(), tx: commands };
            connection::Builder::session()?
                .serve_at(PATH, Root)?
                .serve_at(PATH, player)?
                .name(format!("org.mpris.MediaPlayer2.vantage.instance{}", std::process::id()))?
                .build()?
        }
    };
    let iface = conn.object_server().interface::<_, Player>(PATH)?;
    log::info!("MPRIS server registered");

    while let Ok(np) = rx.recv() {
        // Coalesce a burst of updates.
        let np = rx.drain().last().unwrap_or(np);
        let (changes, seeked) = {
            let mut p = iface.get_mut();
            let expected = p.position_us();
            let changes = diff(p.np.as_ref(), np.as_ref());
            let new_pos = np.as_ref().map(|n| n.position.as_micros() as i64).unwrap_or(0);
            let seeked = np.is_some() && !changes.track && (new_pos - expected).abs() > 1_500_000;
            p.np = np;
            p.at = Instant::now();
            (changes, seeked.then_some(new_pos))
        };
        let emitter = iface.signal_emitter();
        let p = iface.get();
        let r: zbus::Result<()> = zbus::block_on(async {
            if changes.status {
                p.playback_status_changed(emitter).await?;
                p.can_play_changed(emitter).await?;
                p.can_pause_changed(emitter).await?;
            }
            if changes.track {
                p.metadata_changed(emitter).await?;
                p.can_seek_changed(emitter).await?;
            }
            if changes.volume {
                p.volume_changed(emitter).await?;
            }
            if changes.shuffle {
                p.shuffle_changed(emitter).await?;
            }
            if changes.repeat {
                p.loop_status_changed(emitter).await?;
            }
            if let Some(pos) = seeked {
                Player::seeked(emitter, pos).await?;
            }
            Ok(())
        });
        if let Err(e) = r {
            log::debug!("MPRIS signal failed: {e}");
        }
    }
    Ok(())
}

#[derive(Debug, Default, PartialEq)]
pub struct Changes {
    pub status: bool,
    pub track: bool,
    pub volume: bool,
    pub shuffle: bool,
    pub repeat: bool,
}

/// Which MPRIS properties changed between two snapshots. Position is
/// deliberately excluded: clients extrapolate it, and big jumps are reported
/// with the `Seeked` signal instead.
pub fn diff(old: Option<&NowPlaying>, new: Option<&NowPlaying>) -> Changes {
    match (old, new) {
        (None, None) => Changes::default(),
        (Some(_), None) | (None, Some(_)) => {
            Changes { status: true, track: true, volume: true, shuffle: true, repeat: true }
        }
        (Some(a), Some(b)) => Changes {
            status: a.state != b.state,
            track: a.title != b.title
                || a.artist != b.artist
                || a.album != b.album
                || a.art_path != b.art_path
                || a.duration != b.duration,
            volume: (a.volume - b.volume).abs() > 0.001,
            shuffle: a.shuffle != b.shuffle,
            repeat: a.repeat != b.repeat,
        },
    }
}

pub fn track_id(np: &NowPlaying) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (&np.title, &np.artist, &np.album).hash(&mut h);
    format!("/org/vantage/track/t{:016x}", h.finish())
}

pub fn loop_status(r: RepeatMode) -> &'static str {
    match r {
        RepeatMode::Off => "None",
        RepeatMode::All => "Playlist",
        RepeatMode::One => "Track",
    }
}

/// How many `CycleRepeat` commands get from `from` to `to` (Off→All→One→Off).
pub fn repeat_cycles(from: RepeatMode, to: RepeatMode) -> usize {
    let idx = |r| match r {
        RepeatMode::Off => 0,
        RepeatMode::All => 1,
        RepeatMode::One => 2,
    };
    (idx(to) + 3 - idx(from)) % 3
}

struct Root;

#[interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {}
    fn quit(&self) {}
    #[zbus(property)]
    fn can_quit(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn identity(&self) -> &str {
        "Vantage"
    }
    #[zbus(property)]
    fn desktop_entry(&self) -> &str {
        "vantage"
    }
    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        vec!["file".into()]
    }
    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        ["audio/mpeg", "audio/flac", "audio/ogg", "audio/x-wav", "audio/mp4", "audio/opus"]
            .map(String::from)
            .to_vec()
    }
}

struct Player {
    np: Option<NowPlaying>,
    /// When `np` was received, to extrapolate the position.
    at: Instant,
    tx: flume::Sender<PlayerCommand>,
}

impl Player {
    fn send(&self, c: PlayerCommand) {
        let _ = self.tx.send(c);
    }

    fn position_us(&self) -> i64 {
        let Some(np) = &self.np else { return 0 };
        let mut pos = np.position;
        if np.state == PlaybackState::Playing {
            pos += self.at.elapsed();
        }
        if let Some(d) = np.duration {
            pos = pos.min(d);
        }
        pos.as_micros() as i64
    }

    fn loaded(&self) -> bool {
        self.np.is_some()
    }
}

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn next(&self) {
        self.send(PlayerCommand::Next);
    }
    fn previous(&self) {
        self.send(PlayerCommand::Previous);
    }
    fn pause(&self) {
        self.send(PlayerCommand::Pause);
    }
    fn play_pause(&self) {
        self.send(PlayerCommand::PlayPause);
    }
    fn stop(&self) {
        self.send(PlayerCommand::Stop);
    }
    fn play(&self) {
        self.send(PlayerCommand::Play);
    }
    /// Relative seek in microseconds.
    fn seek(&self, offset: i64) {
        let target = (self.position_us() + offset).max(0);
        if let Some(d) = self.np.as_ref().and_then(|n| n.duration)
            && target as u128 > d.as_micros()
        {
            // Spec: seeking past the end acts like Next.
            self.send(PlayerCommand::Next);
            return;
        }
        self.send(PlayerCommand::Seek(Duration::from_micros(target as u64)));
    }
    fn set_position(&self, track_id: ObjectPath<'_>, position: i64) {
        let Some(np) = &self.np else { return };
        if track_id.as_str() != track_id_of(np) || position < 0 {
            return; // stale request for a previous track
        }
        self.send(PlayerCommand::Seek(Duration::from_micros(position as u64)));
    }
    fn open_uri(&self, uri: &str) -> fdo::Result<()> {
        let path = uri
            .strip_prefix("file://")
            .map(percent_decode)
            .ok_or_else(|| fdo::Error::NotSupported("only file:// URIs are supported".into()))?;
        self.send(PlayerCommand::PlayFiles { files: vec![PathBuf::from(path)], start: 0 });
        Ok(())
    }

    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> &str {
        match self.np.as_ref().map(|n| n.state) {
            Some(PlaybackState::Playing) => "Playing",
            Some(PlaybackState::Paused) => "Paused",
            _ => "Stopped",
        }
    }
    #[zbus(property)]
    fn loop_status(&self) -> &str {
        loop_status(self.np.as_ref().map(|n| n.repeat).unwrap_or_default())
    }
    #[zbus(property)]
    fn set_loop_status(&mut self, value: &str) {
        let to = match value {
            "Track" => RepeatMode::One,
            "Playlist" => RepeatMode::All,
            _ => RepeatMode::Off,
        };
        let from = self.np.as_ref().map(|n| n.repeat).unwrap_or_default();
        for _ in 0..repeat_cycles(from, to) {
            self.send(PlayerCommand::CycleRepeat);
        }
    }
    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn set_rate(&mut self, _rate: f64) {}
    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn shuffle(&self) -> bool {
        self.np.as_ref().is_some_and(|n| n.shuffle)
    }
    #[zbus(property)]
    fn set_shuffle(&mut self, value: bool) {
        if self.shuffle() != value {
            self.send(PlayerCommand::ToggleShuffle);
        }
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        let mut m = HashMap::new();
        let mut put = |k: &str, v: Value<'_>| {
            if let Ok(v) = v.try_to_owned() {
                m.insert(k.to_string(), v);
            }
        };
        let Some(np) = &self.np else {
            if let Ok(p) = OwnedObjectPath::try_from(NO_TRACK) {
                put("mpris:trackid", Value::from(p));
            }
            return m;
        };
        if let Ok(p) = OwnedObjectPath::try_from(track_id_of(np)) {
            put("mpris:trackid", Value::from(p));
        }
        if let Some(d) = np.duration {
            put("mpris:length", Value::from(d.as_micros() as i64));
        }
        if !np.title.is_empty() {
            put("xesam:title", Value::from(np.title.as_str()));
        }
        if !np.artist.is_empty() {
            put("xesam:artist", Value::from(vec![np.artist.as_str()]));
        }
        if !np.album.is_empty() {
            put("xesam:album", Value::from(np.album.as_str()));
        }
        if let Some(art) = &np.art_path {
            put("mpris:artUrl", Value::from(format!("file://{}", art.display())));
        }
        m
    }
    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.np.as_ref().map(|n| n.volume as f64).unwrap_or(1.0)
    }
    #[zbus(property)]
    fn set_volume(&mut self, value: f64) {
        self.send(PlayerCommand::SetVolume(value.clamp(0.0, 1.0) as f32));
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        self.position_us()
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.loaded()
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.loaded()
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        self.loaded()
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        self.loaded()
    }
    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.np.as_ref().is_some_and(|n| n.duration.is_some())
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn can_control(&self) -> bool {
        true
    }
}

fn track_id_of(np: &NowPlaying) -> String {
    track_id(np)
}

/// Minimal `%XX` decoding for `file://` URIs.
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn np(title: &str) -> NowPlaying {
        NowPlaying { title: title.into(), artist: "A".into(), volume: 0.5, ..Default::default() }
    }

    #[test]
    fn diff_ignores_position() {
        let a = np("x");
        let mut b = a.clone();
        b.position = Duration::from_secs(30);
        assert_eq!(diff(Some(&a), Some(&b)), Changes::default());
        b.title = "y".into();
        assert!(diff(Some(&a), Some(&b)).track);
        assert!(diff(None, Some(&a)).status);
    }

    #[test]
    fn repeat_cycle_counts() {
        assert_eq!(repeat_cycles(RepeatMode::Off, RepeatMode::All), 1);
        assert_eq!(repeat_cycles(RepeatMode::Off, RepeatMode::One), 2);
        assert_eq!(repeat_cycles(RepeatMode::One, RepeatMode::Off), 1);
        assert_eq!(repeat_cycles(RepeatMode::All, RepeatMode::All), 0);
    }

    #[test]
    fn track_ids_are_valid_paths() {
        let id = track_id(&np("Song with spaces & ünïcode"));
        assert!(ObjectPath::try_from(id.as_str()).is_ok());
        assert_ne!(track_id(&np("a")), track_id(&np("b")));
    }

    #[test]
    fn decodes_uris() {
        assert_eq!(percent_decode("/home/e/Music/My%20Song.flac"), "/home/e/Music/My Song.flac");
        assert_eq!(percent_decode("/a%2"), "/a%2");
    }

    #[test]
    fn position_extrapolates_while_playing() {
        let (tx, _rx) = flume::unbounded();
        let mut n = np("x");
        n.state = PlaybackState::Playing;
        n.position = Duration::from_secs(10);
        n.duration = Some(Duration::from_secs(11));
        let p = Player { np: Some(n), at: Instant::now() - Duration::from_secs(5), tx };
        // Clamped to the duration.
        assert_eq!(p.position_us(), 11_000_000);
    }
}
