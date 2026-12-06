//! Headless check of the capture + analysis pipeline, no window needed:
//!
//! ```sh
//! cargo run -p vantage-audio --example probe        # play some music, watch the bars
//! cargo run -p vantage-audio --example probe -- 5   # stop after 5 seconds
//! cargo run -p vantage-audio --example probe -- 5 --mic  # default microphone
//! ```

use std::time::{Duration, Instant};

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use vantage_audio::capture::{self, CaptureStatus, Source};
use vantage_audio::dsp::DspConfig;
use vantage_audio::engine::{SampleRing, spawn_analysis};

fn main() {
    let secs: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(u64::MAX);
    let source = if std::env::args().any(|a| a == "--mic") { Source::Input } else { Source::Output };
    let stop = Arc::new(AtomicBool::new(false));
    let ring = SampleRing::new();
    let (status_tx, status_rx) = flume::unbounded();
    let (_cfg_tx, cfg_rx) = flume::unbounded();
    let (tx, rx) = flume::bounded(4);
    let cfg = DspConfig { bars: 32, ..DspConfig::default() };
    spawn_analysis(ring.clone(), cfg_rx, cfg, tx).expect("analysis thread");
    capture::spawn_source(ring, source, String::new(), status_tx, stop.clone());

    let end = Instant::now() + Duration::from_secs(secs.min(1 << 40));
    let mut frames = 0u64;
    let mut last_print = Instant::now();
    while Instant::now() < end {
        for s in status_rx.try_iter() {
            println!("status: {s:?}");
            if let CaptureStatus::Unavailable(_) = s {
                // keeps retrying in the background
            }
        }
        if let Ok(f) = rx.recv_timeout(Duration::from_millis(200)) {
            frames += 1;
            if last_print.elapsed() > Duration::from_millis(250) {
                last_print = Instant::now();
                let bars: String = f
                    .bars
                    .iter()
                    .map(|v| [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'][(v * 8.0).round() as usize])
                    .collect();
                println!("|{bars}| level {:.2} bass {:.2} pulse {:.2}", f.level, f.bass, f.pulse);
            }
        }
    }
    println!("frames received: {frames}");
    // Stop the capture thread and wait for it to say goodbye (status sender dropped).
    stop.store(true, Ordering::Relaxed);
    let t = Instant::now();
    while status_rx.recv_timeout(Duration::from_secs(3)).is_ok() {}
    println!("capture stopped after {} ms", t.elapsed().as_millis());
}
