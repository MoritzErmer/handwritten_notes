// Imports
use super::{StrokeKey, StrokeStore};
use crate::lectureaudio::AudioStamp;
use p2d::bounding_volume::Aabb;
use rayon::slice::ParallelSliceMut;
use rnote_compose::shapes::Shapeable;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq)]
#[serde(rename = "stroke_layer")]
pub enum StrokeLayer {
    #[serde(rename = "user_layer", alias = "UserLayer")]
    UserLayer(u32),
    #[serde(rename = "highlighter", alias = "Highlighter")]
    Highlighter,
    #[serde(rename = "image", alias = "Image")]
    Image,
    #[serde(rename = "document", alias = "Document")]
    Document,
}

impl Default for StrokeLayer {
    fn default() -> Self {
        Self::UserLayer(0)
    }
}

impl PartialEq for StrokeLayer {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::UserLayer(l0), Self::UserLayer(r0)) => l0 == r0,
            _ => core::mem::discriminant(self) == core::mem::discriminant(other),
        }
    }
}

impl PartialOrd for StrokeLayer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for StrokeLayer {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let key = |layer: &StrokeLayer| match layer {
            StrokeLayer::Document => (0_u8, 0_u32),
            StrokeLayer::Image => (1_u8, 0_u32),
            StrokeLayer::UserLayer(layer_no) => (2_u8, *layer_no),
            StrokeLayer::Highlighter => (3_u8, 0_u32),
        };

        key(self).cmp(&key(other))
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(default, rename = "chrono_component")]
pub struct ChronoComponent {
    #[serde(rename = "t")]
    t: u32,
    #[serde(rename = "layer")]
    pub layer: StrokeLayer,
    /// Where in a lecture recording the stroke was written.
    #[serde(rename = "audio", skip_serializing_if = "Option::is_none")]
    pub audio: Option<AudioStamp>,
}

impl Default for ChronoComponent {
    fn default() -> Self {
        Self {
            t: 0,
            layer: StrokeLayer::default(),
            audio: None,
        }
    }
}

impl ChronoComponent {
    pub(crate) fn new(t: u32, layer: StrokeLayer) -> Self {
        Self {
            t,
            layer,
            audio: None,
        }
    }

    pub(crate) fn with_audio(mut self, audio: Option<AudioStamp>) -> Self {
        self.audio = audio;
        self
    }
}

/// Systems that are related to their chronological ordering.
impl StrokeStore {
    pub(crate) fn update_chrono_to_last(&mut self, key: StrokeKey) {
        if let Some(chrono_comp) = Arc::make_mut(&mut self.chrono_components).get_mut(key) {
            self.chrono_counter += 1;
            Arc::make_mut(chrono_comp).t = self.chrono_counter;
        }
    }

    /// Returns the keys in chronological order, as in first: gets drawn first, last: gets drawn last.
    pub(crate) fn keys_sorted_chrono(&self) -> Vec<StrokeKey> {
        let mut keys = self.stroke_components.keys().collect::<Vec<StrokeKey>>();
        self.sort_keys_chrono(&mut keys);
        keys
    }

    pub(crate) fn keys_sorted_chrono_intersecting_bounds(&self, bounds: Aabb) -> Vec<StrokeKey> {
        let mut keys = self.key_tree.keys_intersecting_bounds(bounds);
        self.sort_keys_chrono(&mut keys);
        keys
    }

    pub(crate) fn keys_sorted_chrono_in_bounds(&self, bounds: Aabb) -> Vec<StrokeKey> {
        let mut keys = self.key_tree.keys_in_bounds(bounds);
        self.sort_keys_chrono(&mut keys);
        keys
    }

    /// The lecture audio stamps of the strokes whose center lies inside the bounds.
    pub(crate) fn audio_stamps_in_bounds(&self, bounds: Aabb) -> Vec<AudioStamp> {
        self.key_tree
            .keys_intersecting_bounds(bounds)
            .into_iter()
            .filter(|&key| {
                !self.trash_components.get(key).is_some_and(|t| t.trashed)
                    && self
                        .stroke_components
                        .get(key)
                        .is_some_and(|stroke| bounds.contains_local_point(stroke.bounds().center()))
            })
            .filter_map(|key| self.chrono_components.get(key).and_then(|c| c.audio))
            .collect()
    }

    /// The stroke of the recording that was started last at or before `ms`.
    pub(crate) fn audio_stroke_at(&self, recording: u32, ms: u32) -> Option<(StrokeKey, Aabb)> {
        self.chrono_components
            .iter()
            .filter_map(|(key, chrono)| {
                let audio = chrono.audio?;
                (audio.recording == recording && audio.ms <= ms).then_some((key, audio.ms))
            })
            .filter(|(key, _)| !self.trash_components.get(*key).is_some_and(|t| t.trashed))
            .max_by_key(|(_, ms)| *ms)
            .and_then(|(key, _)| Some((key, self.stroke_components.get(key)?.bounds())))
    }

    pub(super) fn sort_keys_chrono(&self, keys: &mut [StrokeKey]) {
        let chrono_components = &self.chrono_components;
        keys.par_sort_unstable_by(|&first, &second| {
            if let Some(first_chrono) = chrono_components.get(first)
                && let Some(second_chrono) = chrono_components.get(second)
            {
                let layer_order = first_chrono.layer.cmp(&second_chrono.layer);

                if layer_order != std::cmp::Ordering::Equal {
                    layer_order
                } else {
                    first_chrono.t.cmp(&second_chrono.t)
                }
            } else {
                std::cmp::Ordering::Equal
            }
        });
    }
}
