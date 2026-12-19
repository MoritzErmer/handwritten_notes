//! Lecture recordings: the microphone is recorded while writing, and every stroke remembers
//! at which point of which recording it was written.

#[cfg(feature = "ui")]
mod player;
#[cfg(feature = "ui")]
mod recorder;
pub mod wav;

#[cfg(feature = "ui")]
pub use player::RecordingPlayer;
#[cfg(feature = "ui")]
pub use recorder::Recorder;

// Imports
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// The point of a recording at which a stroke was written.
#[derive(
    Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash, Default,
)]
#[serde(rename = "audio_stamp")]
pub struct AudioStamp {
    /// The id of the [AudioRecording].
    #[serde(rename = "rec")]
    pub recording: u32,
    /// Milliseconds since the start of the recording.
    #[serde(rename = "ms")]
    pub ms: u32,
}

/// A recording that belongs to a document. The audio itself is kept in a separate file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default, rename = "audio_recording")]
pub struct AudioRecording {
    #[serde(rename = "id")]
    pub id: u32,
    /// The absolute path of the audio file when it was recorded.
    #[serde(rename = "file")]
    pub file: String,
    /// When the recording was started, in seconds since the unix epoch.
    #[serde(rename = "started")]
    pub started: i64,
    /// The length of the recording in milliseconds.
    #[serde(rename = "duration_ms")]
    pub duration_ms: u32,
}

impl AudioRecording {
    /// Only the file name of the audio file.
    pub fn file_name(&self) -> String {
        std::path::Path::new(&self.file)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// While recording, the store stamps every new stroke with the current position.
#[derive(Debug, Clone)]
pub(crate) struct AudioClock {
    pub(crate) recording: u32,
    pub(crate) position_ms: Arc<AtomicU32>,
}

impl AudioClock {
    pub(crate) fn stamp(&self) -> AudioStamp {
        AudioStamp {
            recording: self.recording,
            ms: self.position_ms.load(Ordering::Relaxed),
        }
    }
}

/// The state of a running recording, for the UI.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingStatus {
    pub recording: u32,
    pub position_ms: u32,
    pub paused: bool,
    /// Peak input level of the last ~100 ms, 0.0 to 1.0.
    pub level: f32,
    /// Set when the recording stopped by itself, e.g. because the microphone was disconnected.
    pub error: Option<String>,
}

/// The state of the player, for the UI.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerStatus {
    pub recording: u32,
    pub position_ms: u32,
    pub duration_ms: u32,
    pub playing: bool,
}

/// Formats milliseconds as `m:ss` or `h:mm:ss`.
pub fn format_ms(ms: u32) -> String {
    let secs = ms / 1000;
    let (h, m, s) = (secs / 3600, (secs / 60) % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(all(test, feature = "ui"))]
mod device_tests {
    use super::{Recorder, RecordingPlayer};
    use std::time::Duration;

    /// Needs a microphone, run by hand: `cargo test -p rnote-engine --features ui -- --ignored microphone`.
    #[test]
    #[ignore]
    fn microphone_records_and_plays() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mic.wav");
        let recorder = Recorder::start(&path).expect("opening microphone");
        std::thread::sleep(Duration::from_millis(2500));
        assert!(recorder.error().is_none(), "{:?}", recorder.error());
        let ms = recorder.stop();
        assert!(ms > 2000, "recorded only {ms} ms");
        let mut player = RecordingPlayer::open(&path).unwrap();
        assert!(player.duration_ms() > 2000);
        player.seek(1000);
        player.play().expect("opening audio output");
        std::thread::sleep(Duration::from_millis(500));
        assert!(player.position_ms() >= 1000, "{}", player.position_ms());
        player.pause();
    }
}
