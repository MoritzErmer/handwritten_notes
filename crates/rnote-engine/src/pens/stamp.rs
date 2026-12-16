// Imports
use super::PenBehaviour;
use super::PenStyle;
use super::pensconfig::StampConfig;
use crate::engine::{EngineView, EngineViewMut};
use crate::store::chrono_comp::StrokeLayer;
use crate::strokes::resize::ImageSizeOption;
use crate::strokes::{Stroke, VectorImage};
use crate::{DrawableOnDoc, WidgetFlags};
use p2d::bounding_volume::Aabb;
use p2d::math::Vector2;
use piet::RenderContext;
use rnote_compose::eventresult::{EventPropagation, EventResult};
use rnote_compose::penevent::{KeyboardKey, PenEvent, PenProgress};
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

/// The stamp pen places predefined symbols (logic gates, circuit symbols, arrows, ..) on the canvas.
///
/// A click places the stamp in its configured size, a drag places it scaled to the dragged size.
#[derive(Debug)]
pub struct Stamp {
    state: StampState,
}

impl Default for Stamp {
    fn default() -> Self {
        Self {
            state: StampState::Idle,
        }
    }
}

/// The placement of a stamp: the top left corner and the scale factor relative to the natural size.
fn placement(config: &StampConfig, start: Vector2, current: Vector2) -> (Vector2, f64) {
    let (w, h) = config.stamp.geometry().size;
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
            (StampState::Idle, PenEvent::Down { element, .. }) => {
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

fn insert_stamp(engine_view: &mut EngineViewMut, start: Vector2, current: Vector2) -> WidgetFlags {
    let mut widget_flags = WidgetFlags::default();
    let config = &engine_view.config.pens_config.stamp_config;
    let (top_left, scale) = placement(config, start, current);
    let stroke_width = config.stroke_width;
    let pad = stroke_width;
    let svg = config
        .stamp
        .geometry()
        .to_svg(scale, pad, config.stroke_color, stroke_width);

    match VectorImage::from_svg_str(
        &svg,
        top_left - Vector2::new(pad, pad),
        ImageSizeOption::RespectOriginalSize,
    ) {
        Ok(mut vectorimage) => {
            vectorimage.erasable = true;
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
                let (top_left, scale) = placement(config, start, current);
                let (w, h) = config.stamp.geometry().size;
                let pad = config.stroke_width + 2.0;
                Some(Aabb::new(
                    top_left - Vector2::new(pad, pad),
                    top_left + Vector2::new(w * scale + pad, h * scale + pad),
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
        cx.save().map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let config = &engine_view.config.pens_config.stamp_config;
        let (top_left, scale) = placement(config, start, current);
        let mut color = config.stroke_color;
        color.a *= 0.6;
        let transform =
            kurbo::Affine::translate((top_left.x, top_left.y)) * kurbo::Affine::scale(scale);
        config
            .stamp
            .geometry()
            .draw(cx, transform, color, config.stroke_width);
        cx.restore().map_err(|e| anyhow::anyhow!("{e:?}"))?;
        Ok(())
    }
}
