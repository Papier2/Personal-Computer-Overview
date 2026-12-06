//! PipeWire capture of what the speakers are playing.
//!
//! Opens one input stream with `stream.capture.sink = true`, which makes the
//! session manager (WirePlumber) link it to the *monitor* of the default output
//! device, exactly how CAVA's PipeWire backend works. Everything runs in the
//! user's PipeWire session: no root, no PulseAudio module loading, and the
//! stream follows the default sink when the user switches outputs.
//!
//! The same code also captures the default *input* (microphone) for the
//! `audio.mic` panel: [`Source::Input`] simply leaves `stream.capture.sink`
//! off, so WirePlumber links the stream to the default source. That is a normal
//! user-session recording stream (KDE shows its usual "microphone in use"
//! indicator), needs no root, and runs only while the mic panel is on the
//! dashboard; [`spawn_source`] takes a stop flag for that.
//!
//! The thread reconnects on its own if PipeWire restarts.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::engine::SampleRing;

/// What the capture thread is doing, for the UI.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum CaptureStatus {
    #[default]
    Connecting,
    Capturing {
        rate: u32,
        channels: u32,
    },
    /// Capture switched off in settings.
    Disabled,
    /// Built without the `pipewire` feature, or PipeWire refused us.
    Unavailable(String),
}

impl CaptureStatus {
    pub fn describe(&self) -> String {
        match self {
            CaptureStatus::Connecting => "Connecting to PipeWire…".into(),
            CaptureStatus::Capturing { rate, channels } => {
                format!("{:.1} kHz · {channels} ch", *rate as f32 / 1000.0)
            }
            CaptureStatus::Disabled => "Audio capture is off in settings".into(),
            CaptureStatus::Unavailable(why) => why.clone(),
        }
    }
}

/// What to listen to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Source {
    /// The monitor of the default output: what the speakers play.
    #[default]
    Output,
    /// The default input device (microphone).
    Input,
}

impl Source {
    fn thread_name(self) -> &'static str {
        match self {
            Source::Output => "vantage-audio-pw",
            Source::Input => "vantage-mic-pw",
        }
    }
}

/// Starts the output-monitor capture thread. `target` is an optional node
/// name; empty means the default output's monitor. Runs for the app's life.
pub fn spawn(ring: Arc<SampleRing>, target: String, status: flume::Sender<CaptureStatus>) {
    spawn_source(ring, Source::Output, target, status, Arc::new(AtomicBool::new(false)));
}

/// Starts a capture thread for `source`. `target` is an optional node name
/// (empty = the default device). The thread disconnects from PipeWire and
/// exits within ~200 ms of `stop` becoming true, or when `status`'s receiver
/// is dropped.
#[cfg(feature = "pipewire")]
pub fn spawn_source(
    ring: Arc<SampleRing>,
    source: Source,
    target: String,
    status: flume::Sender<CaptureStatus>,
    stop: Arc<AtomicBool>,
) {
    let spawned = std::thread::Builder::new().name(source.thread_name().into()).spawn(move || {
        pw_impl::init();
        let mut backoff = std::time::Duration::from_secs(1);
        loop {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let _ = status.send(CaptureStatus::Connecting);
            let started = std::time::Instant::now();
            match pw_impl::run(&ring, source, &target, &status, &stop) {
                Ok(()) => log::info!("PipeWire capture stopped; reconnecting"),
                Err(e) => {
                    log::warn!("PipeWire capture failed: {e}");
                    let _ = status.send(CaptureStatus::Unavailable(format!("PipeWire unavailable: {e}")));
                }
            }
            if status.is_disconnected() || stop.load(Ordering::Relaxed) {
                return;
            }
            // Back off when it fails straight away; retry quickly after a long run.
            backoff = if started.elapsed().as_secs() > 30 {
                std::time::Duration::from_secs(1)
            } else {
                (backoff * 2).min(std::time::Duration::from_secs(30))
            };
            // Sleep in short steps so a stop request isn't held up by the backoff.
            let until = std::time::Instant::now() + backoff;
            while std::time::Instant::now() < until && !stop.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    });
    if let Err(e) = spawned {
        log::error!("could not start the audio capture thread: {e}");
    }
}

#[cfg(not(feature = "pipewire"))]
pub fn spawn_source(
    _ring: Arc<SampleRing>,
    _source: Source,
    _target: String,
    status: flume::Sender<CaptureStatus>,
    _stop: Arc<AtomicBool>,
) {
    let _ = status.send(CaptureStatus::Unavailable("Built without PipeWire support".into()));
}

#[cfg(feature = "pipewire")]
mod pw_impl {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use pipewire as pw;
    use pw::properties::properties;
    use pw::spa;
    use spa::param::format::{MediaSubtype, MediaType};
    use spa::param::format_utils;
    use spa::pod::Pod;

    use super::{CaptureStatus, Source};
    use crate::engine::SampleRing;

    pub fn init() {
        pw::init();
    }

    struct State {
        format: spa::param::audio::AudioInfoRaw,
    }

    /// Runs one connection until PipeWire goes away or the stream errors.
    pub fn run(
        ring: &Arc<SampleRing>,
        source: Source,
        target: &str,
        status: &flume::Sender<CaptureStatus>,
        stop: &Arc<AtomicBool>,
    ) -> anyhow::Result<()> {
        let mainloop = pw::main_loop::MainLoopRc::new(None)?;
        let context = pw::context::ContextRc::new(&mainloop, None)?;
        let core = context
            .connect_rc(None)
            .map_err(|e| anyhow::anyhow!("can't reach the PipeWire daemon ({e}). Is pipewire running?"))?;

        let failed: Rc<Cell<Option<String>>> = Rc::default();
        let _core_listener = core
            .add_listener_local()
            .error({
                let mainloop = mainloop.clone();
                let failed = failed.clone();
                move |id, _seq, res, message| {
                    log::warn!("PipeWire core error on {id}: {message} ({res})");
                    if id == pw::core::PW_ID_CORE {
                        failed.set(Some(message.to_string()));
                        mainloop.quit();
                    }
                }
            })
            .register();

        // Quit the loop soon after a stop request (the mic panel was removed).
        let _stop_timer = mainloop.loop_().add_timer({
            let mainloop = mainloop.clone();
            let stop = stop.clone();
            move |_| {
                if stop.load(Ordering::Relaxed) {
                    mainloop.quit();
                }
            }
        });
        _stop_timer.update_timer(Some(Duration::from_millis(200)), Some(Duration::from_millis(200)));

        let (node_name, node_desc) = match source {
            Source::Output => ("vantage-visualizer", "Vantage audio visualizer"),
            Source::Input => ("vantage-mic-visualizer", "Vantage microphone spectrum"),
        };
        let mut props = properties! {
            *pw::keys::MEDIA_TYPE => "Audio",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::APP_NAME => "Vantage",
            *pw::keys::NODE_NAME => node_name,
            *pw::keys::NODE_DESCRIPTION => node_desc,
            // Small buffers: ~10 ms latency keeps the bars in sync with the sound.
            *pw::keys::NODE_LATENCY => "512/48000",
        };
        if source == Source::Output {
            props.insert(*pw::keys::MEDIA_ROLE, "Music");
            // Capture the monitor of the output instead of a microphone.
            props.insert(*pw::keys::STREAM_CAPTURE_SINK, "true");
        }
        if !target.trim().is_empty() {
            // `target.object` (PipeWire >= 0.3.44); the constant is feature-gated in the crate.
            props.insert("target.object", target.trim());
        }

        let stream = pw::stream::StreamBox::new(&core, node_name, props)?;
        let _listener = stream
            .add_local_listener_with_user_data(State { format: Default::default() })
            .state_changed({
                let mainloop = mainloop.clone();
                let failed = failed.clone();
                let status = status.clone();
                move |_, state, old, new| {
                    log::debug!("PipeWire stream {old:?} -> {new:?}");
                    match new {
                        pw::stream::StreamState::Error(e) => {
                            failed.set(Some(e));
                            mainloop.quit();
                        }
                        pw::stream::StreamState::Unconnected => mainloop.quit(),
                        pw::stream::StreamState::Streaming | pw::stream::StreamState::Paused
                            if state.format.rate() > 0 =>
                        {
                            let _ = status.send(CaptureStatus::Capturing {
                                rate: state.format.rate(),
                                channels: state.format.channels(),
                            });
                        }
                        _ => {}
                    }
                }
            })
            .param_changed({
                let status = status.clone();
                let ring = ring.clone();
                move |_, state, id, param| {
                    let Some(param) = param else { return };
                    if id != spa::param::ParamType::Format.as_raw() {
                        return;
                    }
                    let Ok((media_type, media_subtype)) = format_utils::parse_format(param) else { return };
                    if media_type != MediaType::Audio || media_subtype != MediaSubtype::Raw {
                        return;
                    }
                    if state.format.parse(param).is_ok() {
                        ring.set_rate(state.format.rate());
                        log::info!(
                            "capturing {source:?}: {} Hz, {} channels",
                            state.format.rate(),
                            state.format.channels()
                        );
                        let _ = status.send(CaptureStatus::Capturing {
                            rate: state.format.rate(),
                            channels: state.format.channels(),
                        });
                    }
                }
            })
            .process({
                let ring = ring.clone();
                move |stream, state| {
                    let Some(mut buffer) = stream.dequeue_buffer() else { return };
                    let channels = state.format.channels() as usize;
                    if channels == 0 {
                        return;
                    }
                    let Some(data) = buffer.datas_mut().first_mut() else { return };
                    let offset = data.chunk().offset() as usize;
                    let size = data.chunk().size() as usize;
                    if let Some(bytes) = data.data() {
                        let end = (offset + size).min(bytes.len());
                        let bytes = &bytes[offset.min(end)..end];
                        ring.push_interleaved(
                            bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
                            channels,
                        );
                    }
                }
            })
            .register()?;

        // Ask for 32-bit float; leave rate and channels to the graph so no
        // resampling happens in our stream.
        let mut info = spa::param::audio::AudioInfoRaw::new();
        info.set_format(spa::param::audio::AudioFormat::F32LE);
        let obj = spa::pod::Object {
            type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
            id: spa::param::ParamType::EnumFormat.as_raw(),
            properties: info.into(),
        };
        let values: Vec<u8> = spa::pod::serialize::PodSerializer::serialize(
            std::io::Cursor::new(Vec::new()),
            &spa::pod::Value::Object(obj),
        )
        .map_err(|e| anyhow::anyhow!("format pod: {e:?}"))?
        .0
        .into_inner();
        let pod = Pod::from_bytes(&values).ok_or_else(|| anyhow::anyhow!("invalid format pod"))?;
        stream.connect(
            spa::utils::Direction::Input,
            None,
            pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
            &mut [pod],
        )?;

        mainloop.run();
        if stop.load(Ordering::Relaxed) {
            let _ = stream.disconnect();
        }
        match failed.take() {
            Some(e) => Err(anyhow::anyhow!(e)),
            None => Ok(()),
        }
    }
}
