//! MangoHud has no live API; it can log frame data to CSV. We read the most
//! recent log for a last-session FPS summary. Logging is opt-in in MangoHud
//! (`output_folder=` + `autostart_log=` or the log hotkey).

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq)]
pub struct FpsSummary {
    pub game: String,
    pub when: SystemTime,
    pub avg_fps: f32,
    pub low_1pct: f32,
    pub frames: usize,
}

/// `output_folder` from MangoHud's config, else `$HOME`.
pub fn log_dir() -> Option<PathBuf> {
    let cfg = dirs::config_dir()?.join("MangoHud/MangoHud.conf");
    let from_cfg = fs::read_to_string(cfg).ok().and_then(|t| {
        t.lines().find_map(|l| {
            let l = l.trim();
            l.strip_prefix("output_folder").map(|v| v.trim_start_matches([' ', '=']).trim().to_string())
        })
    });
    match from_cfg {
        Some(p) if !p.is_empty() => {
            Some(PathBuf::from(p.replacen('~', &dirs::home_dir()?.to_string_lossy(), 1)))
        }
        _ => dirs::home_dir(),
    }
}

/// Summary of the newest `*.csv` MangoHud log in `dir`.
pub fn latest(dir: &Path) -> Option<FpsSummary> {
    let newest = fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "csv"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max_by_key(|(t, _)| *t)?;
    let text = fs::read_to_string(&newest.1).ok()?;
    let mut s = parse(&text)?;
    s.when = newest.0;
    s.game = newest
        .1
        .file_stem()
        .map(|n| n.to_string_lossy().split('_').next().unwrap_or("").to_string())
        .unwrap_or_default();
    Some(s)
}

/// Parses MangoHud's CSV: a system-info preamble, then a header row
/// starting with `fps,` and one row per frame.
pub fn parse(text: &str) -> Option<FpsSummary> {
    let mut lines = text.lines();
    let header = lines.by_ref().find(|l| l.starts_with("fps,"))?;
    let cols: Vec<&str> = header.split(',').collect();
    let ft_col = cols.iter().position(|c| *c == "frametime")?;
    let mut frametimes: Vec<f32> = lines
        .filter_map(|l| l.split(',').nth(ft_col)?.trim().parse::<f32>().ok())
        .filter(|f| *f > 0.0)
        .collect();
    if frametimes.is_empty() {
        return None;
    }
    let total_ms: f32 = frametimes.iter().sum();
    let avg_fps = frametimes.len() as f32 * 1000.0 / total_ms;
    frametimes.sort_by(|a, b| b.total_cmp(a)); // slowest first
    let worst = &frametimes[..(frametimes.len() / 100).max(1)];
    let low_1pct = 1000.0 / (worst.iter().sum::<f32>() / worst.len() as f32);
    Some(FpsSummary {
        game: String::new(),
        when: SystemTime::UNIX_EPOCH,
        avg_fps,
        low_1pct,
        frames: frametimes.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mangohud_csv() {
        let mut csv = String::from(
            "os,cpu,gpu\nLinux,Ryzen,RX\n--------FRAME METRICS--------\nfps,frametime,cpu_load\n",
        );
        for _ in 0..99 {
            csv.push_str("100,10.0,50\n");
        }
        csv.push_str("20,50.0,50\n");
        let s = parse(&csv).unwrap();
        assert_eq!(s.frames, 100);
        assert!((s.avg_fps - 1000.0 / 10.4).abs() < 0.5, "{}", s.avg_fps);
        assert!((s.low_1pct - 20.0).abs() < 0.1, "{}", s.low_1pct);
    }
}
