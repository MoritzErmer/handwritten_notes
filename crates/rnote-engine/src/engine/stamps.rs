//! Stamps made from handwriting: saving a selection as stamp, and finding the places where stamps are used.

// Imports
use super::{EngineSnapshot, StrokeContent};
use crate::Engine;
use crate::pens::stamplibrary::{CustomStamp, StampUsage};
use crate::strokes::Stroke;
use p2d::bounding_volume::{Aabb, BoundingVolume};
use p2d::math::Vector2;
use rnote_compose::shapes::Shapeable;

/// The margin around the selection when it is saved as stamp.
const STAMP_MARGIN: f64 = 2.0;

impl Engine {
    /// Creates a stamp from the current selection. Returns `Ok(None)` if nothing is selected.
    pub fn selection_to_stamp(
        &self,
        id: String,
        name: String,
    ) -> anyhow::Result<Option<CustomStamp>> {
        let Some(content) = self.extract_selection_content() else {
            return Ok(None);
        };
        // without background, the bounds are moved to (0, 0)
        let Some(svg) = content.gen_svg(false, false, false, STAMP_MARGIN)? else {
            return Ok(None);
        };
        let size = svg.bounds.extents();
        if size.x <= 0.0 || size.y <= 0.0 {
            return Ok(None);
        }
        let svg_data = if svg.bounds.mins == Vector2::ZERO {
            svg.svg_data
        } else {
            format!(
                "<g transform=\"translate({:.3} {:.3})\">{}</g>",
                -svg.bounds.mins.x, -svg.bounds.mins.y, svg.svg_data
            )
        };
        Ok(Some(CustomStamp {
            id,
            name,
            svg: svg_data,
            width: size.x,
            height: size.y,
            ..Default::default()
        }))
    }

    /// All places where stamps are used in the document, from top to bottom.
    pub fn stamp_usages(&self) -> Vec<StampUsage> {
        let pages = self.doc_page_list();
        let mut usages: Vec<StampUsage> = self
            .store
            .stroke_keys_unordered()
            .into_iter()
            .filter_map(|key| {
                let Some(Stroke::VectorImage(image)) = self.store.get_stroke_ref(key) else {
                    return None;
                };
                let stamp_id = image.stamp_id.clone()?;
                let bounds = image.bounds();
                let center = bounds.center();
                let page = pages.iter().position(|p| {
                    p.bounds.mins.x <= center.x
                        && center.x <= p.bounds.maxs.x
                        && p.bounds.mins.y <= center.y
                        && center.y <= p.bounds.maxs.y
                });
                Some(StampUsage {
                    stamp_id,
                    bounds,
                    page,
                })
            })
            .collect();
        usages.sort_by(|a, b| {
            a.bounds
                .mins
                .y
                .total_cmp(&b.bounds.mins.y)
                .then(a.bounds.mins.x.total_cmp(&b.bounds.mins.x))
        });
        usages
    }

    /// The area around a placed stamp, to show what it marks: the stamp and the line next to it.
    pub fn stamp_usage_context_bounds(&self, usage: &StampUsage) -> Aabb {
        let extents = usage.bounds.extents();
        let height = extents.y.max(10.0);
        let pad = height * 0.4;
        let mut right = usage.bounds.mins.x + extents.x.max(height * 9.0);
        if let Some(page) = usage
            .page
            .and_then(|i| self.doc_page_list().get(i).copied())
        {
            right = right.min(page.bounds.maxs.x).max(usage.bounds.maxs.x);
        }
        Aabb::new(
            usage.bounds.mins - Vector2::new(pad, pad),
            Vector2::new(right + pad, usage.bounds.maxs.y + pad),
        )
    }

    /// The content of the area around a placed stamp, see [Engine::stamp_usage_context_bounds].
    pub fn stamp_usage_content(&self, usage: &StampUsage) -> StrokeContent {
        let bounds = self.stamp_usage_context_bounds(usage);
        let keys: Vec<_> = self
            .store
            .stroke_keys_as_rendered_intersecting_bounds(bounds)
            .into_iter()
            .filter(|&key| {
                // Leave out large images like PDF pages, they would cover everything
                self.store
                    .get_stroke_ref(key)
                    .map(|s| !s.bounds().contains(&bounds))
                    .unwrap_or(false)
            })
            .collect();
        self.store
            .fetch_stroke_content(&keys)
            .with_background(self.document.config.background)
            .with_bounds(bounds)
    }
}

impl EngineSnapshot {
    /// The places where stamps are used in this snapshot, with the content around each.
    ///
    /// Does not render anything, so it can be called for documents that are not opened.
    pub fn stamp_usages_with_content(&self) -> Vec<(StampUsage, StrokeContent)> {
        let mut engine = Engine::default();
        engine.document = self.document.clone();
        let _ = engine.store.import_from_snapshot(self);
        engine
            .stamp_usages()
            .into_iter()
            .map(|usage| {
                let content = engine.stamp_usage_content(&usage);
                (usage, content)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::chrono_comp::StrokeLayer;
    use crate::strokes::VectorImage;
    use rnote_compose::shapes::Rectangle;

    fn stamp_image(mins: Vector2, id: Option<&str>) -> Stroke {
        let size = Vector2::new(20.0, 10.0);
        let mut image = VectorImage {
            intrinsic_size: size,
            rectangle: Rectangle::from_half_extents(mins + size * 0.5, size * 0.5),
            ..Default::default()
        };
        image.stamp_id = id.map(String::from);
        Stroke::VectorImage(image)
    }

    #[test]
    fn usages_are_found_sorted_and_survive_a_snapshot() {
        let mut engine = Engine::default();
        for (pos, id) in [
            (Vector2::new(30.0, 500.0), Some("q")),
            (Vector2::new(30.0, 100.0), Some("q")),
            (Vector2::new(80.0, 100.0), None),
            (Vector2::new(30.0, 300.0), Some("star")),
        ] {
            engine
                .store
                .insert_stroke(stamp_image(pos, id), Some(StrokeLayer::UserLayer(0)));
        }
        let usages = engine.stamp_usages();
        let ids: Vec<&str> = usages.iter().map(|u| u.stamp_id.as_str()).collect();
        assert_eq!(ids, vec!["q", "star", "q"]);
        assert_eq!(usages[0].bounds.mins, Vector2::new(30.0, 100.0));

        let snapshot = engine.take_snapshot();
        let from_snapshot = snapshot.stamp_usages_with_content();
        assert_eq!(from_snapshot.len(), 3);
        assert!(from_snapshot[0].1.bounds().is_some());
    }

    #[test]
    fn trashed_stamps_are_not_listed() {
        let mut engine = Engine::default();
        let key = engine.store.insert_stroke(
            stamp_image(Vector2::new(10.0, 10.0), Some("q")),
            Some(StrokeLayer::UserLayer(0)),
        );
        engine.store.set_trashed(key, true);
        assert!(engine.stamp_usages().is_empty());
        assert!(
            engine
                .take_snapshot()
                .stamp_usages_with_content()
                .is_empty()
        );
    }

    #[test]
    fn selection_becomes_stamp_at_origin() {
        let mut engine = Engine::default();
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><path d="M 2 10 L 38 10" stroke="black" stroke-width="2"/></svg>"#;
        let image = VectorImage::from_svg_str(
            svg,
            Vector2::new(300.0, 400.0),
            crate::strokes::resize::ImageSizeOption::RespectOriginalSize,
        )
        .unwrap();
        let key = engine
            .store
            .insert_stroke(Stroke::VectorImage(image), Some(StrokeLayer::UserLayer(0)));
        assert!(
            engine
                .selection_to_stamp("id".into(), "Name".into())
                .unwrap()
                .is_none()
        );
        engine.store.set_selected(key, true);
        let stamp = engine
            .selection_to_stamp("id".into(), "Name".into())
            .unwrap()
            .unwrap();
        assert!((stamp.width - (40.0 + 2.0 * STAMP_MARGIN)).abs() < 0.5);
        assert!((stamp.height - (20.0 + 2.0 * STAMP_MARGIN)).abs() < 0.5);
        // placing it again gives an image of the same size
        let placed = VectorImage::from_svg_str(
            &stamp.to_svg_document(1.0),
            Vector2::ZERO,
            crate::strokes::resize::ImageSizeOption::RespectOriginalSize,
        )
        .unwrap();
        assert!((placed.intrinsic_size.x - stamp.width).abs() < 0.5);
    }
}
