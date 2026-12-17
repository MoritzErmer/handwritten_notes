// Imports
use super::PenBehaviour;
use super::PenStyle;
use super::pensconfig::StampConfig;
use super::stamplibrary::CustomStamp;
use crate::engine::{EngineView, EngineViewMut};
use crate::store::chrono_comp::StrokeLayer;
use crate::strokes::resize::ImageSizeOption;
use crate::strokes::{Stroke, VectorImage};
use crate::{Drawable, DrawableOnDoc, Image, WidgetFlags};
use p2d::bounding_volume::Aabb;
use p2d::math::Vector2;
use piet::RenderContext;
use rnote_compose::eventresult::{EventPropagation, EventResult};
use rnote_compose::penevent::{KeyboardKey, PenEvent, PenProgress};
use rnote_compose::shapes::Rectangle;
use std::time::Instant;
use tracing::error;

/// Drags shorter than this (in document coordinates) count as a click,
/// which places the stamp in its configured size centered on the position.
const CLICK_THRESHOLD: f64 = 6.0;

#[derive(Debug, Clone, Copy)]
enum StampState {
    Idle,
    Placing { start: Vector2, current: Vector2 },
}

/// The stamp pen places stamps that were saved from the user's own handwriting.
///
/// A click places the stamp in its configured size, a drag places it scaled to the dragged size.
#[derive(Debug)]
pub struct Stamp {
    state: StampState,
    /// The stamp rendered as bitmap for the preview while placing, with the id of the stamp.
    preview: Option<(String, Image)>,
}

impl Default for Stamp {
    fn default() -> Self {
        Self {
            state: StampState::Idle,
            preview: None,
        }
    }
}

/// The placement of a stamp: the top left corner and the scale factor relative to the size it was saved with.
fn placement(
    stamp: &CustomStamp,
    config: &StampConfig,
    start: Vector2,
    current: Vector2,
) -> (Vector2, f64) {
    let size = stamp.size();
    let (w, h) = (size.x, size.y);
    let delta = current - start;
    if delta.length() < CLICK_THRESHOLD {
        let scale = config.scale;
        (start - Vector2::new(w * scale, h * scale) * 0.5, scale)
    } else {
        // keep the aspect ratio, the stamp covers the dragged rectangle
        let scale = (delta.x.abs() / w).max(delta.y.abs() / h);
        let size = Vector2::new(w * scale, h * scale);
        let x = if delta.x >= 0.0 {
            start.x
        } else {
            start.x - size.x
        };
        let y = if delta.y >= 0.0 {
            start.y
        } else {
            start.y - size.y
        };
        (Vector2::new(x, y), scale)
    }
}

impl PenBehaviour for Stamp {
    fn init(&mut self, _engine_view: &EngineView) -> WidgetFlags {
        WidgetFlags::default()
    }

    fn deinit(&mut self) -> WidgetFlags {
        self.state = StampState::Idle;
        self.preview = None;
        WidgetFlags::default()
    }

    fn style(&self) -> PenStyle {
        PenStyle::Stamp
    }

    fn update_state(&mut self, _engine_view: &mut EngineViewMut) -> WidgetFlags {
        WidgetFlags::default()
    }

    fn handle_event(
        &mut self,
        event: PenEvent,
        _now: Instant,
        engine_view: &mut EngineViewMut,
    ) -> (EventResult<PenProgress>, WidgetFlags) {
        let mut widget_flags = WidgetFlags::default();

        let event_result = match (&mut self.state, event) {
            (StampState::Idle, PenEvent::Down { .. })
                if engine_view.config.pens_config.stamp_config.stamp.is_none() =>
            {
                // No stamp saved yet, nothing to place
                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::Finished,
                }
            }
            (StampState::Idle, PenEvent::Down { element, .. }) => {
                self.update_preview(&engine_view.config.pens_config.stamp_config);
                let pos = engine_view
                    .document
                    .snap_position(element.pos, engine_view.config);
                self.state = StampState::Placing {
                    start: pos,
                    current: pos,
                };
                widget_flags.redraw = true;
                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::InProgress,
                }
            }
            (StampState::Idle, _) => EventResult {
                handled: false,
                propagate: EventPropagation::Proceed,
                progress: PenProgress::Idle,
            },
            (StampState::Placing { current, .. }, PenEvent::Down { element, .. }) => {
                *current = engine_view
                    .document
                    .snap_position(element.pos, engine_view.config);
                widget_flags.redraw = true;
                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::InProgress,
                }
            }
            (StampState::Placing { start, current }, PenEvent::Up { element, .. }) => {
                *current = engine_view
                    .document
                    .snap_position(element.pos, engine_view.config);
                let (start, current) = (*start, *current);
                self.state = StampState::Idle;
                widget_flags |= insert_stamp(engine_view, start, current);
                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::Finished,
                }
            }
            (StampState::Placing { .. }, PenEvent::Cancel) => {
                self.state = StampState::Idle;
                widget_flags.redraw = true;
                EventResult {
                    handled: false,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::Finished,
                }
            }
            (
                StampState::Placing { .. },
                PenEvent::KeyPressed {
                    keyboard_key: KeyboardKey::Escape,
                    ..
                },
            ) => {
                self.state = StampState::Idle;
                widget_flags.redraw = true;
                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::Finished,
                }
            }
            (StampState::Placing { .. }, _) => EventResult {
                handled: false,
                propagate: EventPropagation::Proceed,
                progress: PenProgress::InProgress,
            },
        };

        (event_result, widget_flags)
    }
}

impl Stamp {
    /// Renders the bitmap for the preview, when the chosen stamp has changed.
    fn update_preview(&mut self, config: &StampConfig) {
        let Some(stamp) = config.stamp.as_ref() else {
            self.preview = None;
            return;
        };
        if self.preview.as_ref().is_some_and(|(id, _)| id == &stamp.id) {
            return;
        }
        match stamp.to_svg().gen_image(PREVIEW_IMAGE_SCALE) {
            Ok(image) => self.preview = Some((stamp.id.clone(), image)),
            Err(e) => {
                error!("Rendering the stamp preview failed, Err: {e:?}");
                self.preview = None;
            }
        }
    }
}

/// The resolution of the preview bitmap relative to the size the stamp was saved with.
const PREVIEW_IMAGE_SCALE: f64 = 2.0;

fn insert_stamp(engine_view: &mut EngineViewMut, start: Vector2, current: Vector2) -> WidgetFlags {
    let mut widget_flags = WidgetFlags::default();
    let config = &engine_view.config.pens_config.stamp_config;
    let Some(stamp) = config.stamp.as_ref() else {
        return widget_flags;
    };
    let (top_left, scale) = placement(stamp, config, start, current);
    let svg = stamp.to_svg_document(scale);

    match VectorImage::from_svg_str(&svg, top_left, ImageSizeOption::RespectOriginalSize) {
        Ok(mut vectorimage) => {
            vectorimage.erasable = true;
            vectorimage.stamp_id = Some(stamp.id.clone());
            let key = engine_view.store.insert_stroke(
                Stroke::VectorImage(vectorimage),
                Some(StrokeLayer::UserLayer(0)),
            );
            engine_view.store.regenerate_rendering_for_stroke(
                key,
                engine_view.camera.viewport(),
                engine_view.camera.image_scale(),
            );
            widget_flags |= engine_view
                .document
                .resize_autoexpand(engine_view.store, engine_view.camera)
                | engine_view.store.record(Instant::now());
            widget_flags.store_modified = true;
            widget_flags.redraw = true;
        }
        Err(e) => error!("Creating stamp from svg failed, Err: {e:?}"),
    }
    widget_flags
}

impl DrawableOnDoc for Stamp {
    fn bounds_on_doc(&self, engine_view: &EngineView) -> Option<Aabb> {
        match self.state {
            StampState::Idle => None,
            StampState::Placing { start, current } => {
                let config = &engine_view.config.pens_config.stamp_config;
                let stamp = config.stamp.as_ref()?;
                let (top_left, scale) = placement(stamp, config, start, current);
                let size = stamp.size() * scale;
                let pad = 2.0;
                Some(Aabb::new(
                    top_left - Vector2::new(pad, pad),
                    top_left + size + Vector2::new(pad, pad),
                ))
            }
        }
    }

    fn draw_on_doc(
        &self,
        cx: &mut piet_cairo::CairoRenderContext,
        engine_view: &EngineView,
    ) -> anyhow::Result<()> {
        let StampState::Placing { start, current } = self.state else {
            return Ok(());
        };
        let config = &engine_view.config.pens_config.stamp_config;
        let Some(stamp) = config.stamp.as_ref() else {
            return Ok(());
        };
        let (top_left, scale) = placement(stamp, config, start, current);
        let size = stamp.size() * scale;
        let rect = kurbo::Rect::new(
            top_left.x,
            top_left.y,
            top_left.x + size.x,
            top_left.y + size.y,
        );
        if let Some((_, image)) = self.preview.as_ref() {
            let mut image = image.clone();
            image.rectangle = Rectangle::from_half_extents(top_left + size * 0.5, size * 0.5);
            image.draw(cx, engine_view.camera.image_scale())?;
        }
        // A thin frame shows where the stamp goes
        let zoom = engine_view.camera.total_zoom();
        cx.stroke(rect, &piet::Color::rgba(0.2, 0.45, 0.9, 0.8), 1.0 / zoom);
        Ok(())
    }
}
