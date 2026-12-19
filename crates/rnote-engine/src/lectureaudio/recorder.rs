//! Records the microphone into an IMA-ADPCM WAV file on a background thread.

// Imports
use super::wav::{AdpcmWavWriter, Downmixer, SAMPLE_RATE};
use anyhow::Context;
use rodio::Source;
use rodio::microphone::MicrophoneBuilder;
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tracing::error;

/// How often the WAV header is rewritten while recording.
const HEADER_UPDATE_INTERVAL: Duration = Duration::from_secs(5);

/// A running microphone recording.
pub struct Recorder {
    path: PathBuf,
    position_ms: Arc<AtomicU32>,
    paused: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    error: Arc<Mutex<Option<String>>>,
    /// Peak level of the last ~100 ms as f32 bits, 0.0 to 1.0.
    level: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recorder")
            .field("path", &self.path)
            .field("position_ms", &self.position_ms)
            .field("paused", &self.paused)
            .finish()
    }
}

impl Recorder {
    /// Opens the default microphone and starts writing to `path`.
    pub fn start(path: &Path) -> anyhow::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating folder {}", parent.display()))?;
        }
        let file = File::create(path).with_context(|| format!("creating {}", path.display()))?;
        let writer = AdpcmWavWriter::new(BufWriter::with_capacity(64 * 1024, file))?;

        let position_ms = Arc::new(AtomicU32::new(0));
        let paused = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let error = Arc::new(Mutex::new(None));
        let level = Arc::new(AtomicU32::new(0));
        let (started_tx, started_rx) = mpsc::channel::<Result<(), String>>();

        let thread = {
            let position_ms = Arc::clone(&position_ms);
            let paused = Arc::clone(&paused);
            let stop = Arc::clone(&stop);
            let shared = Shared {
                position_ms,
                paused,
                stop,
                error: Arc::clone(&error),
                level: Arc::clone(&level),
            };
            std::thread::Builder::new()
                .name("lecture-recorder".into())
                .spawn(move || record_loop(writer, shared, started_tx))?
        };

        match started_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                let _ = thread.join();
                let _ = std::fs::remove_file(path);
                anyhow::bail!("Mikrofon konnte nicht geöffnet werden: {e}");
            }
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                anyhow::bail!("Mikrofon antwortet nicht");
            }
        }

        Ok(Self {
            path: path.to_path_buf(),
            position_ms,
            paused,
            stop,
            error,
            level,
            thread: Some(thread),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The length of the recording so far.
    pub fn position_ms(&self) -> u32 {
        self.position_ms.load(Ordering::Relaxed)
    }

    pub(crate) fn position_handle(&self) -> Arc<AtomicU32> {
        Arc::clone(&self.position_ms)
    }

    /// The peak input level of the last ~100 ms, from 0.0 to 1.0. Also measured while paused.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    /// An error that stopped the recording, e.g. a disconnected microphone.
    pub fn error(&self) -> Option<String> {
        self.error.lock().ok().and_then(|e| e.clone())
    }

    /// Stops the recording and finishes the file. Returns the length in milliseconds.
    pub fn stop(mut self) -> u32 {
        self.stop_inner();
        self.position_ms()
    }

    fn stop_inner(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            error!("Recorder thread panicked");
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop_inner();
    }
}

/// State shared between the recorder and its thread.
struct Shared {
    position_ms: Arc<AtomicU32>,
    paused: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    error: Arc<Mutex<Option<String>>>,
    level: Arc<AtomicU32>,
}

fn record_loop(
    mut writer: AdpcmWavWriter<BufWriter<File>>,
    shared: Shared,
    started_tx: mpsc::Sender<Result<(), String>>,
) {
    let Shared {
        position_ms,
        paused,
        stop,
        error,
        level,
    } = shared;
    let mic = MicrophoneBuilder::new()
        .default_device()
        .and_then(|b| b.default_config())
        .map(|b| {
            b.prefer_channel_counts([1.try_into().expect("not zero")])
                .prefer_sample_rates([
                    SAMPLE_RATE.try_into().expect("not zero"),
                    48_000.try_into().expect("not zero"),
                ])
        })
        .map_err(|e| e.to_string())
        .and_then(|b| b.open_stream().map_err(|e| e.to_string()));
    let mut mic = match mic {
        Ok(mic) => {
            let _ = started_tx.send(Ok(()));
            mic
        }
        Err(e) => {
            let _ = started_tx.send(Err(e));
            return;
        }
    };

    let mut mixer = Downmixer::new(mic.channels().get() as usize, mic.sample_rate().get());
    let mut last_header_update = Instant::now();
    let mut write_error = None;
    let mut last_sample = Instant::now();
    let mut peak = 0.0f32;
    let mut peak_samples = 0usize;
    let peak_window =
        (mic.sample_rate().get() as usize * mic.channels().get() as usize / 10).max(1);

    while !stop.load(Ordering::Relaxed) {
        // Only take what is already there, so `next()` never blocks and stopping stays quick.
        let available = mic.size_hint().0;
        if available == 0 {
            if last_sample.elapsed() > Duration::from_secs(5) {
                write_error = Some("Das Mikrofon liefert keinen Ton mehr".to_string());
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        last_sample = Instant::now();
        let is_paused = paused.load(Ordering::Relaxed);
        for _ in 0..available {
            let Some(sample) = mic.next() else {
                break;
            };
            #[allow(clippy::unnecessary_cast)]
            let sample = sample as f32;
            peak = peak.max(sample.abs());
            peak_samples += 1;
            if peak_samples >= peak_window {
                level.store(peak.min(1.0).to_bits(), Ordering::Relaxed);
                peak = 0.0;
                peak_samples = 0;
            }
            if is_paused {
                continue;
            }
            let mut result = Ok(());
            mixer.push(sample, |s| {
                if result.is_ok() {
                    result = writer.write_sample(s);
                }
            });
            if let Err(e) = result {
                write_error = Some(format!("Schreiben fehlgeschlagen: {e}"));
                break;
            }
        }
        if write_error.is_some() {
            break;
        }
        position_ms.store(
            (writer.samples() * 1000 / SAMPLE_RATE as u64) as u32,
            Ordering::Relaxed,
        );
        if last_header_update.elapsed() >= HEADER_UPDATE_INTERVAL {
            last_header_update = Instant::now();
            if let Err(e) = writer.update_header() {
                error!("Updating recording header failed: {e}");
            }
        }
    }
    drop(mic);

    if let Err(e) = writer.finish() {
        error!("Finishing recording failed: {e}");
        write_error.get_or_insert_with(|| format!("Abschließen fehlgeschlagen: {e}"));
    }
    if let Some(e) = write_error {
        error!("Recording stopped: {e}");
        if let Ok(mut slot) = error.lock() {
            *slot = Some(e);
        }
    }
}
