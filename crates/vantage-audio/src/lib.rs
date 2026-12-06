//! Audio visualisation (CAVA-inspired). Owned by the Audio Visualisation
//! workstream.
//!
//! * [`capture`] – PipeWire stream on the default output's monitor (no root).
//! * [`engine`]  – sample ring + analysis thread (`fps` setting, default 30 Hz).
//! * [`dsp`]     – GUI-free FFT/smoothing/auto-gain/waveform (unit-tested).
//! * [`view`]    – the drawing: five styles, palettes, peak caps, hover controls.
//! * [`settings`] – `[modules.audio]` schema.
//!
//! Publishes [`AudioLevels`] to `Bus::audio` and the bass envelope to
//! `Bus::set_pulse` while audio is playing, and nothing while it's silent.
//! Audio-reactive colour follows the app-wide "React to audio" setting.
//!
//! Panels: `audio.spectrum` (bars), `audio.wave` (oscilloscope),
//! `audio.mic` (spectrum of the default microphone) and `audio.compact`
//! (small, control-less, meant for the mini-player).
//!
//! The microphone store only opens its PipeWire stream while `audio.mic` is a
//! visible panel in the layout, and never publishes to the bus, so music
//! colours keep following the speakers. Other
//! crates can embed the compact one without depending on this crate:
//! `PanelRegistry::get(cx, "audio.compact").map(|p| (p.build)(window, cx))`.

pub mod capture;
pub mod dsp;
pub mod engine;
pub mod settings;
pub mod view;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{App, AppContext as _, Context, Entity, Global};
use vantage_core::bus::AudioLevels;
use vantage_ui::bus::Bus;
use vantage_ui::{Icon, PanelDescriptor, PanelRegistry, Settings};

pub use capture::{CaptureStatus, Source};
pub use settings::{AudioSettings, Gradient, Style};
pub use view::VisualizerView;

use crate::dsp::{DspConfig, Frame};
use crate::engine::SampleRing;

/// Panel ids. Persisted in layouts: never rename.
pub const PANEL_SPECTRUM: &str = "audio.spectrum";
pub const PANEL_WAVE: &str = "audio.wave";
pub const PANEL_COMPACT: &str = "audio.compact";
pub const PANEL_MIC: &str = "audio.mic";

pub fn init(cx: &mut App) {
    let store = AudioStore::start(cx);
    let mic = AudioStore::start_source(cx, Source::Input);
    cx.set_global(MicHandle(mic.clone()));

    let s = store.clone();
    PanelRegistry::register(
        cx,
        PanelDescriptor::new(PANEL_SPECTRUM, "Spectrum", Icon::Wave, (2, 1), move |_, cx| {
            let s = s.clone();
            cx.new(|cx| VisualizerView::new(s, PANEL_SPECTRUM, None, false, cx)).into()
        }),
    );
    let s = store.clone();
    PanelRegistry::register(
        cx,
        PanelDescriptor::new(PANEL_WAVE, "Waveform", Icon::Wave, (2, 1), move |_, cx| {
            let s = s.clone();
            cx.new(|cx| VisualizerView::new(s, PANEL_WAVE, Some(Style::Scope), false, cx)).into()
        }),
    );
    PanelRegistry::register(
        cx,
        PanelDescriptor::new(PANEL_MIC, "Microphone", Icon::Wave, (2, 1), move |_, cx| {
            let s = mic.clone();
            cx.new(|cx| VisualizerView::new(s, PANEL_MIC, Some(Style::Mirrored), false, cx)).into()
        }),
    );
    let s = store;
    PanelRegistry::register(
        cx,
        PanelDescriptor::new(PANEL_COMPACT, "Mini visualizer", Icon::Wave, (1, 1), move |_, cx| {
            let s = s.clone();
            cx.new(|cx| VisualizerView::new(s, PANEL_COMPACT, Some(Style::Mirrored), true, cx)).into()
        }),
    );
}

/// Running capture + analysis threads. Dropping it stops both (the mic store
/// drops it when its panel leaves the dashboard).
struct Session {
    stop: Arc<AtomicBool>,
    config_tx: flume::Sender<DspConfig>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Live visualiser state shared by every visualiser view of one source.
pub struct AudioStore {
    pub frame: Frame,
    pub status: CaptureStatus,
    pub settings: AudioSettings,
    pub source: Source,
    /// Centre frequency of each bar at the current sample rate.
    pub bar_hz: Vec<f32>,
    rate: u32,
    session: Option<Session>,
    /// Bumped per session so late messages from a stopped one are ignored.
    generation: u64,
    /// Only the output store publishes levels and pulse to the bus.
    bus_levels: Option<Entity<AudioLevels>>,
}

/// The system-output store (what the speakers play).
#[derive(Clone)]
pub struct AudioHandle(pub Entity<AudioStore>);
impl Global for AudioHandle {}

/// The microphone store.
#[derive(Clone)]
pub struct MicHandle(pub Entity<AudioStore>);
impl Global for MicHandle {}

impl AudioStore {
    /// Starts the system-output store and makes it the [`AudioHandle`].
    pub fn start(cx: &mut App) -> Entity<Self> {
        let store = Self::start_source(cx, Source::Output);
        cx.set_global(AudioHandle(store.clone()));
        store
    }

    /// Creates a store for `source`. Output capture runs whenever capture is
    /// enabled; input (microphone) capture only while [`PANEL_MIC`] is visible.
    pub fn start_source(cx: &mut App, source: Source) -> Entity<Self> {
        let settings: AudioSettings = cx
            .try_global::<Settings>()
            .map(|_| Settings::get(cx).module(AudioSettings::MODULE))
            .unwrap_or_default();
        let bus_levels = (source == Source::Output).then(|| Bus::audio(cx));

        let store = cx.new(|cx: &mut Context<Self>| {
            let rate = 48_000;
            let mut this = Self {
                frame: Frame::default(),
                status: CaptureStatus::Disabled,
                bar_hz: dsp::bar_frequencies(&settings.dsp(), rate),
                settings,
                source,
                rate,
                session: None,
                generation: 0,
                bus_levels,
            };
            this.sync_session(cx);
            this
        });

        // Pick up edits made elsewhere (settings screen, layout changes) and
        // start/stop capture to match.
        cx.observe_global::<Settings>({
            let store = store.downgrade();
            move |cx| {
                let new: AudioSettings = Settings::get(cx).module(AudioSettings::MODULE);
                if let Some(store) = store.upgrade() {
                    store.update(cx, |s, cx| {
                        s.set_settings(new, cx);
                        s.sync_session(cx);
                    });
                }
            }
        })
        .detach();

        store
    }

    fn target(&self) -> &str {
        match self.source {
            Source::Output => &self.settings.target,
            Source::Input => &self.settings.mic_target,
        }
    }

    fn wants_capture(&self, cx: &App) -> bool {
        if !self.settings.enabled {
            return false;
        }
        match self.source {
            Source::Output => true,
            Source::Input => self.settings.mic_enabled && mic_panel_visible(cx),
        }
    }

    /// Starts or stops the capture session to match settings and layout.
    fn sync_session(&mut self, cx: &mut Context<Self>) {
        match (self.wants_capture(cx), self.session.is_some()) {
            (true, false) => self.start_session(cx),
            (false, true) => self.stop_session(cx),
            _ => {}
        }
    }

    fn stop_session(&mut self, cx: &mut Context<Self>) {
        self.session = None; // Drop sets the stop flag.
        self.generation += 1;
        self.status = CaptureStatus::Disabled;
        self.frame = Frame::default();
        if let Some(levels) = &self.bus_levels {
            levels.update(cx, |l, cx| {
                *l = AudioLevels::default();
                cx.notify();
            });
            Bus::set_pulse(cx, 0.0);
        }
        log::info!("{:?} capture stopped", self.source);
        cx.notify();
    }

    fn start_session(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        let ring = SampleRing::new();
        let stop = Arc::new(AtomicBool::new(false));
        let (config_tx, config_rx) = flume::unbounded();
        let (frame_tx, frame_rx) = flume::bounded::<Frame>(4);
        let (status_tx, status_rx) = flume::unbounded::<CaptureStatus>();

        let name = match self.source {
            Source::Output => "vantage-audio-dsp",
            Source::Input => "vantage-mic-dsp",
        };
        if let Err(e) = engine::spawn_analysis_until(
            ring.clone(),
            config_rx,
            self.settings.dsp(),
            frame_tx,
            stop.clone(),
            name,
        ) {
            log::error!("could not start the audio analysis thread: {e}");
        }
        capture::spawn_source(ring.clone(), self.source, self.target().to_string(), status_tx, stop.clone());

        cx.spawn(async move |this, cx| {
            while let Ok(frame) = frame_rx.recv_async().await {
                // Keep only the newest frame if the UI fell behind.
                let frame = frame_rx.try_iter().last().unwrap_or(frame);
                let ok = this.update(cx, |s: &mut AudioStore, cx| {
                    if s.generation == generation {
                        s.apply_frame(frame, cx);
                    }
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            while let Ok(status) = status_rx.recv_async().await {
                let ring = ring.clone();
                let ok = this.update(cx, |s: &mut AudioStore, cx| {
                    if s.generation != generation {
                        return;
                    }
                    s.status = status;
                    if ring.rate() != s.rate {
                        s.rate = ring.rate();
                        s.bar_hz = dsp::bar_frequencies(&s.settings.dsp(), s.rate);
                    }
                    cx.notify();
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();

        self.status = CaptureStatus::Connecting;
        self.session = Some(Session { stop, config_tx });
        log::info!("{:?} capture started", self.source);
        cx.notify();
    }

    fn apply_frame(&mut self, frame: Frame, cx: &mut Context<Self>) {
        if let Some(bus_levels) = &self.bus_levels {
            let levels = if frame.active {
                AudioLevels {
                    bars: frame.bars.clone(),
                    waveform: frame.waveform.clone(),
                    level: frame.level,
                    bass: frame.bass,
                }
            } else {
                AudioLevels::default()
            };
            bus_levels.update(cx, |l, cx| {
                *l = levels;
                cx.notify();
            });
            // The theme decides whether to use it ("React to audio" setting).
            Bus::set_pulse(cx, frame.pulse);
        }
        self.frame = frame;
        cx.notify();
    }

    fn set_settings(&mut self, new: AudioSettings, cx: &mut Context<Self>) {
        if new == self.settings {
            return;
        }
        if new.dsp() != self.settings.dsp() {
            if let Some(session) = &self.session {
                let _ = session.config_tx.send(new.dsp());
            }
            self.bar_hz = dsp::bar_frequencies(&new.dsp(), self.rate);
        }
        let old_target = self.target().to_string();
        self.settings = new;
        if self.session.is_some() && self.target() != old_target {
            // New source node: reconnect (sync_session starts it again).
            self.stop_session(cx);
        }
        cx.notify();
    }

    /// Changes the audio settings, persists them and applies them live to
    /// every audio store (output and microphone).
    pub fn update_settings(cx: &mut App, f: impl FnOnce(&mut AudioSettings)) {
        let Some(handle) = cx.try_global::<AudioHandle>().cloned() else { return };
        let mut s = handle.0.read(cx).settings.clone();
        f(&mut s);
        if cx.try_global::<Settings>().is_some() {
            // Observers of `Settings` (both stores) pick the change up.
            Settings::update(cx, |c| {
                if let Err(e) = c.set_module(AudioSettings::MODULE, &s) {
                    log::warn!("saving audio settings failed: {e}");
                }
            });
        } else {
            handle.0.update(cx, |store, cx| {
                store.set_settings(s, cx);
                store.sync_session(cx);
            });
        }
    }
}

/// True when the microphone panel is shown on the dashboard.
fn mic_panel_visible(cx: &App) -> bool {
    if cx.try_global::<Settings>().is_none() {
        return false;
    }
    let layout = &Settings::get(cx).layout;
    layout.index_of(PANEL_MIC).is_some_and(|ix| layout.panels[ix].visible)
}
