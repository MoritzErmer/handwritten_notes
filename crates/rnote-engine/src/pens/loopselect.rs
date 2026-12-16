//! "Circle to select" for the brush.
//!
//! When a stroke drawn with the brush forms a closed loop around existing content, a small
//! "select" button is offered next to the loop. Tapping it removes the loop and selects the
//! enclosed strokes, so they can be moved right away. Writing anywhere else simply keeps the
//! loop as ink.

// Imports
use crate::engine::{EngineView, EngineViewMut};
use crate::store::StrokeKey;
use crate::strokes::Stroke;
use p2d::bounding_volume::Aabb;
use p2d::math::Vector2;
use piet::{RenderContext, Text, TextLayout, TextLayoutBuilder};
use rnote_compose::color;
use rnote_compose::ext::{AabbExt, Vector2Ext};
use rnote_compose::penpath::Element;

/// Minimal diagonal of the loop bounds, in surface pixels.
const MIN_LOOP_SIZE_SURFACE: f64 = 60.0;
/// The maximal gap between the end of the loop and its start, in surface pixels.
const MAX_GAP_SURFACE: f64 = 40.0;
/// The maximal gap relative to the diagonal of the loop bounds.
const MAX_GAP_RELATIVE: f64 = 0.2;
/// The share of the path, counted from its start, that the end may come back to.
const START_SHARE: f64 = 0.2;
/// The minimal number of points of a loop.
const MIN_POINTS: usize = 8;

/// Size of the offered button, in surface pixels.
const BUTTON_SIZE_SURFACE: Vector2 = Vector2::new(132.0, 36.0);
/// Distance of the button to the loop and the viewport edges, in surface pixels.
const BUTTON_MARGIN_SURFACE: f64 = 8.0;
const BUTTON_LABEL: &str = "Auswählen";

/// A pending offer to turn a loop into a selection.
#[derive(Debug, Clone)]
pub(super) struct SelectOffer {
    /// The stroke that forms the loop.
    loop_key: StrokeKey,
    /// The strokes inside the loop.
    enclosed: Vec<StrokeKey>,
    /// The top left corner of the button, in document coordinates.
    anchor: Vector2,
    /// Whether the pen went down on the button and is not lifted yet.
    pub(super) tapping: bool,
}

impl SelectOffer {
    /// Check whether the given finished stroke is a closed loop around existing content.
    pub(super) fn detect(key: StrokeKey, engine_view: &mut EngineViewMut) -> Option<Self> {
        let Some(Stroke::BrushStroke(brushstroke)) = engine_view.store.get_stroke_ref(key) else {
            return None;
        };
        let elements: Vec<Element> = brushstroke.path.clone().into_elements();
        let points: Vec<Vector2> = elements.iter().map(|e| e.pos).collect();
        let total_zoom = engine_view.camera.total_zoom();
        if !is_closed_loop(&points, total_zoom) {
            return None;
        }

        let enclosed: Vec<StrokeKey> = engine_view
            .store
            .strokes_hitboxes_contained_in_path_polygon(&elements, engine_view.camera.viewport())
            .into_iter()
            .filter(|k| *k != key)
            .collect();
        if enclosed.is_empty() {
            return None;
        }

        let loop_bounds = points_bounds(&points)?;
        let viewport = engine_view.camera.viewport();
        let size = BUTTON_SIZE_SURFACE / total_zoom;
        let margin = BUTTON_MARGIN_SURFACE / total_zoom;
        // Right of the top right corner of the loop, kept inside the viewport.
        let mut anchor = Vector2::new(
            loop_bounds.maxs.x + margin,
            loop_bounds.mins.y - size.y * 0.5,
        );
        anchor.x = anchor
            .x
            .min(viewport.maxs.x - size.x - margin)
            .max(viewport.mins.x + margin);
        anchor.y = anchor
            .y
            .min(viewport.maxs.y - size.y - margin)
            .max(viewport.mins.y + margin);

        Some(Self {
            loop_key: key,
            enclosed,
            anchor,
            tapping: false,
        })
    }

    /// The bounds of the offered button.
    pub(super) fn button_bounds(&self, total_zoom: f64) -> Aabb {
        Aabb::new(self.anchor, self.anchor + BUTTON_SIZE_SURFACE / total_zoom)
    }

    /// Whether the given position hits the button, with a bit of tolerance.
    pub(super) fn hits(&self, pos: Vector2, total_zoom: f64) -> bool {
        let tolerance = Vector2::splat(BUTTON_MARGIN_SURFACE / total_zoom);
        let bounds = self.button_bounds(total_zoom);
        let bounds = Aabb::new(bounds.mins - tolerance, bounds.maxs + tolerance);
        pos.x >= bounds.mins.x
            && pos.x <= bounds.maxs.x
            && pos.y >= bounds.mins.y
            && pos.y <= bounds.maxs.y
    }

    /// Whether the offer still refers to existing strokes.
    pub(super) fn is_valid(&self, engine_view: &EngineView) -> bool {
        let alive = |key: StrokeKey| {
            engine_view.store.get_stroke_ref(key).is_some()
                && !engine_view.store.trashed(key).unwrap_or(true)
        };
        alive(self.loop_key) && self.enclosed.iter().any(|k| alive(*k))
    }

    /// Remove the loop and return the strokes that should be selected.
    pub(super) fn accept(self, engine_view: &mut EngineViewMut) -> Vec<StrokeKey> {
        let enclosed: Vec<StrokeKey> = self
            .enclosed
            .into_iter()
            .filter(|key| {
                engine_view.store.get_stroke_ref(*key).is_some()
                    && !engine_view.store.trashed(*key).unwrap_or(true)
            })
            .collect();
        engine_view.store.set_trashed(self.loop_key, true);
        enclosed
    }

    pub(super) fn draw(
        &self,
        cx: &mut piet_cairo::CairoRenderContext,
        total_zoom: f64,
    ) -> anyhow::Result<()> {
        let bounds = self.button_bounds(total_zoom);
        let height = bounds.extents().y;
        let rect = kurbo::RoundedRect::from_rect(bounds.to_kurbo_rect(), height * 0.5);
        let background = color::GNOME_BLUES[3];
        let foreground = color::GNOME_BRIGHTS[0];

        cx.fill(rect, &background);

        // A dashed loop as icon.
        let icon_center = Vector2::new(bounds.mins.x + height * 0.55, bounds.center().y);
        let icon = kurbo::Ellipse::new(
            icon_center.to_kurbo_point(),
            (height * 0.26, height * 0.2),
            0.0,
        );
        let mut dashed = piet::StrokeStyle::new();
        dashed.set_dash_pattern([3.0 / total_zoom, 2.5 / total_zoom]);
        cx.stroke_styled(icon, &foreground, 1.8 / total_zoom, &dashed);

        let layout = cx
            .text()
            .new_text_layout(BUTTON_LABEL)
            .font(piet::FontFamily::SYSTEM_UI, 15.0 / total_zoom)
            .text_color(foreground)
            .build()
            .map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let text_size = layout.size();
        let text_pos = Vector2::new(
            bounds.mins.x + height * 1.0,
            bounds.center().y - text_size.height * 0.5,
        );
        cx.draw_text(&layout, text_pos.to_kurbo_point());

        Ok(())
    }
}

fn points_bounds(points: &[Vector2]) -> Option<Aabb> {
    if points.is_empty() {
        return None;
    }
    let (mins, maxs) = points.iter().fold(
        (
            Vector2::splat(f64::INFINITY),
            Vector2::splat(f64::NEG_INFINITY),
        ),
        |(mins, maxs), p| (mins.min(*p), maxs.max(*p)),
    );
    Some(Aabb::new(mins, maxs))
}

/// Whether the points form a closed loop: big enough, and the end comes back close to the
/// start (also when it overshoots past the start).
fn is_closed_loop(points: &[Vector2], total_zoom: f64) -> bool {
    if points.len() < MIN_POINTS {
        return false;
    }
    let Some(bounds) = points_bounds(points) else {
        return false;
    };
    let diagonal = bounds.extents().length();
    if diagonal * total_zoom < MIN_LOOP_SIZE_SURFACE {
        return false;
    }
    let max_gap = (MAX_GAP_SURFACE / total_zoom).max(diagonal * MAX_GAP_RELATIVE);
    let last = points[points.len() - 1];
    let n_start = ((points.len() as f64 * START_SHARE).ceil() as usize).max(1);
    points[..n_start]
        .iter()
        .any(|p| (*p - last).length() <= max_gap)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn circle(radius: f64, sweep: f64, n: usize) -> Vec<Vector2> {
        (0..=n)
            .map(|i| {
                let a = sweep * i as f64 / n as f64;
                Vector2::new(radius * a.cos(), radius * a.sin())
            })
            .collect()
    }

    #[test]
    fn full_circle_is_loop() {
        assert!(is_closed_loop(
            &circle(100.0, std::f64::consts::TAU, 60),
            1.0
        ));
    }

    #[test]
    fn overshooting_circle_is_loop() {
        assert!(is_closed_loop(
            &circle(100.0, std::f64::consts::TAU * 1.15, 60),
            1.0
        ));
    }

    #[test]
    fn open_arc_is_no_loop() {
        assert!(!is_closed_loop(
            &circle(100.0, std::f64::consts::PI * 1.3, 60),
            1.0
        ));
    }

    #[test]
    fn small_loop_is_no_loop() {
        // A written "o" at normal zoom.
        assert!(!is_closed_loop(
            &circle(10.0, std::f64::consts::TAU, 30),
            1.0
        ));
    }

    #[test]
    fn straight_line_is_no_loop() {
        let line: Vec<Vector2> = (0..40)
            .map(|i| Vector2::new(i as f64 * 10.0, 0.0))
            .collect();
        assert!(!is_closed_loop(&line, 1.0));
    }
}
