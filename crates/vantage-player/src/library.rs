//! Music library: scanning, tag reading, caching and grouping. GUI-free.
//!
//! A scan walks every library directory, reuses cached metadata for files
//! whose size and mtime are unchanged, and reads tags (via `lofty`) for the
//! rest, so re-scans of a large library take well under a second.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use lofty::picture::{MimeType, PictureType};
use lofty::prelude::*;
use serde::{Deserialize, Serialize};

/// Extensions we list and can decode (symphonia 0.5 via rodio).
/// Opus/APE/Musepack/WavPack aren't decodable yet, so they're skipped rather
/// than shown and failing on play.
pub const AUDIO_EXTS: &[&str] =
    &["mp3", "mp2", "flac", "ogg", "oga", "m4a", "m4b", "mp4", "aac", "wav", "aif", "aiff", "caf", "mka"];

/// Folder images used when a file has no embedded art, in preference order.
const FOLDER_ART: &[&str] = &["cover", "folder", "front", "album", "albumart"];

pub const UNKNOWN_ARTIST: &str = "Unknown Artist";
pub const UNKNOWN_ALBUM: &str = "Unknown Album";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    /// Album artist, falling back to the track artist. Used for grouping.
    pub album_artist: String,
    pub album: String,
    pub genre: String,
    pub track_no: Option<u32>,
    pub disc_no: Option<u32>,
    pub year: Option<u16>,
    pub duration_ms: u64,
    /// Cached art image (extracted embedded art, or a folder image).
    pub art: Option<PathBuf>,
    pub mtime: u64,
    pub size: u64,
}

impl Track {
    pub fn duration(&self) -> Duration {
        Duration::from_millis(self.duration_ms)
    }

    /// Placeholder metadata from the file name, used when tags can't be read.
    pub fn from_path(path: &Path) -> Self {
        let title = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        Self {
            path: path.to_path_buf(),
            title,
            artist: UNKNOWN_ARTIST.into(),
            album_artist: UNKNOWN_ARTIST.into(),
            album: UNKNOWN_ALBUM.into(),
            genre: String::new(),
            track_no: None,
            disc_no: None,
            year: None,
            duration_ms: 0,
            art: None,
            mtime: 0,
            size: 0,
        }
    }
}

pub fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

fn stat(path: &Path) -> Option<(u64, u64)> {
    let md = fs::metadata(path).ok()?;
    let mtime = md.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
    Some((mtime, md.len()))
}

/// Reads tags, duration and art for one file. Never fails: unreadable tags
/// fall back to the file name.
pub fn read_track(path: &Path, art_dir: &Path) -> Track {
    let mut t = Track::from_path(path);
    if let Some((mtime, size)) = stat(path) {
        t.mtime = mtime;
        t.size = size;
    }
    match lofty::read_from_path(path) {
        Ok(file) => {
            t.duration_ms = file.properties().duration().as_millis() as u64;
            if let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) {
                let s = |v: Option<std::borrow::Cow<'_, str>>| {
                    v.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
                };
                if let Some(v) = s(tag.title()) {
                    t.title = v;
                }
                if let Some(v) = s(tag.artist()) {
                    t.artist = v;
                }
                if let Some(v) = s(tag.album()) {
                    t.album = v;
                }
                t.genre = s(tag.genre()).unwrap_or_default();
                t.album_artist = tag
                    .get_string(ItemKey::AlbumArtist)
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| t.artist.clone());
                t.track_no = tag.track();
                t.disc_no = tag.disk();
                t.year = tag.date().map(|d| d.year).filter(|y| *y > 0);
                let pics = tag.pictures();
                let pic = pics.iter().find(|p| p.pic_type() == PictureType::CoverFront).or(pics.first());
                if let Some(pic) = pic {
                    let ext = match pic.mime_type() {
                        Some(MimeType::Png) => "png",
                        Some(MimeType::Bmp) => "bmp",
                        Some(MimeType::Gif) => "gif",
                        _ => "jpg",
                    };
                    t.art = cache_art(pic.data(), ext, art_dir);
                }
            } else {
                t.album_artist = t.artist.clone();
            }
        }
        Err(e) => log::debug!("tags unreadable for {}: {e}", path.display()),
    }
    if t.art.is_none() {
        t.art = path.parent().and_then(folder_art);
    }
    t.art = t.art.map(|a| shrink_art(&a, art_dir));
    t
}

/// Longest side, in pixels, of the art the UI loads. GPUI decodes an image at
/// full size and keeps it for the life of the app, so a 3000 px cover shown as
/// a 26 px thumbnail would otherwise cost ~36 MB of RAM (plus GPU memory).
/// 512 px still covers the largest place art is drawn, HiDPI included.
pub const ART_MAX_PX: u32 = 512;

/// Returns `src` if it is already at most [`ART_MAX_PX`] (or can't be read),
/// else a downscaled copy cached in `art_dir`, made once.
fn shrink_art(src: &Path, art_dir: &Path) -> PathBuf {
    try_shrink_art(src, art_dir).unwrap_or_else(|| src.to_path_buf())
}

fn try_shrink_art(src: &Path, art_dir: &Path) -> Option<PathBuf> {
    let (w, h) = image::ImageReader::open(src).ok()?.with_guessed_format().ok()?.into_dimensions().ok()?;
    if w.max(h) <= ART_MAX_PX {
        return None;
    }
    let (mtime, size) = stat(src)?;
    let mut key = src.as_os_str().as_encoded_bytes().to_vec();
    key.extend_from_slice(&mtime.to_le_bytes());
    key.extend_from_slice(&size.to_le_bytes());
    let stem = format!("{:016x}-{ART_MAX_PX}", fnv1a(&key));
    for ext in ["jpg", "png"] {
        let p = art_dir.join(format!("{stem}.{ext}"));
        if p.exists() {
            return Some(p);
        }
    }
    let img = image::ImageReader::open(src).ok()?.with_guessed_format().ok()?.decode().ok()?;
    let small = img.thumbnail(ART_MAX_PX, ART_MAX_PX);
    fs::create_dir_all(art_dir).ok()?;
    let (path, tmp) = if small.color().has_alpha() {
        (art_dir.join(format!("{stem}.png")), art_dir.join(format!("{stem}.png.part")))
    } else {
        (art_dir.join(format!("{stem}.jpg")), art_dir.join(format!("{stem}.jpg.part")))
    };
    let written = (|| -> image::ImageResult<()> {
        let mut out = std::io::BufWriter::new(fs::File::create(&tmp)?);
        if small.color().has_alpha() {
            small.write_to(&mut out, image::ImageFormat::Png)?;
        } else {
            let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90);
            small.to_rgb8().write_with_encoder(enc)?;
        }
        std::io::Write::flush(&mut out)?;
        Ok(())
    })();
    if let Err(e) = written {
        log::debug!("downscaling art {}: {e}", src.display());
        let _ = fs::remove_file(&tmp);
        return None;
    }
    fs::rename(&tmp, &path).ok()?;
    Some(path)
}

/// Writes art bytes to `art_dir/<hash>.<ext>` once and returns the path.
/// Tracks of one album share identical bytes, so they share one file.
fn cache_art(data: &[u8], ext: &str, art_dir: &Path) -> Option<PathBuf> {
    if data.is_empty() {
        return None;
    }
    let path = art_dir.join(format!("{:016x}.{ext}", fnv1a(data)));
    if !path.exists() {
        fs::create_dir_all(art_dir).ok()?;
        let tmp = path.with_extension("part");
        fs::write(&tmp, data).ok()?;
        fs::rename(&tmp, &path).ok()?;
    }
    Some(path)
}

/// Stable 64-bit FNV-1a (std's hasher isn't stable across releases).
pub fn fnv1a(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3))
}

/// `cover.jpg`, `folder.png`, … in a directory, case-insensitively.
pub fn folder_art(dir: &Path) -> Option<PathBuf> {
    let mut best: Option<(usize, PathBuf)> = None;
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let p = entry.path();
        let ext = p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
        if !matches!(ext.as_deref(), Some("jpg" | "jpeg" | "png" | "webp")) {
            continue;
        }
        let stem = p.file_stem().and_then(|s| s.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
        if let Some(rank) = FOLDER_ART.iter().position(|n| *n == stem)
            && best.as_ref().is_none_or(|(r, _)| rank < *r)
        {
            best = Some((rank, p));
        }
    }
    best.map(|(_, p)| p)
}

/// All audio files under `dirs` (any depth), skipping hidden entries.
/// Directory symlinks are followed (music often lives on another drive and is
/// linked into ~/Music); each real directory is visited once, so link loops
/// can't hang the scan.
pub fn find_audio_files(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut stack: Vec<PathBuf> = dirs.to_vec();
    while let Some(dir) = stack.pop() {
        let real = dir.canonicalize().unwrap_or_else(|_| dir.clone());
        if !seen.insert(real) {
            continue;
        }
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let p = entry.path();
            // `Path::is_dir`/`is_file` follow symlinks; `file_type` doesn't.
            if p.is_dir() {
                stack.push(p);
            } else if is_audio(&p) && p.is_file() {
                out.push(p);
            }
        }
    }
    out
}

/// Scans `dirs`, reusing `cache` entries whose size+mtime match.
/// `progress(done, total)` is called periodically.
pub fn scan(
    dirs: &[PathBuf],
    cache: &HashMap<PathBuf, Track>,
    art_dir: &Path,
    mut progress: impl FnMut(usize, usize),
) -> Library {
    let files = find_audio_files(dirs);
    let total = files.len();
    let mut tracks = Vec::with_capacity(total);
    // Cached entries from before art was downscaled point at full-size images;
    // map each distinct art file once per scan.
    let mut shrunk: HashMap<PathBuf, PathBuf> = HashMap::new();
    for (i, path) in files.into_iter().enumerate() {
        let cached = cache
            .get(&path)
            .filter(|c| stat(&path) == Some((c.mtime, c.size)) && c.art.as_ref().is_none_or(|a| a.exists()));
        tracks.push(match cached {
            Some(c) => {
                let mut t = c.clone();
                if let Some(a) = t.art.take() {
                    let small = shrunk.entry(a).or_insert_with_key(|a| shrink_art(a, art_dir));
                    t.art = Some(small.clone());
                }
                t
            }
            None => read_track(&path, art_dir),
        });
        if i % 64 == 0 {
            progress(i, total);
        }
    }
    progress(total, total);
    Library::new(tracks)
}

#[derive(Serialize, Deserialize)]
struct CacheFile {
    version: u32,
    tracks: Vec<Track>,
}

const CACHE_VERSION: u32 = 1;

pub fn load_cache(path: &Path) -> Vec<Track> {
    let Ok(bytes) = fs::read(path) else { return Vec::new() };
    match serde_json::from_slice::<CacheFile>(&bytes) {
        Ok(c) if c.version == CACHE_VERSION => c.tracks,
        Ok(_) => Vec::new(),
        Err(e) => {
            log::warn!("ignoring library cache {}: {e}", path.display());
            Vec::new()
        }
    }
}

pub fn save_cache(path: &Path, tracks: &[Track]) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    let file = CacheFile { version: CACHE_VERSION, tracks: tracks.to_vec() };
    fs::write(&tmp, serde_json::to_vec(&file)?)?;
    fs::rename(tmp, path)?;
    Ok(())
}

/// A group of tracks (album, artist or genre). Indices point into
/// [`Library::tracks`], already in play order.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub name: String,
    /// Album: the album artist. Artist/genre: "N albums".
    pub subtitle: String,
    pub year: Option<u16>,
    pub art: Option<PathBuf>,
    pub tracks: Vec<usize>,
    pub duration: Duration,
}

#[derive(Debug, Clone, Default)]
pub struct Library {
    /// Sorted by album artist, year, album, disc, track number, title.
    pub tracks: Vec<Track>,
    pub albums: Vec<Group>,
    pub artists: Vec<Group>,
    pub genres: Vec<Group>,
    index: HashMap<PathBuf, usize>,
}

fn key(s: &str) -> String {
    let s = s.trim();
    let s = s.strip_prefix("The ").or_else(|| s.strip_prefix("the ")).unwrap_or(s);
    s.to_lowercase()
}

impl Library {
    pub fn new(mut tracks: Vec<Track>) -> Self {
        tracks.sort_by_cached_key(|t| {
            (
                key(&t.album_artist),
                t.year.unwrap_or(0),
                key(&t.album),
                t.disc_no.unwrap_or(0),
                t.track_no.unwrap_or(u32::MAX),
                key(&t.title),
                t.path.clone(),
            )
        });
        let index = tracks.iter().enumerate().map(|(i, t)| (t.path.clone(), i)).collect();
        let mut lib = Self { tracks, index, ..Default::default() };
        lib.albums = lib.group_by(
            |t| format!("{}\u{0}{}", key(&t.album_artist), key(&t.album)),
            |t| (t.album.clone(), t.album_artist.clone()),
        );
        lib.albums.sort_by_cached_key(|g| (key(&g.subtitle), g.year.unwrap_or(0), key(&g.name)));
        lib.artists = lib.group_by(|t| key(&t.album_artist), |t| (t.album_artist.clone(), String::new()));
        lib.artists.sort_by_cached_key(|g| key(&g.name));
        lib.genres = lib.group_by(
            |t| if t.genre.is_empty() { "\u{10ffff}".into() } else { key(&t.genre) },
            |t| (if t.genre.is_empty() { "No genre".into() } else { t.genre.clone() }, String::new()),
        );
        lib.genres.sort_by_cached_key(|g| (g.name == "No genre", key(&g.name)));
        for g in lib.artists.iter_mut().chain(lib.genres.iter_mut()) {
            let mut albums: Vec<&str> = g.tracks.iter().map(|&i| lib.tracks[i].album.as_str()).collect();
            albums.dedup();
            albums.sort_unstable();
            albums.dedup();
            g.subtitle = plural(albums.len(), "album");
        }
        lib
    }

    fn group_by(
        &self,
        key_of: impl Fn(&Track) -> String,
        label: impl Fn(&Track) -> (String, String),
    ) -> Vec<Group> {
        let mut map: HashMap<String, usize> = HashMap::new();
        let mut groups: Vec<Group> = Vec::new();
        for (i, t) in self.tracks.iter().enumerate() {
            let k = key_of(t);
            let gi = *map.entry(k).or_insert_with(|| {
                let (name, subtitle) = label(t);
                groups.push(Group {
                    name,
                    subtitle,
                    year: None,
                    art: None,
                    tracks: Vec::new(),
                    duration: Duration::ZERO,
                });
                groups.len() - 1
            });
            let g = &mut groups[gi];
            g.tracks.push(i);
            g.duration += t.duration();
            g.year = g.year.or(t.year);
            if g.art.is_none() {
                g.art = t.art.clone();
            }
        }
        groups
    }

    pub fn get(&self, path: &Path) -> Option<&Track> {
        self.index.get(path).map(|&i| &self.tracks[i])
    }

    pub fn position(&self, path: &Path) -> Option<usize> {
        self.index.get(path).copied()
    }

    pub fn paths(&self, indices: &[usize]) -> Vec<PathBuf> {
        indices.iter().map(|&i| self.tracks[i].path.clone()).collect()
    }

    /// Indices of tracks matching every word of `query` in title, artist,
    /// album or genre (case-insensitive). Empty query → all.
    pub fn search(&self, query: &str) -> Vec<usize> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() {
            return (0..self.tracks.len()).collect();
        }
        self.tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                let hay = format!("{} {} {} {} {}", t.title, t.artist, t.album, t.album_artist, t.genre)
                    .to_lowercase();
                words.iter().all(|w| hay.contains(w.as_str()))
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// Groups whose name or subtitle matches `query`, or containing a match.
    pub fn filter_groups<'a>(groups: &'a [Group], query: &str) -> Vec<&'a Group> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return groups.iter().collect();
        }
        groups
            .iter()
            .filter(|g| g.name.to_lowercase().contains(&q) || g.subtitle.to_lowercase().contains(&q))
            .collect()
    }

    pub fn total_duration(&self) -> Duration {
        self.tracks.iter().map(Track::duration).sum()
    }
}

pub fn plural(n: usize, word: &str) -> String {
    if n == 1 { format!("1 {word}") } else { format!("{n} {word}s") }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn track(artist: &str, album: &str, n: u32, title: &str) -> Track {
        Track {
            path: PathBuf::from(format!("/m/{artist}/{album}/{n:02} {title}.flac")),
            title: title.into(),
            artist: artist.into(),
            album_artist: artist.into(),
            album: album.into(),
            genre: if artist == "Beta" { "Jazz".into() } else { String::new() },
            track_no: Some(n),
            disc_no: None,
            year: Some(2000),
            duration_ms: 60_000,
            art: None,
            mtime: 0,
            size: 0,
        }
    }

    pub fn sample() -> Library {
        Library::new(vec![
            track("Beta", "Two", 2, "B2"),
            track("Alpha", "One", 2, "A2"),
            track("The Gamma", "Three", 1, "G1"),
            track("Alpha", "One", 1, "A1"),
            track("Beta", "Two", 1, "B1"),
        ])
    }

    #[test]
    fn sorts_and_groups() {
        let lib = sample();
        let titles: Vec<_> = lib.tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["A1", "A2", "B1", "B2", "G1"]);
        assert_eq!(lib.albums.len(), 3);
        assert_eq!(lib.albums[0].name, "One");
        assert_eq!(lib.albums[0].tracks, vec![0, 1]);
        assert_eq!(lib.albums[0].duration, Duration::from_secs(120));
        let artists: Vec<_> = lib.artists.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(artists, ["Alpha", "Beta", "The Gamma"]);
        assert_eq!(lib.artists[0].subtitle, "1 album");
        assert_eq!(lib.genres.first().unwrap().name, "Jazz");
        assert_eq!(lib.genres.last().unwrap().name, "No genre");
    }

    #[test]
    fn search_matches_all_words() {
        let lib = sample();
        assert_eq!(lib.search("alpha a2"), vec![1]);
        assert_eq!(lib.search("jazz").len(), 2);
        assert_eq!(lib.search("  ").len(), 5);
        assert!(lib.search("nope").is_empty());
        assert_eq!(lib.position(Path::new("/m/Beta/Two/01 B1.flac")), Some(2));
    }

    #[test]
    fn audio_extensions() {
        assert!(is_audio(Path::new("a/b.FLAC")));
        assert!(is_audio(Path::new("x.mp3")));
        assert!(!is_audio(Path::new("cover.jpg")));
        assert!(!is_audio(Path::new("noext")));
    }

    #[test]
    fn finds_nested_and_symlinked_folders() {
        let root = std::env::temp_dir().join(format!("vantage-nested-{}", std::process::id()));
        let outside = root.join("elsewhere").join("Album B");
        let music = root.join("Music");
        fs::create_dir_all(music.join("Artist A").join("Album A").join("CD1")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(music.join("Artist A").join("Album A").join("CD1").join("01.flac"), b"x").unwrap();
        fs::write(outside.join("02.mp3"), b"x").unwrap();
        std::os::unix::fs::symlink(root.join("elsewhere"), music.join("Linked")).unwrap();
        // A loop must not hang or duplicate.
        std::os::unix::fs::symlink(&music, music.join("Artist A").join("loop")).unwrap();
        let mut found = find_audio_files(std::slice::from_ref(&music));
        found.sort();
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found.iter().any(|p| p.ends_with("CD1/01.flac")));
        assert!(found.iter().any(|p| p.ends_with("Linked/Album B/02.mp3")));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn scan_dir_with_cache_and_folder_art() {
        let root = std::env::temp_dir().join(format!("vantage-scan-{}", std::process::id()));
        let album = root.join("Artist").join("Album");
        fs::create_dir_all(&album).unwrap();
        fs::create_dir_all(root.join(".hidden")).unwrap();
        fs::write(album.join("01 Song.mp3"), b"not really audio").unwrap();
        fs::write(album.join("Folder.JPG"), b"jpg").unwrap();
        fs::write(album.join("notes.txt"), b"x").unwrap();
        fs::write(root.join(".hidden").join("x.mp3"), b"x").unwrap();

        let art = root.join("art");
        let lib = scan(std::slice::from_ref(&root), &HashMap::new(), &art, |_, _| {});
        assert_eq!(lib.tracks.len(), 1);
        let t = &lib.tracks[0];
        assert_eq!(t.title, "01 Song");
        assert_eq!(t.album, UNKNOWN_ALBUM);
        assert_eq!(t.art.as_deref(), Some(album.join("Folder.JPG").as_path()));

        // Cache round-trip, and cached entries are reused.
        let cache_path = root.join("cache.json");
        save_cache(&cache_path, &lib.tracks).unwrap();
        let mut cached: HashMap<_, _> =
            load_cache(&cache_path).into_iter().map(|t| (t.path.clone(), t)).collect();
        cached.values_mut().for_each(|t| t.title = "From cache".into());
        let lib2 = scan(std::slice::from_ref(&root), &cached, &art, |_, _| {});
        assert_eq!(lib2.tracks[0].title, "From cache");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn art_is_deduplicated() {
        let dir = std::env::temp_dir().join(format!("vantage-art-{}", std::process::id()));
        let a = cache_art(b"same", "jpg", &dir).unwrap();
        let b = cache_art(b"same", "jpg", &dir).unwrap();
        assert_eq!(a, b);
        assert_eq!(fs::read(&a).unwrap(), b"same");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn large_art_is_downscaled_once_small_art_kept() {
        let dir = std::env::temp_dir().join(format!("vantage-shrink-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let big = dir.join("cover.png");
        image::RgbImage::from_pixel(1200, 800, image::Rgb([200, 40, 90])).save(&big).unwrap();
        let small = dir.join("small.png");
        image::RgbImage::from_pixel(300, 300, image::Rgb([1, 2, 3])).save(&small).unwrap();
        let art_dir = dir.join("art");

        let a = shrink_art(&big, &art_dir);
        assert_ne!(a, big);
        assert!(a.starts_with(&art_dir));
        let (w, h) = image::image_dimensions(&a).unwrap();
        assert_eq!((w, h), (ART_MAX_PX, ART_MAX_PX * 2 / 3));
        // Reused, and idempotent on its own output.
        assert_eq!(shrink_art(&big, &art_dir), a);
        assert_eq!(shrink_art(&a, &art_dir), a);
        // Small or unreadable images are left alone.
        assert_eq!(shrink_art(&small, &art_dir), small);
        assert_eq!(shrink_art(&dir.join("missing.jpg"), &art_dir), dir.join("missing.jpg"));
        fs::remove_dir_all(&dir).ok();
    }
}

/// A folder under a music root, used as an automatic playlist (termusic
/// style). `tracks` includes everything below it, in path order, so an
/// "Artist" folder plays all its album folders in order.
#[derive(Debug, Clone, PartialEq)]
pub struct FolderNode {
    pub path: PathBuf,
    pub name: String,
    /// 0 for folders directly inside a music root.
    pub depth: usize,
    pub tracks: Vec<PathBuf>,
    pub has_children: bool,
}

/// Builds the folder tree (pre-order: each folder followed by its
/// sub-folders, alphabetically) from the library's tracks. The music roots
/// themselves aren't listed: that's just "all songs".
pub fn folder_playlists<'a>(tracks: impl Iterator<Item = &'a Path>, roots: &[PathBuf]) -> Vec<FolderNode> {
    use std::collections::BTreeMap;
    // Path's Ord compares component-wise, so a BTreeMap yields pre-order.
    let mut by_dir: BTreeMap<PathBuf, (usize, Vec<PathBuf>)> = BTreeMap::new();
    for t in tracks {
        let Some(root) = roots.iter().filter(|r| t.starts_with(r)).max_by_key(|r| r.as_os_str().len()) else {
            continue;
        };
        let mut dir = t.parent();
        while let Some(d) = dir {
            if d == root.as_path() || !d.starts_with(root) {
                break;
            }
            let depth = d.strip_prefix(root).map(|r| r.components().count() - 1).unwrap_or(0);
            by_dir.entry(d.to_path_buf()).or_insert_with(|| (depth, Vec::new())).1.push(t.to_path_buf());
            dir = d.parent();
        }
    }
    let dirs: Vec<PathBuf> = by_dir.keys().cloned().collect();
    by_dir
        .into_iter()
        .enumerate()
        .map(|(i, (path, (depth, mut tracks)))| {
            tracks.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
            let has_children = dirs.get(i + 1).is_some_and(|n| n.starts_with(&path));
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            FolderNode { path, name, depth, tracks, has_children }
        })
        .collect()
}

/// "Track 2" < "Track 10": compares digit runs numerically.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, _) => return std::cmp::Ordering::Less,
            (_, None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = a.peek().copied().filter(char::is_ascii_digit) {
                    na.push(c);
                    a.next();
                }
                let mut nb = String::new();
                while let Some(c) = b.peek().copied().filter(char::is_ascii_digit) {
                    nb.push(c);
                    b.next();
                }
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                let ord = x.to_lowercase().cmp(y.to_lowercase());
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
                a.next();
                b.next();
            }
        }
    }
}

#[cfg(test)]
mod folder_tests {
    use super::*;

    #[test]
    fn folders_become_playlists() {
        let root = PathBuf::from("/m");
        let files: Vec<PathBuf> = [
            "/m/Artist/Album 2/10 b.mp3",
            "/m/Artist/Album 2/2 a.mp3",
            "/m/Artist/Album 1/01.flac",
            "/m/Loose.mp3",
            "/m/Zed/x.ogg",
            "/other/y.mp3",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        let nodes = folder_playlists(files.iter().map(|p| p.as_path()), &[root]);
        let names: Vec<_> = nodes.iter().map(|n| (n.name.as_str(), n.depth, n.has_children)).collect();
        assert_eq!(
            names,
            vec![("Artist", 0, true), ("Album 1", 1, false), ("Album 2", 1, false), ("Zed", 0, false)]
        );
        assert_eq!(nodes[0].tracks.len(), 3);
        // Natural order inside a folder: 2 before 10.
        assert!(nodes[2].tracks[0].ends_with("2 a.mp3"));
        assert!(nodes[2].tracks[1].ends_with("10 b.mp3"));
        // Artist folder plays Album 1 before Album 2.
        assert!(nodes[0].tracks[0].ends_with("01.flac"));
    }
}
