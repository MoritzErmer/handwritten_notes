// Imports
use super::PenBehaviour;
use super::PenStyle;
use super::handwriting;
use super::loopselect::SelectOffer;
use super::pensconfig::brushconfig::BrushStyle;
use super::shaperecognition::{self, RecognizedShape, ShapeDrag};
use crate::engine::{EngineView, EngineViewMut};
use crate::store::StrokeKey;
use crate::strokes::BrushStroke;
use crate::strokes::Stroke;
use crate::{DrawableOnDoc, WidgetFlags};
use p2d::bounding_volume::{Aabb, BoundingVolume};
use p2d::math::Vector2;
use piet::RenderContext;
use rnote_compose::Constraints;
use rnote_compose::Style;
use rnote_compose::builders::buildable::{Buildable, BuilderCreator, BuilderProgress};
use rnote_compose::builders::{
    PenPathBuilderType, PenPathCurvedBuilder, PenPathModeledBuilder, PenPathSimpleBuilder,
};
use rnote_compose::eventresult::{EventPropagation, EventResult};
use rnote_compose::penevent::{PenEvent, PenProgress};
use rnote_compose::penpath::{Element, PenPath, Segment};
use std::time::Instant;

#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
enum BrushState {
    Idle,
    Drawing {
        path_builder: Box<dyn Buildable<Emit = Segment>>,
        current_stroke_key: StrokeKey,
        preview_style: Style,
        hold: HoldState,
    },
}

/// Tracks whether the pen is held still while drawing, for "hold to shape".
#[derive(Debug)]
struct HoldState {
    /// The latest pen position.
    last_pos: Vector2,
    /// The position where the pen came to rest.
    anchor: Vector2,
    /// Since when the pen rests at the anchor.
    since: Instant,
    /// Whether recognition was already attempted for the current rest position.
    checked: bool,
    /// The shape the stroke was turned into, adjusted with the pen until it is lifted.
    snapped: Option<ShapeDrag>,
    /// The (constant) pressure used for the shape.
    pressure: f64,
}

impl HoldState {
    fn new(pos: Vector2, now: Instant) -> Self {
        Self {
            last_pos: pos,
            anchor: pos,
            since: now,
            checked: false,
            snapped: None,
            pressure: Element::PRESSURE_DEFAULT,
        }
    }
}

#[derive(Debug)]
pub struct Brush {
    state: BrushState,
    /// Offer to select what a just drawn loop encloses.
    select_offer: Option<SelectOffer>,
    /// Strokes to select, set when the offer was accepted. Taken by the pen holder.
    select_request: Option<Vec<StrokeKey>>,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            state: BrushState::Idle,
            select_offer: None,
            select_request: None,
        }
    }
}

impl PenBehaviour for Brush {
    fn init(&mut self, _engine_view: &EngineView) -> WidgetFlags {
        WidgetFlags::default()
    }

    fn deinit(&mut self) -> WidgetFlags {
        WidgetFlags::default()
    }

    fn style(&self) -> PenStyle {
        PenStyle::Brush
    }

    fn update_state(&mut self, engine_view: &mut EngineViewMut) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();
        // e.g. after undo, the loop or its content might be gone.
        if self
            .select_offer
            .as_ref()
            .is_some_and(|offer| !offer.is_valid(&engine_view.as_im()))
        {
            self.select_offer = None;
            widget_flags.redraw = true;
        }
        widget_flags
    }

    fn handle_animation_frame(&mut self, engine_view: &mut EngineViewMut) {
        self.handle_hold(engine_view);
    }

    fn handle_event(
        &mut self,
        event: PenEvent,
        now: Instant,
        engine_view: &mut EngineViewMut,
    ) -> (EventResult<PenProgress>, WidgetFlags) {
        let mut widget_flags = WidgetFlags::default();

        if matches!(self.state, BrushState::Idle)
            && let Some(event_result) =
                self.handle_select_offer_event(&event, engine_view, &mut widget_flags)
        {
            return (event_result, widget_flags);
        }

        let event_result = match (&mut self.state, event) {
            (BrushState::Idle, PenEvent::Down { element, .. }) => {
                if !element.filter_by_bounds(
                    engine_view
                        .document
                        .bounds()
                        .loosened(Self::INPUT_OVERSHOOT),
                ) {
                    #[cfg(feature = "ui")]
                    {
                        if engine_view.config.pens_config.brush_config.style == BrushStyle::Marker {
                            play_marker_sound(engine_view);
                        } else {
                            trigger_brush_sound(engine_view);
                        }
                    }

                    engine_view
                        .config
                        .pens_config
                        .brush_config
                        .new_style_seeds();

                    let preview_style = Self::get_preview_style(&engine_view.as_im());
                    let brushstroke =
                        Stroke::BrushStroke(BrushStroke::new(element, preview_style.clone()));

                    let current_stroke_key = engine_view.store.insert_stroke(
                        brushstroke,
                        Some(
                            engine_view
                                .config
                                .pens_config
                                .brush_config
                                .layer_for_current_options(),
                        ),
                    );

                    engine_view.store.regenerate_rendering_for_stroke(
                        current_stroke_key,
                        engine_view.camera.viewport(),
                        engine_view.camera.image_scale(),
                    );

                    self.state = BrushState::Drawing {
                        path_builder: new_builder(
                            engine_view.config.pens_config.brush_config.builder_type,
                            element,
                            now,
                        ),
                        current_stroke_key,
                        preview_style,
                        hold: HoldState::new(element.pos, now),
                    };

                    if engine_view
                        .config
                        .pens_config
                        .brush_config
                        .shape_recognition
                    {
                        engine_view.animation.claim_frame();
                    }

                    EventResult {
                        handled: true,
                        propagate: EventPropagation::Stop,
                        progress: PenProgress::InProgress,
                    }
                } else {
                    EventResult {
                        handled: false,
                        propagate: EventPropagation::Proceed,
                        progress: PenProgress::Idle,
                    }
                }
            }
            (BrushState::Idle, _) => EventResult {
                handled: false,
                propagate: EventPropagation::Proceed,
                progress: PenProgress::Idle,
            },
            (
                BrushState::Drawing {
                    current_stroke_key, ..
                },
                PenEvent::Cancel,
            ) => {
                if let Some(Stroke::BrushStroke(brushstroke)) =
                    engine_view.store.get_stroke_mut(*current_stroke_key)
                {
                    brushstroke.style = engine_view
                        .config
                        .pens_config
                        .brush_config
                        .style_for_current_options();
                }

                Self::smooth_stroke(*current_stroke_key, engine_view);

                // Finish up the last stroke
                engine_view
                    .store
                    .update_geometry_for_stroke(*current_stroke_key);
                engine_view.store.regenerate_rendering_for_stroke_threaded(
                    engine_view.tasks_tx.clone(),
                    *current_stroke_key,
                    engine_view.camera.viewport(),
                    engine_view.camera.image_scale(),
                );
                widget_flags |= engine_view
                    .document
                    .resize_autoexpand(engine_view.store, engine_view.camera);

                self.state = BrushState::Idle;

                widget_flags |= engine_view.store.record(Instant::now());
                widget_flags.store_modified = true;

                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::Finished,
                }
            }
            (
                BrushState::Drawing {
                    current_stroke_key,
                    hold:
                        HoldState {
                            snapped: Some(shape),
                            pressure,
                            ..
                        },
                    ..
                },
                pen_event,
            ) => match pen_event {
                PenEvent::Down { element, .. } => {
                    // The snapped shape keeps following the pen until it is lifted.
                    let shape = shape.apply(element.pos);
                    let pressure = *pressure;
                    let key = *current_stroke_key;
                    Self::replace_stroke_w_shape(key, &shape, pressure, engine_view);
                    EventResult {
                        handled: true,
                        propagate: EventPropagation::Stop,
                        progress: PenProgress::InProgress,
                    }
                }
                PenEvent::Up { .. } => {
                    let key = *current_stroke_key;
                    widget_flags |= Self::finish_stroke(key, engine_view);
                    self.state = BrushState::Idle;

                    EventResult {
                        handled: true,
                        propagate: EventPropagation::Stop,
                        progress: PenProgress::Finished,
                    }
                }
                _ => EventResult {
                    handled: false,
                    propagate: EventPropagation::Proceed,
                    progress: PenProgress::InProgress,
                },
            },
            (
                BrushState::Drawing {
                    path_builder,
                    current_stroke_key,
                    hold,
                    ..
                },
                pen_event,
            ) => {
                if let PenEvent::Down { element, .. } = &pen_event {
                    hold.last_pos = element.pos;
                    if (element.pos - hold.anchor).length() * engine_view.camera.total_zoom()
                        > Self::HOLD_TOLERANCE_SURFACE
                    {
                        hold.anchor = element.pos;
                        hold.since = now;
                        hold.checked = false;
                    }
                    if !hold.checked
                        && engine_view
                            .config
                            .pens_config
                            .brush_config
                            .shape_recognition
                    {
                        engine_view.animation.claim_frame();
                    }
                }

                let builder_result =
                    path_builder.handle_event(pen_event, now, Constraints::default());
                let handled = builder_result.handled;
                let propagate = builder_result.propagate;

                let progress = match builder_result.progress {
                    BuilderProgress::InProgress => {
                        #[cfg(feature = "ui")]
                        {
                            if engine_view.config.pens_config.brush_config.style
                                != BrushStyle::Marker
                            {
                                trigger_brush_sound(engine_view);
                            }
                        }

                        PenProgress::InProgress
                    }
                    BuilderProgress::EmitContinue(segments) => {
                        #[cfg(feature = "ui")]
                        {
                            if engine_view.config.pens_config.brush_config.style
                                != BrushStyle::Marker
                            {
                                trigger_brush_sound(engine_view);
                            }
                        }

                        let n_segments = segments.len();

                        if n_segments != 0 {
                            if let Some(Stroke::BrushStroke(brushstroke)) =
                                engine_view.store.get_stroke_mut(*current_stroke_key)
                            {
                                brushstroke.extend_w_segments(segments);
                                widget_flags.store_modified = true;
                            }

                            engine_view.store.append_rendering_last_segments(
                                engine_view.tasks_tx.clone(),
                                *current_stroke_key,
                                n_segments,
                                engine_view.camera.viewport(),
                                engine_view.camera.image_scale(),
                            );
                        }

                        PenProgress::InProgress
                    }
                    BuilderProgress::Finished(segments) => {
                        let n_segments = segments.len();

                        if n_segments != 0 {
                            if let Some(Stroke::BrushStroke(brushstroke)) =
                                engine_view.store.get_stroke_mut(*current_stroke_key)
                            {
                                brushstroke.extend_w_segments(segments);
                                widget_flags.store_modified = true;
                            }

                            engine_view.store.append_rendering_last_segments(
                                engine_view.tasks_tx.clone(),
                                *current_stroke_key,
                                n_segments,
                                engine_view.camera.viewport(),
                                engine_view.camera.image_scale(),
                            );
                        }

                        if let Some(Stroke::BrushStroke(brushstroke)) =
                            engine_view.store.get_stroke_mut(*current_stroke_key)
                        {
                            brushstroke.style = engine_view
                                .config
                                .pens_config
                                .brush_config
                                .style_for_current_options();
                        }

                        Self::smooth_stroke(*current_stroke_key, engine_view);

                        // Finish up the last stroke
                        engine_view
                            .store
                            .update_geometry_for_stroke(*current_stroke_key);
                        engine_view.store.regenerate_rendering_for_stroke_threaded(
                            engine_view.tasks_tx.clone(),
                            *current_stroke_key,
                            engine_view.camera.viewport(),
                            engine_view.camera.image_scale(),
                        );
                        widget_flags |= engine_view
                            .document
                            .resize_autoexpand(engine_view.store, engine_view.camera);

                        let finished_key = *current_stroke_key;
                        self.state = BrushState::Idle;

                        widget_flags |= engine_view.store.record(Instant::now());
                        widget_flags.store_modified = true;

                        if engine_view.config.pens_config.brush_config.style != BrushStyle::Marker {
                            self.select_offer = SelectOffer::detect(finished_key, engine_view);
                        }

                        PenProgress::Finished
                    }
                };

                EventResult {
                    handled,
                    propagate,
                    progress,
                }
            }
        };

        (event_result, widget_flags)
    }
}

impl DrawableOnDoc for Brush {
    fn bounds_on_doc(&self, engine_view: &EngineView) -> Option<Aabb> {
        let style = engine_view
            .config
            .pens_config
            .brush_config
            .style_for_current_options();

        match &self.state {
            BrushState::Idle => self
                .select_offer
                .as_ref()
                .map(|offer| offer.button_bounds(engine_view.camera.total_zoom())),
            BrushState::Drawing { path_builder, .. } => {
                path_builder.bounds(&style, engine_view.camera.zoom())
            }
        }
    }

    fn draw_on_doc(
        &self,
        cx: &mut piet_cairo::CairoRenderContext,
        engine_view: &EngineView,
    ) -> anyhow::Result<()> {
        cx.save().map_err(|e| anyhow::anyhow!("{e:?}"))?;

        match &self.state {
            BrushState::Idle => {
                if let Some(offer) = &self.select_offer {
                    offer.draw(cx, engine_view.camera.total_zoom())?;
                }
            }
            BrushState::Drawing {
                hold: HoldState {
                    snapped: Some(_), ..
                },
                ..
            } => {
                // The stroke was replaced by a shape, the builder preview is outdated.
            }
            BrushState::Drawing {
                path_builder,
                preview_style,
                ..
            } => {
                match engine_view.config.pens_config.brush_config.style {
                    BrushStyle::Marker => {
                        // Don't draw the marker, as the pen would render on top of other strokes, while the stroke itself would render underneath them.
                    }
                    BrushStyle::Solid | BrushStyle::Textured => {
                        path_builder.draw_styled(
                            cx,
                            preview_style,
                            engine_view.camera.total_zoom(),
                        );
                    }
                }
            }
        }

        cx.restore().map_err(|e| anyhow::anyhow!("{e:?}"))?;
        Ok(())
    }
}

impl Brush {
    const INPUT_OVERSHOOT: f64 = 30.0;

    /// Take the strokes that should be selected after the user accepted the "select" offer.
    pub(crate) fn take_select_request(&mut self) -> Option<Vec<StrokeKey>> {
        self.select_request.take()
    }

    /// Handle an event while the "select" offer for a loop is shown.
    ///
    /// Returns `None` when the event should be handled as usual.
    fn handle_select_offer_event(
        &mut self,
        event: &PenEvent,
        engine_view: &mut EngineViewMut,
        widget_flags: &mut WidgetFlags,
    ) -> Option<EventResult<PenProgress>> {
        let offer = self.select_offer.as_mut()?;
        let total_zoom = engine_view.camera.total_zoom();
        let swallowed = EventResult {
            handled: true,
            propagate: EventPropagation::Stop,
            progress: PenProgress::InProgress,
        };

        match event {
            PenEvent::Down { element, .. } => {
                if offer.tapping {
                    return Some(swallowed);
                }
                if offer.hits(element.pos, total_zoom) {
                    offer.tapping = true;
                    widget_flags.redraw = true;
                    return Some(swallowed);
                }
                // Writing on: the loop stays as ink.
                self.select_offer = None;
                widget_flags.redraw = true;
                None
            }
            PenEvent::Up { element, .. } => {
                if !offer.tapping {
                    return None;
                }
                let offer = self.select_offer.take()?;
                widget_flags.redraw = true;
                if !offer.hits(element.pos, total_zoom) || !offer.is_valid(&engine_view.as_im()) {
                    return Some(EventResult {
                        progress: PenProgress::Finished,
                        ..swallowed
                    });
                }
                let selection = offer.accept(engine_view);
                widget_flags.store_modified = true;
                *widget_flags |= engine_view.store.record(Instant::now());
                if !selection.is_empty() {
                    self.select_request = Some(selection);
                }
                Some(swallowed)
            }
            PenEvent::Cancel => {
                self.select_offer = None;
                widget_flags.redraw = true;
                None
            }
            PenEvent::Proximity { .. } | PenEvent::KeyPressed { .. } | PenEvent::Text { .. } => {
                None
            }
        }
    }
    /// How far the pen may move (in surface pixels) while still counting as held still.
    const HOLD_TOLERANCE_SURFACE: f64 = 6.0;

    /// Check whether the pen was held still long enough, and if it was, turn the current stroke into a shape.
    fn handle_hold(&mut self, engine_view: &mut EngineViewMut) {
        let BrushState::Drawing {
            current_stroke_key,
            hold,
            ..
        } = &mut self.state
        else {
            return;
        };
        let brush_config = &engine_view.config.pens_config.brush_config;
        if !brush_config.shape_recognition || hold.checked || hold.snapped.is_some() {
            return;
        }
        if hold.since.elapsed() < brush_config.shape_recognition_hold_duration() {
            engine_view.animation.claim_frame();
            return;
        }
        hold.checked = true;

        let Some(Stroke::BrushStroke(brushstroke)) =
            engine_view.store.get_stroke_ref(*current_stroke_key)
        else {
            return;
        };
        let elements = brushstroke.path.clone().into_elements();
        let mut points: Vec<Vector2> = elements.iter().map(|e| e.pos).collect();
        points.push(hold.last_pos);

        let (mins, maxs) = points.iter().fold(
            (
                Vector2::splat(f64::INFINITY),
                Vector2::splat(f64::NEG_INFINITY),
            ),
            |(mins, maxs), p| (mins.min(*p), maxs.max(*p)),
        );
        if (maxs - mins).length() * engine_view.camera.total_zoom()
            < shaperecognition::MIN_SIZE_SURFACE
        {
            return;
        }
        let Some(shape) = shaperecognition::recognize(&points) else {
            return;
        };
        let pressure = if elements.is_empty() {
            Element::PRESSURE_DEFAULT
        } else {
            elements.iter().map(|e| e.pressure).sum::<f64>() / elements.len() as f64
        };
        tracing::debug!("Hold to shape: recognized {}", shape.kind_name());

        Self::replace_stroke_w_shape(*current_stroke_key, &shape, pressure, engine_view);
        hold.pressure = pressure;
        hold.snapped = Some(ShapeDrag::new(&shape, hold.last_pos));
    }

    /// Smooth out the jitter of the finished stroke, depending on the configured smoothing level.
    fn smooth_stroke(key: StrokeKey, engine_view: &mut EngineViewMut) {
        let Some(sigma) = engine_view
            .config
            .pens_config
            .brush_config
            .smoothing_sigma(engine_view.camera.total_zoom())
        else {
            return;
        };
        let Some(Stroke::BrushStroke(brushstroke)) = engine_view.store.get_stroke_mut(key) else {
            return;
        };
        let elements = brushstroke.path.clone().into_elements();
        if elements.len() < 3 {
            return;
        }
        let smoothed = handwriting::smooth_elements(&elements, sigma);
        if let Some(path) = handwriting::smooth_path_from_elements(&smoothed) {
            brushstroke.replace_path(path);
        }
    }

    fn replace_stroke_w_shape(
        key: StrokeKey,
        shape: &RecognizedShape,
        pressure: f64,
        engine_view: &mut EngineViewMut,
    ) {
        let Some(path) = PenPath::try_from_elements(
            shape
                .outline()
                .into_iter()
                .map(|pos| Element::new(pos, pressure)),
        ) else {
            return;
        };
        if let Some(Stroke::BrushStroke(brushstroke)) = engine_view.store.get_stroke_mut(key) {
            brushstroke.replace_path(path);
        }
        engine_view.store.update_geometry_for_stroke(key);
        engine_view.store.regenerate_rendering_for_stroke(
            key,
            engine_view.camera.viewport(),
            engine_view.camera.image_scale(),
        );
    }

    /// Apply the final style, render and record the finished stroke.
    fn finish_stroke(key: StrokeKey, engine_view: &mut EngineViewMut) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();

        if let Some(Stroke::BrushStroke(brushstroke)) = engine_view.store.get_stroke_mut(key) {
            brushstroke.style = engine_view
                .config
                .pens_config
                .brush_config
                .style_for_current_options();
        }
        engine_view.store.update_geometry_for_stroke(key);
        engine_view.store.regenerate_rendering_for_stroke_threaded(
            engine_view.tasks_tx.clone(),
            key,
            engine_view.camera.viewport(),
            engine_view.camera.image_scale(),
        );
        widget_flags |= engine_view
            .document
            .resize_autoexpand(engine_view.store, engine_view.camera);
        widget_flags |= engine_view.store.record(Instant::now());
        widget_flags.store_modified = true;

        widget_flags
    }

    fn get_preview_style(engine_view: &EngineView) -> Style {
        let mut style = engine_view
            .config
            .pens_config
            .brush_config
            .style_for_current_options();

        if let Some(mut stroke_color) = style.stroke_color() {
            stroke_color.a = 1.0;
            style.set_stroke_color(stroke_color);
        }

        style
    }
}

#[cfg(feature = "ui")]
fn play_marker_sound(engine_view: &mut EngineViewMut) {
    if let Some(audioplayer) = engine_view.audioplayer {
        audioplayer.play_random_marker_sound();
    }
}

#[cfg(feature = "ui")]
fn trigger_brush_sound(engine_view: &mut EngineViewMut) {
    if let Some(audioplayer) = engine_view.audioplayer.as_mut() {
        audioplayer.trigger_random_brush_sound();
    }
}

fn new_builder(
    builder_type: PenPathBuilderType,
    element: Element,
    now: Instant,
) -> Box<dyn Buildable<Emit = Segment>> {
    match builder_type {
        PenPathBuilderType::Simple => Box::new(PenPathSimpleBuilder::start(element, now)),
        PenPathBuilderType::Curved => Box::new(PenPathCurvedBuilder::start(element, now)),
        PenPathBuilderType::Modeled => Box::new(PenPathModeledBuilder::start(element, now)),
    }
}
