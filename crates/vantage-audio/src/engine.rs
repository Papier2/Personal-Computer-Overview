//! Threads that turn captured samples into frames.
//!
//! ```text
//!  PipeWire thread ──push──▶ SampleRing ◀──read── analysis thread (`fps`, default 30 Hz) ──flume──▶ GPUI task ──▶ Bus
//! ```
//!
//! The capture side only copies samples (downmixed to mono) into the ring; all
//! FFT work happens on the analysis thread, which publishes only while there is
//! something to show and exits when the GPUI side drops its receiver.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::dsp::{Analyzer, DspConfig, Frame};

/// Fixed-size ring of the most recent mono samples.
pub struct SampleRing {
    inner: Mutex<RingInner>,
    rate: AtomicU32,
}

struct RingInner {
    buf: Vec<f32>,
    pos: usize,
    written: u64,
    last_write: Option<Instant>,
}

impl SampleRing {
    pub const CAPACITY: usize = 16_384;

    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(RingInner {
                buf: vec![0.0; Self::CAPACITY],
                pos: 0,
                written: 0,
                last_write: None,
            }),
            rate: AtomicU32::new(48_000),
        })
    }

    pub fn set_rate(&self, rate: u32) {
        if rate > 0 {
            self.rate.store(rate, Ordering::Relaxed);
        }
    }

    pub fn rate(&self) -> u32 {
        self.rate.load(Ordering::Relaxed)
    }

    /// Appends interleaved frames, averaging `channels` into mono.
    pub fn push_interleaved(&self, samples: impl Iterator<Item = f32>, channels: usize) {
        let channels = channels.max(1);
        let Ok(mut r) = self.inner.lock() else { return };
        let mut acc = 0.0;
        let mut n = 0;
        for s in samples {
            acc += s;
            n += 1;
            if n == channels {
                let pos = r.pos;
                r.buf[pos] = acc / channels as f32;
                r.pos = (pos + 1) % Self::CAPACITY;
                r.written += 1;
                acc = 0.0;
                n = 0;
            }
        }
        r.last_write = Some(Instant::now());
    }

    /// Copies the newest `len` samples (oldest first) into `out`.
    /// Returns `false` when nothing has arrived recently (stream idle/suspended).
    pub fn latest(&self, len: usize, out: &mut Vec<f32>) -> bool {
        let len = len.min(Self::CAPACITY);
        out.clear();
        let Ok(r) = self.inner.lock() else { return false };
        let fresh = r.last_write.is_some_and(|t| t.elapsed() < Duration::from_millis(250));
        let start = (r.pos + Self::CAPACITY - len) % Self::CAPACITY;
        if start + len <= Self::CAPACITY {
            out.extend_from_slice(&r.buf[start..start + len]);
        } else {
            out.extend_from_slice(&r.buf[start..]);
            out.extend_from_slice(&r.buf[..len - (Self::CAPACITY - start)]);
        }
        fresh
    }
}

/// Runs the analyser at `DspConfig::fps` (default 30 Hz) until `out` is
/// disconnected. Each published frame repaints the window, so the rate is the
/// visualiser's frame rate.
///
/// Frames are sent while audio is active, plus one final resting frame when it
/// stops, so idle CPU use is a timer tick and a lock.
pub fn spawn_analysis(
    ring: Arc<SampleRing>,
    config: flume::Receiver<DspConfig>,
    initial: DspConfig,
    out: flume::Sender<Frame>,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    spawn_analysis_until(ring, config, initial, out, Arc::new(AtomicBool::new(false)), "vantage-audio-dsp")
}

/// Like [`spawn_analysis`], but also exits once `stop` is set. Used for the
/// microphone, whose capture only runs while its panel is shown.
pub fn spawn_analysis_until(
    ring: Arc<SampleRing>,
    config: flume::Receiver<DspConfig>,
    initial: DspConfig,
    out: flume::Sender<Frame>,
    stop: Arc<AtomicBool>,
    name: &str,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new().name(name.into()).spawn(move || {
        let mut tick = initial.frame_interval();
        let mut analyzer = Analyzer::new(initial, ring.rate());
        let mut buf = Vec::with_capacity(SampleRing::CAPACITY);
        let mut was_active = false;
        let mut last = Instant::now();
        let mut next = Instant::now();
        loop {
            next += tick;
            let now = Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            } else {
                next = now; // fell behind (suspend etc.): don't try to catch up
            }

            if stop.load(Ordering::Relaxed) {
                return;
            }
            match config.try_recv() {
                Ok(cfg) => {
                    // Drain to the newest config.
                    let cfg = config.try_iter().last().unwrap_or(cfg);
                    tick = cfg.frame_interval();
                    analyzer.set_config(cfg);
                }
                Err(flume::TryRecvError::Disconnected) => return,
                Err(flume::TryRecvError::Empty) => {}
            }
            if ring.rate() != analyzer.rate() {
                analyzer = Analyzer::new(analyzer.config().clone(), ring.rate());
            }

            let fresh = ring.latest(analyzer.window_len(), &mut buf);
            if !fresh {
                if !was_active {
                    // Nothing playing and nothing animating: skip the FFT.
                    last = Instant::now();
                    if out.is_disconnected() {
                        return;
                    }
                    continue;
                }
                buf.iter_mut().for_each(|s| *s = 0.0);
            }
            let now = Instant::now();
            let dt = (now - last).as_secs_f32();
            last = now;
            let frame = analyzer.process(&buf, dt);
            let active = frame.active;
            if (active || was_active) && out.send(frame).is_err() {
                return;
            }
            was_active = active;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_downmixes_and_wraps() {
        let ring = SampleRing::new();
        ring.push_interleaved([1.0, 0.0, 0.5, 0.5].into_iter(), 2);
        let mut out = Vec::new();
        assert!(ring.latest(2, &mut out));
        assert_eq!(out, vec![0.5, 0.5]);

        let n = SampleRing::CAPACITY + 10;
        ring.push_interleaved((0..n).map(|i| i as f32), 1);
        ring.latest(3, &mut out);
        assert_eq!(out, vec![(n - 3) as f32, (n - 2) as f32, (n - 1) as f32]);
    }

    #[test]
    fn idle_ring_is_not_fresh() {
        let ring = SampleRing::new();
        let mut out = Vec::new();
        assert!(!ring.latest(16, &mut out));
        assert_eq!(out.len(), 16);
    }

    #[test]
    fn analysis_thread_publishes_then_stops() {
        let ring = SampleRing::new();
        let (_cfg_tx, cfg_rx) = flume::unbounded();
        let (tx, rx) = flume::unbounded();
        let h = spawn_analysis(ring.clone(), cfg_rx, DspConfig::default(), tx).unwrap();
        let tone: Vec<f32> =
            (0..8192).map(|i| 0.5 * (std::f32::consts::TAU * 440.0 * i as f32 / 48_000.0).sin()).collect();
        ring.push_interleaved(tone.into_iter(), 1);
        let f = rx.recv_timeout(Duration::from_secs(2)).expect("a frame while audio is fresh");
        assert_eq!(f.bars.len(), 48);
        drop(rx);
        h.join().unwrap();
    }

    #[test]
    fn analysis_thread_exits_on_stop() {
        let ring = SampleRing::new();
        let (_cfg_tx, cfg_rx) = flume::unbounded();
        let (tx, _rx) = flume::unbounded();
        let stop = Arc::new(AtomicBool::new(false));
        let h = spawn_analysis_until(ring, cfg_rx, DspConfig::default(), tx, stop.clone(), "t").unwrap();
        std::thread::sleep(Duration::from_millis(50));
        stop.store(true, Ordering::Relaxed);
        h.join().unwrap();
    }
}
