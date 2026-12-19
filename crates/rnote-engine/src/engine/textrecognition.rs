//! What the handwriting recognition and the search need from the document.
//!
//! The recognition itself lives in the UI (it uses the handwriting recognizer of the operating system). The engine
//! hands out the handwriting grouped by page, the typed text, and replaces handwriting with recognized text. It
//! also keeps the search hits that are highlighted on the canvas.

// Imports
use super::Engine;
use crate::WidgetFlags;
use crate::store::StrokeKey;
use crate::strokes::{Stroke, TextStroke};
use p2d::bounding_volume::Aabb;
use p2d::math::Vector2;
use rnote_compose::shapes::Shapeable;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::Instant;

/// A handwritten stroke, as the recognition needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct HandwritingStroke {
    /// The points in document coordinates with their pressure: (x, y, pressure).
    pub points: Vec<(f64, f64, f64)>,
}

/// The handwriting on one page of the document.
#[derive(Debug, Clone, PartialEq)]
pub struct HandwritingRegion {
    /// The index of the page in [Engine::doc_page_list].
    pub page: usize,
    /// The bounds of the page.
    pub page_bounds: Aabb,
    pub strokes: Vec<HandwritingStroke>,
    /// Changes whenever the handwriting on the page changes, to find out what needs to be recognized again.
    pub fingerprint: u64,
}

/// Typed text in the document, for the search.
#[derive(Debug, Clone, PartialEq)]
pub struct TypedText {
    pub page: usize,
    pub text: String,
    pub bounds: Aabb,
}

/// Search hits highlighted on the canvas.
#[derive(Debug, Clone, Default)]
pub struct SearchHighlights {
    pub hits: Vec<Aabb>,
    /// The hit that was jumped to, drawn stronger.
    pub current: Option<usize>,
}

fn is_handwriting(engine: &Engine, key: StrokeKey) -> bool {
    let Some(Stroke::BrushStroke(_)) = engine.store.get_stroke_ref(key) else {
        return false;
    };
    // Highlighter strokes mark text, they are not writing.
    !engine.store.is_highlighter(key)
}

fn handwriting_stroke(stroke: &Stroke) -> Option<HandwritingStroke> {
    let Stroke::BrushStroke(brushstroke) = stroke else {
        return None;
    };
    let points = brushstroke
        .path
        .clone()
        .into_elements()
        .into_iter()
        .map(|el| (el.pos[0], el.pos[1], el.pressure))
        .collect();
    Some(HandwritingStroke { points })
}

/// The index of the page a position belongs to: the page containing it, else the closest one.
fn page_index_for(pages: &[Aabb], pos: Vector2) -> usize {
    let distance = |b: &Aabb| {
        let dx = (b.mins[0] - pos[0]).max(pos[0] - b.maxs[0]).max(0.0);
        let dy = (b.mins[1] - pos[1]).max(pos[1] - b.maxs[1]).max(0.0);
        dx * dx + dy * dy
    };
    pages
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| distance(a).total_cmp(&distance(b)))
        .map(|(i, _)| i)
        .unwrap_or(0)
}

impl Engine {
    fn page_bounds_list(&self) -> Vec<Aabb> {
        let pages: Vec<Aabb> = self.doc_page_list().into_iter().map(|p| p.bounds).collect();
        if pages.is_empty() {
            vec![self.document.bounds()]
        } else {
            pages
        }
    }

    /// The handwriting of the document, grouped by page. Pages without handwriting are left out.
    pub fn handwriting_regions(&self) -> Vec<HandwritingRegion> {
        let pages = self.page_bounds_list();
        let mut regions: Vec<Option<HandwritingRegion>> = vec![None; pages.len()];
        let mut hashers: Vec<DefaultHasher> = vec![DefaultHasher::new(); pages.len()];
        for key in self.store.stroke_keys_as_rendered() {
            if !is_handwriting(self, key) {
                continue;
            }
            let Some(stroke) = self.store.get_stroke_ref(key) else {
                continue;
            };
            let Some(ink) = handwriting_stroke(stroke) else {
                continue;
            };
            let bounds = stroke.bounds();
            let page = page_index_for(&pages, bounds.center());
            let hasher = &mut hashers[page];
            key.hash(hasher);
            for v in [
                bounds.mins[0],
                bounds.mins[1],
                bounds.maxs[0],
                bounds.maxs[1],
            ] {
                v.to_bits().hash(hasher);
            }
            ink.points.len().hash(hasher);
            regions[page]
                .get_or_insert_with(|| HandwritingRegion {
                    page,
                    page_bounds: pages[page],
                    strokes: vec![],
                    fingerprint: 0,
                })
                .strokes
                .push(ink);
        }
        regions
            .into_iter()
            .zip(hashers)
            .filter_map(|(region, hasher)| {
                region.map(|mut region| {
                    let mut hasher = hasher;
                    for v in [
                        region.page_bounds.mins[0],
                        region.page_bounds.mins[1],
                        region.page_bounds.maxs[0],
                        region.page_bounds.maxs[1],
                    ] {
                        v.to_bits().hash(&mut hasher);
                    }
                    region.fingerprint = hasher.finish();
                    region
                })
            })
            .collect()
    }

    /// The typed text of the document (text fields), for the search.
    pub fn typed_texts(&self) -> Vec<TypedText> {
        let pages = self.page_bounds_list();
        self.store
            .stroke_keys_as_rendered()
            .into_iter()
            .filter_map(|key| match self.store.get_stroke_ref(key) {
                Some(Stroke::TextStroke(textstroke)) if !textstroke.text.trim().is_empty() => {
                    let bounds = textstroke.bounds();
                    Some(TypedText {
                        page: page_index_for(&pages, bounds.center()),
                        text: textstroke.text.clone(),
                        bounds,
                    })
                }
                _ => None,
            })
            .collect()
    }

    /// The handwriting in the selection, and the bounds of it.
    pub fn selection_handwriting(&self) -> Option<(Vec<HandwritingStroke>, Aabb)> {
        let keys: Vec<StrokeKey> = self
            .store
            .selection_keys_as_rendered()
            .into_iter()
            .filter(|&key| is_handwriting(self, key))
            .collect();
        let bounds = self.store.bounds_for_strokes(&keys)?;
        let strokes = keys
            .iter()
            .filter_map(|&key| handwriting_stroke(self.store.get_stroke_ref(key)?))
            .collect::<Vec<_>>();
        if strokes.is_empty() {
            return None;
        }
        Some((strokes, bounds))
    }

    /// Replace the handwriting in the selection with a text field holding the recognized text.
    ///
    /// The text field starts where the handwriting started, in the color of the handwriting and about its size.
    /// `line_height` is the height of a written line, it sets the font size. Can be undone.
    pub fn replace_selection_handwriting_with_text(
        &mut self,
        text: String,
        line_height: Option<f64>,
    ) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();
        let keys: Vec<StrokeKey> = self
            .store
            .selection_keys_as_rendered()
            .into_iter()
            .filter(|&key| is_handwriting(self, key))
            .collect();
        let Some(bounds) = self.store.bounds_for_strokes(&keys) else {
            return widget_flags;
        };
        if text.trim().is_empty() {
            return widget_flags;
        }
        let color = keys
            .iter()
            .find_map(|&key| match self.store.get_stroke_ref(key) {
                Some(Stroke::BrushStroke(brushstroke)) => brushstroke.style.stroke_color(),
                _ => None,
            });

        let mut text_style = self
            .config
            .read()
            .pens_config
            .typewriter_config
            .text_style
            .clone();
        text_style.ranged_text_attributes.clear();
        text_style.markdown = false;
        if let Some(color) = color {
            text_style.color = color;
        }
        if let Some(line_height) = line_height.filter(|h| h.is_finite() && *h > 0.0) {
            // The written letters are taller than the same text typed in this font size.
            text_style.font_size = (line_height * 0.75).clamp(8.0, 200.0).round();
        }
        let width = bounds.extents()[0].max(text_style.font_size * 4.0);
        text_style.set_max_width(Some(width));

        self.store.set_selected_keys(&keys, false);
        self.store.set_trashed_keys(&keys, true);
        let textstroke = TextStroke::new(text, bounds.mins, text_style);
        let key = self
            .store
            .insert_stroke(Stroke::TextStroke(textstroke), None);
        self.store.regenerate_rendering_for_stroke(
            key,
            self.camera.viewport(),
            self.camera.image_scale(),
        );

        widget_flags |= self.current_pen_update_state()
            | self.doc_resize_autoexpand()
            | self.record(Instant::now())
            | self.update_rendering_current_viewport();
        widget_flags.store_modified = true;
        widget_flags.redraw = true;
        widget_flags
    }

    /// Highlight these search hits on the canvas. An empty list removes the highlights.
    pub fn set_search_highlights(
        &mut self,
        hits: Vec<Aabb>,
        current: Option<usize>,
    ) -> WidgetFlags {
        let current = current.filter(|&i| i < hits.len());
        self.search_highlights = SearchHighlights { hits, current };
        let mut widget_flags = WidgetFlags::default();
        widget_flags.redraw = true;
        widget_flags
    }

    pub fn search_highlights(&self) -> &SearchHighlights {
        &self.search_highlights
    }

    /// Move the view so that the area is visible, a bit below the top edge of the view.
    pub fn scroll_to_show(&mut self, area: Aabb) -> WidgetFlags {
        let viewport = self.camera.viewport();
        let margin_y = viewport.extents()[1] * 0.25;
        let margin_x = viewport.extents()[0] * 0.1;
        let x = if area.mins[0] >= viewport.mins[0] && area.maxs[0] <= viewport.maxs[0] {
            viewport.mins[0]
        } else {
            area.mins[0] - margin_x
        };
        let y = area.mins[1] - margin_y;
        self.scroll_to_doc_pos(Vector2::new(x.max(0.0), y.max(0.0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_index_prefers_containing_page() {
        let pages = vec![
            Aabb::new(Vector2::new(0.0, 0.0), Vector2::new(100.0, 100.0)),
            Aabb::new(Vector2::new(0.0, 110.0), Vector2::new(100.0, 210.0)),
        ];
        assert_eq!(page_index_for(&pages, Vector2::new(50.0, 50.0)), 0);
        assert_eq!(page_index_for(&pages, Vector2::new(50.0, 150.0)), 1);
        // in the gap, closer to the second page
        assert_eq!(page_index_for(&pages, Vector2::new(50.0, 108.0)), 1);
        // beyond the last page
        assert_eq!(page_index_for(&pages, Vector2::new(50.0, 500.0)), 1);
    }
}
