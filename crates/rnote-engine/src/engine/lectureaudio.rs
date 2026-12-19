//! Engine side of lecture recordings: recording, stamping strokes and playing back.

// Imports
use super::Engine;
use crate::WidgetFlags;
use crate::lectureaudio::{AudioRecording, AudioStamp};
use p2d::bounding_volume::Aabb;

impl Engine {
    /// The lecture recordings of this document.
    pub fn audio_recordings(&self) -> &[AudioRecording] {
        &self.document.audio_recordings
    }

    /// Removes a recording from the document. Strokes keep their stamps, but they lead nowhere.
    pub fn audio_recording_remove(&mut self, id: u32) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();
        #[cfg(feature = "ui")]
        {
            if self
                .lecture_recorder
                .as_ref()
                .is_some_and(|(r, _)| *r == id)
            {
                widget_flags |= self.audio_recording_stop();
            }
            if self.lecture_player.as_ref().is_some_and(|(r, _)| *r == id) {
                self.lecture_player = None;
            }
        }
        let len = self.document.audio_recordings.len();
        self.document.audio_recordings.retain(|r| r.id != id);
        if self.document.audio_recordings.len() != len {
            widget_flags.store_modified = true;
        }
        widget_flags
    }

    /// The point in the recordings at which writing on the given page started.
    ///
    /// Stamps of `prefer` are taken if the page has any, else the earliest stamp of the oldest recording.
    pub fn audio_page_start(&self, page_bounds: Aabb, prefer: Option<u32>) -> Option<AudioStamp> {
        let stamps = self.store.audio_stamps_in_bounds(page_bounds);
        let known = |s: &AudioStamp| {
            self.document
                .audio_recordings
                .iter()
                .any(|r| r.id == s.recording)
        };
        prefer
            .and_then(|id| {
                stamps
                    .iter()
                    .filter(|s| s.recording == id && known(s))
                    .min()
                    .copied()
            })
            .or_else(|| stamps.iter().filter(|s| known(s)).min().copied())
    }

    /// The stroke that was written last up to the given point of a recording, for following the
    /// notes during playback.
    pub fn audio_stroke_at(
        &self,
        recording: u32,
        ms: u32,
    ) -> Option<(crate::store::StrokeKey, Aabb)> {
        self.store.audio_stroke_at(recording, ms)
    }

    /// Whether any stroke on the page was written while recording.
    pub fn audio_page_has_stamps(&self, page_bounds: Aabb) -> bool {
        self.audio_page_start(page_bounds, None).is_some()
    }

    #[cfg_attr(not(feature = "ui"), allow(dead_code))]
    fn audio_next_recording_id(&self) -> u32 {
        self.document
            .audio_recordings
            .iter()
            .map(|r| r.id + 1)
            .max()
            .unwrap_or(1)
    }

    /// Stops recording and playback, e.g. before another document is loaded.
    pub(crate) fn lecture_audio_reset(&mut self) {
        #[cfg(feature = "ui")]
        {
            let _ = self.audio_recording_stop();
            self.lecture_player = None;
        }
    }
}

#[cfg(feature = "ui")]
mod ui {
    use super::*;
    use crate::lectureaudio::{
        AudioClock, PlayerStatus, Recorder, RecordingPlayer, RecordingStatus,
    };
    use std::path::{Path, PathBuf};

    impl Engine {
        /// Starts recording the microphone into `path`. New strokes get stamped from now on.
        pub fn audio_recording_start(&mut self, path: PathBuf) -> anyhow::Result<WidgetFlags> {
            let mut widget_flags = self.audio_recording_stop();
            let recorder = Recorder::start(&path)?;
            let id = self.audio_next_recording_id();
            let started = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            self.document.audio_recordings.push(AudioRecording {
                id,
                file: path.to_string_lossy().into_owned(),
                started,
                duration_ms: 0,
            });
            self.store.audio_clock = Some(AudioClock {
                recording: id,
                position_ms: recorder.position_handle(),
            });
            self.lecture_recorder = Some((id, recorder));
            widget_flags.store_modified = true;
            Ok(widget_flags)
        }

        pub fn audio_recording_set_paused(&mut self, paused: bool) {
            if let Some((_, recorder)) = &self.lecture_recorder {
                recorder.set_paused(paused);
            }
        }

        /// Stops the running recording, if there is one.
        pub fn audio_recording_stop(&mut self) -> WidgetFlags {
            let mut widget_flags = WidgetFlags::default();
            self.store.audio_clock = None;
            if let Some((id, recorder)) = self.lecture_recorder.take() {
                let duration_ms = recorder.stop();
                self.set_recording_duration(id, duration_ms);
                if let Some((player_id, player)) = &mut self.lecture_player
                    && *player_id == id
                {
                    player.refresh_duration();
                }
                widget_flags.store_modified = true;
            }
            widget_flags
        }

        fn set_recording_duration(&mut self, id: u32, duration_ms: u32) {
            if let Some(rec) = self
                .document
                .audio_recordings
                .iter_mut()
                .find(|r| r.id == id)
            {
                rec.duration_ms = duration_ms;
            }
        }

        /// The state of the running recording.
        ///
        /// If the recording broke off (e.g. the microphone was unplugged), it is stopped and the
        /// returned status carries the error once.
        pub fn audio_recording_status(&mut self) -> Option<RecordingStatus> {
            let (id, recorder) = self.lecture_recorder.as_ref()?;
            let id = *id;
            let status = RecordingStatus {
                recording: id,
                position_ms: recorder.position_ms(),
                paused: recorder.is_paused(),
                level: recorder.level(),
                error: recorder.error(),
            };
            self.set_recording_duration(id, status.position_ms);
            if status.error.is_some() {
                let _ = self.audio_recording_stop();
            }
            Some(status)
        }

        /// Opens a recording for playback at the given file. Keeps the player if it is open already.
        pub fn audio_player_open(&mut self, id: u32, path: &Path) -> anyhow::Result<()> {
            if self
                .lecture_player
                .as_ref()
                .is_some_and(|(r, p)| *r == id && p.path() == path)
            {
                return Ok(());
            }
            let player = RecordingPlayer::open(path)?;
            self.lecture_player = Some((id, player));
            Ok(())
        }

        pub fn audio_player_close(&mut self) {
            self.lecture_player = None;
        }

        pub fn audio_player_play(&mut self) -> anyhow::Result<()> {
            let recording_id = self.lecture_recorder.as_ref().map(|(id, _)| *id);
            let Some((id, player)) = &mut self.lecture_player else {
                return Ok(());
            };
            if recording_id == Some(*id) {
                player.refresh_duration();
            }
            player.play()
        }

        pub fn audio_player_pause(&mut self) {
            if let Some((_, player)) = &mut self.lecture_player {
                player.pause();
            }
        }

        pub fn audio_player_seek(&mut self, ms: u32) {
            if let Some((_, player)) = &mut self.lecture_player {
                player.seek(ms);
            }
        }

        pub fn audio_player_status(&mut self) -> Option<PlayerStatus> {
            let (id, player) = self.lecture_player.as_mut()?;
            player.check_finished();
            Some(PlayerStatus {
                recording: *id,
                position_ms: player.position_ms(),
                duration_ms: player.duration_ms(),
                playing: player.is_playing(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lectureaudio::AudioClock;
    use crate::strokes::{ShapeStroke, Stroke};
    use p2d::math::Vector2;
    use rnote_compose::Shape;
    use rnote_compose::shapes::Rectangle;
    use rnote_compose::style::Style;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn insert_rect(engine: &mut Engine, y: f64) {
        let bounds = Aabb::new(Vector2::new(10.0, y), Vector2::new(50.0, y + 20.0));
        let shape = Shape::Rectangle(Rectangle::from_p2d_aabb(bounds));
        engine.store.insert_stroke(
            Stroke::ShapeStroke(ShapeStroke::new(shape, Style::default())),
            None,
        );
    }

    fn page(y: f64) -> Aabb {
        Aabb::new(Vector2::new(0.0, y), Vector2::new(600.0, y + 800.0))
    }

    #[test]
    fn strokes_get_stamped_while_recording() {
        let mut engine = Engine::default();
        insert_rect(&mut engine, 100.0);
        for id in [1, 2] {
            engine.document.audio_recordings.push(AudioRecording {
                id,
                ..Default::default()
            });
        }
        let position = Arc::new(AtomicU32::new(5_000));
        engine.store.audio_clock = Some(AudioClock {
            recording: 1,
            position_ms: Arc::clone(&position),
        });
        insert_rect(&mut engine, 200.0);
        position.store(65_000, Ordering::Relaxed);
        insert_rect(&mut engine, 900.0);
        position.store(70_000, Ordering::Relaxed);
        insert_rect(&mut engine, 300.0);
        engine.store.audio_clock = Some(AudioClock {
            recording: 2,
            position_ms: Arc::new(AtomicU32::new(1_000)),
        });
        insert_rect(&mut engine, 400.0);
        engine.store.audio_clock = None;
        insert_rect(&mut engine, 1000.0);

        let first = engine.audio_page_start(page(0.0), None).unwrap();
        assert_eq!((first.recording, first.ms), (1, 5_000));
        let preferred = engine.audio_page_start(page(0.0), Some(2)).unwrap();
        assert_eq!((preferred.recording, preferred.ms), (2, 1_000));
        let second = engine.audio_page_start(page(800.0), Some(2)).unwrap();
        assert_eq!((second.recording, second.ms), (1, 65_000));
        assert!(engine.audio_page_start(page(1600.0), None).is_none());

        // Following the notes during playback.
        let (_, b) = engine.audio_stroke_at(1, 66_000).unwrap();
        assert!((b.center()[1] - 910.0).abs() < 1.0);
        let (_, b) = engine.audio_stroke_at(1, 80_000).unwrap();
        assert!((b.center()[1] - 310.0).abs() < 1.0);
        assert!(engine.audio_stroke_at(1, 4_000).is_none());

        // Removed recordings are ignored.
        let _ = engine.audio_recording_remove(1);
        assert!(engine.audio_page_start(page(800.0), None).is_none());

        // Stamps survive saving.
        let snapshot = engine.take_snapshot();
        let json = serde_json::to_string(&snapshot).unwrap();
        let loaded: crate::engine::EngineSnapshot = serde_json::from_str(&json).unwrap();
        let mut reloaded = Engine::default();
        reloaded.document = loaded.document.clone();
        let _ = reloaded.store.import_from_snapshot(&loaded);
        assert_eq!(reloaded.audio_recordings().len(), 1);
        let stamp = reloaded.audio_page_start(page(0.0), None).unwrap();
        assert_eq!((stamp.recording, stamp.ms), (2, 1_000));
    }
}
