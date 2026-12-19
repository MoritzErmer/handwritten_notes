//! Plays back a lecture recording.

// Imports
use super::wav::AdpcmWavReader;
use anyhow::Context;
use rodio::Source;
use rodio::source::SeekError;
use std::fs::File;
use std::io::BufReader;
use std::sync::Arc;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Plays one recording. While paused no output stream is kept open, only the position.
pub struct RecordingPlayer {
    path: PathBuf,
    duration_ms: u32,
    /// The position while paused.
    paused_ms: u32,
    playing: Option<(rodio::MixerDeviceSink, rodio::Player)>,
}

impl std::fmt::Debug for RecordingPlayer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecordingPlayer")
            .field("path", &self.path)
            .field("duration_ms", &self.duration_ms)
            .field("paused_ms", &self.paused_ms)
            .field("playing", &self.playing.is_some())
            .finish()
    }
}

impl RecordingPlayer {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let decoder = open_decoder(path)?;
        let duration_ms = decoder
            .total_duration()
            .map(|d| d.as_millis() as u32)
            .unwrap_or(0);
        Ok(Self {
            path: path.to_path_buf(),
            duration_ms,
            paused_ms: 0,
            playing: None,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn duration_ms(&self) -> u32 {
        self.duration_ms
    }

    /// Reads the length again, for a file that is still being recorded.
    pub fn refresh_duration(&mut self) {
        if let Ok(decoder) = open_decoder(&self.path)
            && let Some(d) = decoder.total_duration()
        {
            self.duration_ms = d.as_millis() as u32;
        }
    }

    pub fn is_playing(&self) -> bool {
        self.playing.is_some()
    }

    pub fn position_ms(&self) -> u32 {
        match &self.playing {
            Some((_, player)) => player.get_pos().as_millis() as u32,
            None => self.paused_ms,
        }
    }

    /// Whether playback reached the end. Stops the output then.
    pub fn check_finished(&mut self) -> bool {
        let finished = self
            .playing
            .as_ref()
            .is_some_and(|(_, player)| player.empty());
        if finished {
            self.playing = None;
            self.paused_ms = self.duration_ms;
        }
        finished
    }

    pub fn play(&mut self) -> anyhow::Result<()> {
        if self.playing.is_some() {
            return Ok(());
        }
        if self.duration_ms > 0 && self.paused_ms + 200 >= self.duration_ms {
            self.paused_ms = 0;
        }
        let mut sink = rodio::DeviceSinkBuilder::open_default_sink()
            .context("opening audio output failed")?;
        sink.log_on_drop(false);
        let player = rodio::Player::connect_new(sink.mixer());
        player.append(open_decoder(&self.path)?);
        if self.paused_ms > 0 {
            player
                .try_seek(Duration::from_millis(self.paused_ms as u64))
                .map_err(|e| anyhow::anyhow!("seeking failed: {e}"))?;
        }
        player.play();
        self.playing = Some((sink, player));
        Ok(())
    }

    pub fn pause(&mut self) {
        if let Some((_, player)) = self.playing.take() {
            self.paused_ms = player.get_pos().as_millis() as u32;
            player.stop();
        }
    }

    pub fn seek(&mut self, ms: u32) {
        let ms = if self.duration_ms > 0 {
            ms.min(self.duration_ms)
        } else {
            ms
        };
        match &self.playing {
            Some((_, player)) => {
                if let Err(e) = player.try_seek(Duration::from_millis(ms as u64)) {
                    tracing::error!("Seeking recording failed: {e}");
                }
            }
            None => self.paused_ms = ms,
        }
    }
}

fn open_decoder(path: &Path) -> anyhow::Result<AdpcmSource> {
    let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let reader = AdpcmWavReader::new(BufReader::with_capacity(16 * 1024, file))
        .with_context(|| format!("reading {}", path.display()))?;
    Ok(AdpcmSource { reader })
}

/// A recording as rodio source, with exact seeking.
struct AdpcmSource {
    reader: AdpcmWavReader<BufReader<File>>,
}

impl Iterator for AdpcmSource {
    type Item = rodio::Sample;

    fn next(&mut self) -> Option<Self::Item> {
        self.reader
            .next_sample()
            .map(|s| s as rodio::Sample / 32768.0)
    }
}

impl Source for AdpcmSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> rodio::ChannelCount {
        1.try_into().expect("not zero")
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        self.reader
            .sample_rate()
            .try_into()
            .expect("checked when opening")
    }

    fn total_duration(&self) -> Option<Duration> {
        Some(Duration::from_secs_f64(
            self.reader.total_samples() as f64 / self.reader.sample_rate() as f64,
        ))
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let sample = (pos.as_secs_f64() * self.reader.sample_rate() as f64) as u64;
        self.reader
            .seek_sample(sample)
            .map_err(|e| SeekError::Other(Arc::new(e)))
    }
}
