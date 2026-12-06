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
//! Panels: `audio.spectrum` (bars), `audio.wave` (oscilloscope) and
//! `audio.compact` (small, control-less, meant for the mini-player). Other
//! crates can embed the compact one without depending on this crate:
//! `PanelRegistry::get(cx, "audio.compact").map(|p| (p.build)(window, cx))`.

pub mod capture;
pub mod dsp;
pub mod engine;
pub mod settings;
pub mod view;

use gpui::{App, AppContext as _, Context, Entity, Global};
use vantage_core::bus::AudioLevels;
use vantage_ui::bus::Bus;
use vantage_ui::{Icon, PanelDescriptor, PanelRegistry, Settings};

pub use capture::CaptureStatus;
pub use settings::{AudioSettings, Gradient, Style};
pub use view::VisualizerView;

use crate::dsp::{DspConfig, Frame};
use crate::engine::SampleRing;

/// Panel ids. Persisted in layouts: never rename.
pub const PANEL_SPECTRUM: &str = "audio.spectrum";
pub const PANEL_WAVE: &str = "audio.wave";
pub const PANEL_COMPACT: &str = "audio.compact";

pub fn init(cx: &mut App) {
    let store = AudioStore::start(cx);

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
    let s = store;
    PanelRegistry::register(
        cx,
        PanelDescriptor::new(PANEL_COMPACT, "Mini visualizer", Icon::Wave, (1, 1), move |_, cx| {
            let s = s.clone();
            cx.new(|cx| VisualizerView::new(s, PANEL_COMPACT, Some(Style::Mirrored), true, cx)).into()
        }),
    );
}

/// Live visualiser state shared by every visualiser view.
pub struct AudioStore {
    pub frame: Frame,
    pub status: CaptureStatus,
    pub settings: AudioSettings,
    /// Centre frequency of each bar at the current sample rate.
    pub bar_hz: Vec<f32>,
    rate: u32,
    config_tx: flume::Sender<DspConfig>,
    bus_levels: Entity<AudioLevels>,
}

#[derive(Clone)]
pub struct AudioHandle(pub Entity<AudioStore>);
impl Global for AudioHandle {}

impl AudioStore {
    pub fn start(cx: &mut App) -> Entity<Self> {
        let settings: AudioSettings = cx
            .try_global::<Settings>()
            .map(|_| Settings::get(cx).module(AudioSettings::MODULE))
            .unwrap_or_default();
        let bus_levels = Bus::audio(cx);

        let store = cx.new(|cx: &mut Context<Self>| {
            let ring = SampleRing::new();
            let (config_tx, config_rx) = flume::unbounded();
            let (frame_tx, frame_rx) = flume::bounded::<Frame>(4);
            let (status_tx, status_rx) = flume::unbounded::<CaptureStatus>();

            if settings.enabled {
                if let Err(e) = engine::spawn_analysis(ring.clone(), config_rx, settings.dsp(), frame_tx) {
                    log::error!("could not start the audio analysis thread: {e}");
                }
                capture::spawn(ring.clone(), settings.target.clone(), status_tx);
            } else {
                let _ = status_tx.send(CaptureStatus::Disabled);
            }

            cx.spawn(async move |this, cx| {
                while let Ok(frame) = frame_rx.recv_async().await {
                    // Keep only the newest frame if the UI fell behind.
                    let frame = frame_rx.try_iter().last().unwrap_or(frame);
                    if this.update(cx, |s: &mut AudioStore, cx| s.apply_frame(frame, cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
            cx.spawn(async move |this, cx| {
                while let Ok(status) = status_rx.recv_async().await {
                    let ring = ring.clone();
                    let ok = this.update(cx, |s: &mut AudioStore, cx| {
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

            let rate = 48_000;
            Self {
                frame: Frame::default(),
                status: CaptureStatus::Connecting,
                bar_hz: dsp::bar_frequencies(&settings.dsp(), rate),
                settings,
                rate,
                config_tx,
                bus_levels: bus_levels.clone(),
            }
        });

        // Pick up edits made elsewhere (e.g. a settings screen) to `[modules.audio]`.
        cx.observe_global::<Settings>({
            let store = store.downgrade();
            move |cx| {
                let new: AudioSettings = Settings::get(cx).module(AudioSettings::MODULE);
                if let Some(store) = store.upgrade() {
                    store.update(cx, |s, cx| s.set_settings(new, cx));
                }
            }
        })
        .detach();

        cx.set_global(AudioHandle(store.clone()));
        store
    }

    fn apply_frame(&mut self, frame: Frame, cx: &mut Context<Self>) {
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
        self.bus_levels.update(cx, |l, cx| {
            *l = levels;
            cx.notify();
        });
        // The theme decides whether to use it ("React to audio" setting).
        Bus::set_pulse(cx, frame.pulse);
        self.frame = frame;
        cx.notify();
    }

    fn set_settings(&mut self, new: AudioSettings, cx: &mut Context<Self>) {
        if new == self.settings {
            return;
        }
        if new.dsp() != self.settings.dsp() {
            let _ = self.config_tx.send(new.dsp());
            self.bar_hz = dsp::bar_frequencies(&new.dsp(), self.rate);
        }
        if new.enabled != self.settings.enabled || new.target != self.settings.target {
            log::info!("audio capture source/enable change takes effect after restart");
        }
        self.settings = new;
        cx.notify();
    }

    /// Changes the audio settings, persists them and applies them live.
    pub fn update_settings(cx: &mut App, f: impl FnOnce(&mut AudioSettings)) {
        let Some(handle) = cx.try_global::<AudioHandle>().cloned() else { return };
        let mut s = handle.0.read(cx).settings.clone();
        f(&mut s);
        if cx.try_global::<Settings>().is_some() {
            Settings::update(cx, |c| {
                if let Err(e) = c.set_module(AudioSettings::MODULE, &s) {
                    log::warn!("saving audio settings failed: {e}");
                }
            });
        }
        handle.0.update(cx, |store, cx| store.set_settings(s, cx));
    }
}
