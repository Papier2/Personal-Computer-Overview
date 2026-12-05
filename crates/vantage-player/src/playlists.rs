//! Playlists stored as plain `.m3u8` files in `~/.local/share/vantage/playlists`,
//! so they work with any other player too (and other players' M3U files
//! dropped in that folder show up here).

use std::fs;
use std::path::{Path, PathBuf};

use crate::library::Library;

#[derive(Debug, Clone, PartialEq)]
pub struct Playlist {
    pub name: String,
    pub file: PathBuf,
    pub tracks: Vec<PathBuf>,
}

/// Parses M3U/M3U8 text. Relative entries resolve against `base`; URLs and
/// comments are skipped.
pub fn parse_m3u(text: &str, base: &Path) -> Vec<PathBuf> {
    text.lines()
        .map(|l| l.trim().trim_start_matches('\u{feff}'))
        .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.contains("://"))
        .map(|l| {
            let l = l.strip_prefix("file://").unwrap_or(l);
            let p = PathBuf::from(l);
            if p.is_absolute() { p } else { base.join(p) }
        })
        .collect()
}

pub fn to_m3u(tracks: &[PathBuf], library: Option<&Library>) -> String {
    let mut s = String::from("#EXTM3U\n");
    for p in tracks {
        if let Some(t) = library.and_then(|l| l.get(p)) {
            s.push_str(&format!("#EXTINF:{},{} - {}\n", t.duration_ms / 1000, t.artist, t.title));
        }
        s.push_str(&p.to_string_lossy());
        s.push('\n');
    }
    s
}

/// A file name that's safe on any filesystem.
pub fn file_name_for(name: &str) -> String {
    let clean: String = name
        .trim()
        .chars()
        .map(|c| if c == '/' || c == '\\' || c.is_control() || c == ':' { '_' } else { c })
        .collect();
    let clean = clean.trim_start_matches('.');
    if clean.is_empty() { "Playlist".into() } else { clean.chars().take(120).collect() }
}

pub fn load_all(dir: &Path) -> Vec<Playlist> {
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<Playlist> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| matches!(p.extension().and_then(|e| e.to_str()), Some("m3u" | "m3u8")))
        .filter_map(|file| {
            let text = fs::read(&file).ok()?;
            let text = String::from_utf8_lossy(&text);
            Some(Playlist {
                name: file.file_stem()?.to_string_lossy().into_owned(),
                tracks: parse_m3u(&text, dir),
                file,
            })
        })
        .collect();
    out.sort_by_key(|p| p.name.to_lowercase());
    out
}

pub fn save(p: &Playlist, library: Option<&Library>) -> anyhow::Result<()> {
    if let Some(dir) = p.file.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = p.file.with_extension("m3u8.tmp");
    fs::write(&tmp, to_m3u(&p.tracks, library))?;
    fs::rename(tmp, &p.file)?;
    Ok(())
}

/// A new, unused playlist file name in `dir` (e.g. "Playlist 3").
pub fn new_playlist(dir: &Path, name: &str, existing: &[Playlist]) -> Playlist {
    let base = file_name_for(name);
    let mut name = base.clone();
    let mut n = 2;
    while existing.iter().any(|p| p.name.eq_ignore_ascii_case(&name))
        || dir.join(format!("{name}.m3u8")).exists()
    {
        name = format!("{base} {n}");
        n += 1;
    }
    Playlist { file: dir.join(format!("{name}.m3u8")), name, tracks: Vec::new() }
}

/// Renames on disk. Returns the updated playlist.
pub fn rename(p: &Playlist, new_name: &str, existing: &[Playlist]) -> anyhow::Result<Playlist> {
    let dir = p.file.parent().unwrap_or(Path::new("."));
    let others: Vec<Playlist> = existing.iter().filter(|e| e.file != p.file).cloned().collect();
    let mut target = new_playlist(dir, new_name, &others);
    if target.file == p.file {
        return Ok(p.clone());
    }
    fs::rename(&p.file, &target.file)?;
    target.tracks = p.tracks.clone();
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m3u_roundtrip_and_relative_paths() {
        let text = "#EXTM3U\n#EXTINF:10,A - B\n/abs/a.mp3\nrel/b.flac\n\nhttp://x/y.mp3\n";
        let got = parse_m3u(text, Path::new("/base"));
        assert_eq!(got, vec![PathBuf::from("/abs/a.mp3"), PathBuf::from("/base/rel/b.flac")]);
        assert_eq!(parse_m3u(&to_m3u(&got, None), Path::new("/")), got);
    }

    #[test]
    fn names_are_sanitised_and_unique() {
        assert_eq!(file_name_for("a/b:c"), "a_b_c");
        assert_eq!(file_name_for("..."), "Playlist");
        let dir = std::env::temp_dir().join(format!("vantage-pl-{}", std::process::id()));
        let a = new_playlist(&dir, "Mix", &[]);
        let b = new_playlist(&dir, "mix", std::slice::from_ref(&a));
        assert_eq!(b.name, "mix 2");
    }

    #[test]
    fn save_load_rename() {
        let dir = std::env::temp_dir().join(format!("vantage-pl2-{}", std::process::id()));
        let mut p = new_playlist(&dir, "Road trip", &[]);
        p.tracks = vec!["/a.mp3".into(), "/b.mp3".into()];
        save(&p, None).unwrap();
        let all = load_all(&dir);
        assert_eq!(all, vec![p.clone()]);
        let r = rename(&p, "Night drive", &all).unwrap();
        assert_eq!(r.name, "Night drive");
        assert!(!p.file.exists() && r.file.exists());
        assert_eq!(load_all(&dir)[0].tracks, p.tracks);
        fs::remove_dir_all(&dir).ok();
    }
}
