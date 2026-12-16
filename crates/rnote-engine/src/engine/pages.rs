//! Pages of a document, for the page overview: rotating and reordering them.
//!
//! When the document contains imported PDF pages, these are the pages. Everything that lies on a PDF page
//! (handwriting, text, shapes) belongs to it and moves with it when the pages are reordered. When a PDF page is
//! rotated, only the PDF content turns, the handwriting stays where it is.
//!
//! Without PDF pages, the pages are the format pages of the document.

// Imports
use super::{Engine, StrokeContent};
use crate::WidgetFlags;
use crate::store::StrokeKey;
use crate::strokes::Stroke;
use p2d::bounding_volume::Aabb;
use p2d::math::Vector2;
use rnote_compose::Transformable;
use rnote_compose::shapes::Shapeable;
use std::collections::HashSet;
use std::time::Instant;

/// A page of the document as shown in the page overview.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DocPage {
    /// The bounds of the page in document coordinates.
    pub bounds: Aabb,
    /// Whether this is an imported PDF page. Only those can be rotated.
    pub is_pdf: bool,
}

/// Whether a stroke is an imported PDF page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PageKind {
    /// Marked as PDF page on import.
    Pdf,
    /// A large image from a document saved before PDF pages were marked. Probably a PDF page.
    Legacy,
}

/// Images at least this wide (relative to the format width) count as PDF pages in older documents.
const LEGACY_PAGE_MIN_WIDTH_FACTOR: f64 = 0.6;

pub(crate) fn page_kind(stroke: &Stroke, format_width: f64) -> Option<PageKind> {
    let (flagged, erasable) = match stroke {
        Stroke::VectorImage(image) => (image.pdf_page, image.erasable),
        Stroke::BitmapImage(image) => (image.pdf_page, false),
        _ => return None,
    };
    if flagged {
        Some(PageKind::Pdf)
    } else if !erasable
        && stroke.bounds().extents()[0] >= format_width * LEGACY_PAGE_MIN_WIDTH_FACTOR
    {
        Some(PageKind::Legacy)
    } else {
        None
    }
}

/// The PDF pages and what lies on them.
struct PdfSlots {
    /// The page strokes with their bounds, sorted from top to bottom.
    pages: Vec<(StrokeKey, Aabb)>,
    /// The strokes lying on each page.
    members: Vec<Vec<StrokeKey>>,
    /// Strokes below the last page.
    trailing: Vec<StrokeKey>,
    /// The space after the page at each position.
    gaps: Vec<f64>,
    /// The distance between page tops, if the pages start at a fixed distance (one PDF page per document page).
    stride: Option<f64>,
}

/// The new tops of the slots, indexed by slot, when laying them out in the given order.
fn layout_tops(
    first_top: f64,
    heights: &[f64],
    gaps: &[f64],
    stride: Option<f64>,
    order: &[usize],
) -> Vec<f64> {
    let mut tops = vec![first_top; heights.len()];
    let fits_stride = stride.filter(|stride| heights.iter().all(|h| *h <= *stride + 0.5));
    let mut y = first_top;
    for (pos, &slot) in order.iter().enumerate() {
        tops[slot] = match fits_stride {
            Some(stride) => first_top + pos as f64 * stride,
            None => y,
        };
        y = tops[slot] + heights[slot] + gaps.get(pos).copied().unwrap_or(0.0);
    }
    tops
}

/// Moves the item at `from` to `to`, shifting the items in between.
fn moved_order(n: usize, from: usize, to: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..n).collect();
    let item = order.remove(from);
    order.insert(to, item);
    order
}

impl Engine {
    /// The PDF page strokes with their bounds, sorted from top to bottom.
    fn pdf_page_strokes(&self) -> Vec<(StrokeKey, Aabb)> {
        let format_width = self.document.config.format.width();
        let mut flagged = vec![];
        let mut legacy = vec![];
        for key in self.store.stroke_keys_unordered() {
            let Some(stroke) = self.store.get_stroke_ref(key) else {
                continue;
            };
            match page_kind(stroke, format_width) {
                Some(PageKind::Pdf) => flagged.push((key, stroke.bounds())),
                Some(PageKind::Legacy) => legacy.push((key, stroke.bounds())),
                None => {}
            }
        }
        // Older documents don't mark their PDF pages. A single large image is more likely a picture.
        let mut pages = if !flagged.is_empty() {
            flagged
        } else if legacy.len() >= 2 {
            legacy
        } else {
            vec![]
        };
        pages.sort_by(|a, b| {
            a.1.mins[1]
                .total_cmp(&b.1.mins[1])
                .then(a.1.mins[0].total_cmp(&b.1.mins[0]))
        });
        pages
    }

    fn pdf_slots(&self) -> Option<PdfSlots> {
        let pages = self.pdf_page_strokes();
        let n = pages.len();
        if n == 0 {
            return None;
        }
        let gaps: Vec<f64> = (0..n)
            .map(|i| match pages.get(i + 1) {
                Some(next) => next.1.mins[1] - pages[i].1.maxs[1],
                None => 0.0,
            })
            .collect();
        let mean_gap = if n > 1 {
            (gaps[..n - 1].iter().sum::<f64>() / (n - 1) as f64).max(0.0)
        } else {
            0.0
        };
        let format_height = self.document.config.format.height();
        let stride = (n > 1
            && format_height > 0.0
            && pages
                .windows(2)
                .all(|w| ((w[1].1.mins[1] - w[0].1.mins[1]) - format_height).abs() < 1.0))
        .then_some(format_height);

        let page_keys: HashSet<StrokeKey> = pages.iter().map(|(key, _)| *key).collect();
        let first_top = pages[0].1.mins[1];
        let last_end = pages[n - 1].1.maxs[1]
            + stride
                .map(|s| s - pages[n - 1].1.extents()[1])
                .unwrap_or(mean_gap)
                .max(0.0);
        let mut members = vec![vec![]; n];
        let mut trailing = vec![];
        for key in self.store.stroke_keys_unordered() {
            if page_keys.contains(&key) {
                continue;
            }
            let Some(stroke) = self.store.get_stroke_ref(key) else {
                continue;
            };
            let center_y = stroke.bounds().center()[1];
            if center_y < first_top {
                continue;
            }
            if center_y >= last_end {
                trailing.push(key);
                continue;
            }
            let slot = pages
                .iter()
                .rposition(|(_, bounds)| bounds.mins[1] <= center_y)
                .unwrap_or(0);
            members[slot].push(key);
        }

        Some(PdfSlots {
            pages,
            members,
            trailing,
            gaps,
            stride,
        })
    }

    /// The pages of the document for the page overview, in reading order.
    ///
    /// These are the imported PDF pages if there are any, else the format pages of the document.
    pub fn doc_page_list(&self) -> Vec<DocPage> {
        let pdf_pages = self.pdf_page_strokes();
        if pdf_pages.is_empty() {
            self.doc_pages_bounds()
                .into_iter()
                .map(|bounds| DocPage {
                    bounds,
                    is_pdf: false,
                })
                .collect()
        } else {
            pdf_pages
                .into_iter()
                .map(|(_, bounds)| DocPage {
                    bounds,
                    is_pdf: true,
                })
                .collect()
        }
    }

    /// The pages with their content, for drawing small previews of them.
    pub fn extract_doc_page_contents(&self) -> Vec<(DocPage, StrokeContent)> {
        self.doc_page_list()
            .into_iter()
            .map(|page| {
                let keys = self
                    .store
                    .stroke_keys_as_rendered_intersecting_bounds(page.bounds);
                let content = self
                    .store
                    .fetch_stroke_content(&keys)
                    .with_background(self.document.config.background)
                    .with_bounds(page.bounds);
                (page, content)
            })
            .collect()
    }

    /// Moves translated strokes and their rendered images.
    fn translate_page_strokes(&mut self, keys: &[StrokeKey], offset: Vector2) {
        if keys.is_empty() || offset.length() < 1e-9 {
            return;
        }
        self.store.translate_strokes(keys, offset);
        self.store.translate_strokes_images(keys, offset);
    }

    /// Lays out the PDF pages again after a page changed its height or the order changed.
    ///
    /// `page_tops` are the current tops of the page strokes, `heights` their current heights.
    fn relayout_pdf_slots(
        &mut self,
        slots: &PdfSlots,
        page_tops: &[f64],
        heights: &[f64],
        order: &[usize],
    ) {
        let n = slots.pages.len();
        let first_top = slots.pages[0].1.mins[1];
        let new_tops = layout_tops(first_top, heights, &slots.gaps, slots.stride, order);
        for i in 0..n {
            let page_offset = Vector2::new(0.0, new_tops[i] - page_tops[i]);
            self.translate_page_strokes(&[slots.pages[i].0], page_offset);
            let member_offset = Vector2::new(0.0, new_tops[i] - slots.pages[i].1.mins[1]);
            self.translate_page_strokes(&slots.members[i], member_offset);
        }
        let last = order[n - 1];
        let old_end = slots.pages[n - 1].1.maxs[1];
        let new_end = new_tops[last] + heights[last];
        self.translate_page_strokes(&slots.trailing, Vector2::new(0.0, new_end - old_end));
    }

    fn finish_page_change(&mut self) -> WidgetFlags {
        self.store
            .set_selected_keys(&self.store.selection_keys_as_rendered(), false);
        let mut widget_flags = self.current_pen_update_state()
            | self.doc_resize_autoexpand()
            | self.record(Instant::now())
            | self.update_rendering_current_viewport();
        widget_flags.resize = true;
        widget_flags.redraw = true;
        widget_flags.store_modified = true;
        widget_flags
    }

    /// Rotates the PDF page with the given index by a quarter turn. The handwriting on it stays where it is.
    ///
    /// The rotated page keeps its width, so a portrait page becomes a smaller landscape page. Rotating it back
    /// restores the original size. The pages below move up or down to make room.
    pub fn rotate_doc_page(&mut self, index: usize, clockwise: bool) -> WidgetFlags {
        if self.rotate_doc_page_strokes(index, clockwise) {
            self.finish_page_change()
        } else {
            WidgetFlags::default()
        }
    }

    /// Rotates the page strokes without updating the rendering. Returns whether anything changed.
    fn rotate_doc_page_strokes(&mut self, index: usize, clockwise: bool) -> bool {
        let Some(slots) = self.pdf_slots() else {
            return false;
        };
        let Some(&(key, old_bounds)) = slots.pages.get(index) else {
            return false;
        };
        let angle = if clockwise {
            std::f64::consts::FRAC_PI_2
        } else {
            -std::f64::consts::FRAC_PI_2
        };
        let center = old_bounds.center();
        let old_width = old_bounds.extents()[0];
        let Some(stroke) = self.store.get_stroke_mut(key) else {
            return false;
        };
        stroke.rotate(angle, center);
        let rotated_width = stroke.bounds().extents()[0];
        if rotated_width > 0.0 {
            let factor = old_width / rotated_width;
            stroke.translate(-center);
            stroke.scale(Vector2::splat(factor));
            stroke.translate(center);
        }
        let top_offset = old_bounds.mins[1] - stroke.bounds().mins[1];
        stroke.translate(Vector2::new(0.0, top_offset));
        let new_bounds = stroke.bounds();
        self.store.update_geometry_for_stroke(key);

        let page_tops: Vec<f64> = slots
            .pages
            .iter()
            .map(|(k, b)| {
                if *k == key {
                    new_bounds.mins[1]
                } else {
                    b.mins[1]
                }
            })
            .collect();
        let heights: Vec<f64> = slots
            .pages
            .iter()
            .map(|(k, b)| {
                if *k == key {
                    new_bounds.extents()[1]
                } else {
                    b.extents()[1]
                }
            })
            .collect();
        let order: Vec<usize> = (0..slots.pages.len()).collect();
        self.relayout_pdf_slots(&slots, &page_tops, &heights, &order);
        true
    }

    /// Moves the page at index `from` to index `to`, together with everything that lies on it.
    pub fn move_doc_page(&mut self, from: usize, to: usize) -> WidgetFlags {
        if self.move_doc_page_strokes(from, to) {
            self.finish_page_change()
        } else {
            WidgetFlags::default()
        }
    }

    /// Moves the page strokes without updating the rendering. Returns whether anything changed.
    fn move_doc_page_strokes(&mut self, from: usize, to: usize) -> bool {
        if from == to {
            return false;
        }
        if let Some(slots) = self.pdf_slots() {
            let n = slots.pages.len();
            if from >= n || to >= n {
                return false;
            }
            let page_tops: Vec<f64> = slots.pages.iter().map(|(_, b)| b.mins[1]).collect();
            let heights: Vec<f64> = slots.pages.iter().map(|(_, b)| b.extents()[1]).collect();
            let order = moved_order(n, from, to);
            self.relayout_pdf_slots(&slots, &page_tops, &heights, &order);
        } else {
            let pages = self.doc_pages_bounds();
            let n = pages.len();
            if from >= n || to >= n {
                return false;
            }
            let mut members = vec![vec![]; n];
            for key in self.store.stroke_keys_unordered() {
                let Some(stroke) = self.store.get_stroke_ref(key) else {
                    continue;
                };
                let center = stroke.bounds().center();
                if let Some(slot) = pages.iter().position(|page| {
                    (page.mins[0]..page.maxs[0]).contains(&center[0])
                        && (page.mins[1]..page.maxs[1]).contains(&center[1])
                }) {
                    members[slot].push(key);
                }
            }
            let order = moved_order(n, from, to);
            for (pos, &slot) in order.iter().enumerate() {
                let offset = pages[pos].mins - pages[slot].mins;
                self.translate_page_strokes(&members[slot], offset);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moved_order_moves_item() {
        assert_eq!(moved_order(4, 0, 2), vec![1, 2, 0, 3]);
        assert_eq!(moved_order(4, 3, 0), vec![3, 0, 1, 2]);
    }

    #[test]
    fn layout_continuous_pages() {
        // three pages of height 10, 20, 30 without gaps, starting at 5
        let heights = [10.0, 20.0, 30.0];
        let gaps = [0.0, 0.0, 0.0];
        let tops = layout_tops(5.0, &heights, &gaps, None, &[0, 1, 2]);
        assert_eq!(tops, vec![5.0, 15.0, 35.0]);
        // last page first
        let tops = layout_tops(5.0, &heights, &gaps, None, &[2, 0, 1]);
        assert_eq!(tops, vec![35.0, 45.0, 5.0]);
    }

    #[test]
    fn layout_keeps_gaps_by_position() {
        let heights = [10.0, 10.0];
        let gaps = [4.0, 0.0];
        let tops = layout_tops(0.0, &heights, &gaps, None, &[1, 0]);
        assert_eq!(tops, vec![14.0, 0.0]);
    }

    #[test]
    fn layout_with_stride() {
        let heights = [8.0, 6.0, 10.0];
        let tops = layout_tops(0.0, &heights, &[2.0, 4.0, 0.0], Some(10.0), &[0, 1, 2]);
        assert_eq!(tops, vec![0.0, 10.0, 20.0]);
        // a page taller than the stride falls back to gaps
        let heights = [12.0, 6.0];
        let tops = layout_tops(0.0, &heights, &[0.0, 0.0], Some(10.0), &[0, 1]);
        assert_eq!(tops, vec![0.0, 12.0]);
    }

    fn image(mins: Vector2, size: Vector2, pdf_page: bool) -> Stroke {
        use crate::strokes::VectorImage;
        use rnote_compose::shapes::Rectangle;
        let mut image = VectorImage {
            intrinsic_size: size,
            rectangle: Rectangle::from_half_extents(mins + size * 0.5, size * 0.5),
            ..Default::default()
        };
        image.pdf_page = pdf_page;
        Stroke::VectorImage(image)
    }

    fn engine_with_pages() -> (Engine, Vec<StrokeKey>, StrokeKey) {
        let mut engine = Engine::default();
        // three portrait pages of 100 x 140 directly below each other
        let pages = (0..3)
            .map(|i| {
                engine.store.insert_stroke(
                    image(
                        Vector2::new(0.0, i as f64 * 140.0),
                        Vector2::new(100.0, 140.0),
                        true,
                    ),
                    None,
                )
            })
            .collect::<Vec<_>>();
        // a small note on the second page
        let note = engine.store.insert_stroke(
            image(Vector2::new(10.0, 150.0), Vector2::new(20.0, 10.0), false),
            None,
        );
        (engine, pages, note)
    }

    fn top(engine: &Engine, key: StrokeKey) -> f64 {
        engine.store.get_stroke_ref(key).unwrap().bounds().mins[1]
    }

    #[test]
    fn move_page_carries_its_notes() {
        let (mut engine, pages, note) = engine_with_pages();
        assert!(engine.move_doc_page_strokes(1, 0));
        assert!((top(&engine, pages[1]) - 0.0).abs() < 1e-6);
        assert!((top(&engine, pages[0]) - 140.0).abs() < 1e-6);
        assert!((top(&engine, pages[2]) - 280.0).abs() < 1e-6);
        assert!((top(&engine, note) - 10.0).abs() < 1e-6);
    }

    #[test]
    fn rotate_page_keeps_width_and_notes() {
        let (mut engine, pages, note) = engine_with_pages();
        assert!(engine.rotate_doc_page_strokes(1, true));
        let rotated = engine.store.get_stroke_ref(pages[1]).unwrap().bounds();
        assert!((rotated.extents()[0] - 100.0).abs() < 1e-6);
        let landscape_height = 100.0 * 100.0 / 140.0;
        assert!((rotated.extents()[1] - landscape_height).abs() < 1e-6);
        assert!((rotated.mins[1] - 140.0).abs() < 1e-6);
        // the note stays where it is, the next page moves up
        assert!((top(&engine, note) - 150.0).abs() < 1e-6);
        assert!((top(&engine, pages[2]) - (140.0 + landscape_height)).abs() < 1e-6);
        // rotating back restores the page
        assert!(engine.rotate_doc_page_strokes(1, false));
        let restored = engine.store.get_stroke_ref(pages[1]).unwrap().bounds();
        assert!((restored.extents()[1] - 140.0).abs() < 1e-6);
        assert!((top(&engine, pages[2]) - 280.0).abs() < 1e-6);
    }
}
