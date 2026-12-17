// Imports
use super::RnCanvas;
use crate::{RnAppWindow, RnCanvasWrapper};
use gtk4::{Native, gdk, glib, graphene, prelude::*};
use p2d::math::Vector2;
use rnote_compose::penevent::{KeyboardKey, ModifierKey, PenEvent, PenState, ShortcutKey};
use rnote_compose::penpath::Element;
use rnote_engine::WidgetFlags;
use rnote_engine::engine::PdfLinkAction;
use rnote_engine::ext::EventPropagationExt;
use rnote_engine::ext::GraphenePointExt;
use rnote_engine::pens::PenMode;
use rnote_engine::pens::PenStyle;
use rnote_engine::pens::penholder::BacklogPolicy;
use rnote_engine::strokes::resize::ImageSizeOption;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::time::{Duration, Instant};
use tracing::trace;

/// How far the pen may move during a tap on a link, in pixels on the screen.
const LINK_TAP_MAX_MOVE_PX: f64 = 12.0;
/// How long a tap on a link may take.
const LINK_TAP_MAX_DURATION: Duration = Duration::from_millis(600);

/// A pen that was put down on a link of a PDF page. Its events are held back until it is clear whether this is a
/// tap (follow the link) or the start of writing (replay the events).
struct LinkTap {
    start: Vector2,
    started: Instant,
    action: PdfLinkAction,
    held: Vec<(PenEvent, Option<PenMode>, Instant)>,
}

enum LinkTapOutcome {
    Dispatch(Vec<(PenEvent, Option<PenMode>, Instant)>),
    Follow(PdfLinkAction),
}

thread_local! {
    static LINK_TAP: std::cell::RefCell<Option<LinkTap>> = const { std::cell::RefCell::new(None) };
    static PEN_IS_DOWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Decides what happens with a pen event with regard to links on PDF pages.
fn link_tap_filter(
    canvas: &RnCanvas,
    pen_event: PenEvent,
    pen_mode: Option<PenMode>,
    event_time: Instant,
) -> LinkTapOutcome {
    let is_down = matches!(pen_event, PenEvent::Down { .. });
    let was_down = PEN_IS_DOWN.with(|d| d.replace(is_down));
    let pos = match &pen_event {
        PenEvent::Down { element, .. }
        | PenEvent::Up { element, .. }
        | PenEvent::Proximity { element, .. } => element.pos,
        _ => return LinkTapOutcome::Dispatch(vec![(pen_event, pen_mode, event_time)]),
    };

    let Some(mut tap) = LINK_TAP.with(|t| t.borrow_mut().take()) else {
        // A new touch down on a link starts a possible tap.
        if is_down && !was_down && pen_mode != Some(PenMode::Eraser) {
            let engine = canvas.engine_ref();
            if engine.current_pen_style_w_override() != PenStyle::Eraser
                && let Some(action) = engine.pdf_link_at(pos)
            {
                drop(engine);
                LINK_TAP.with(|t| {
                    t.replace(Some(LinkTap {
                        start: pos,
                        started: event_time,
                        action,
                        held: vec![(pen_event, pen_mode, event_time)],
                    }))
                });
                return LinkTapOutcome::Dispatch(vec![]);
            }
        }
        return LinkTapOutcome::Dispatch(vec![(pen_event, pen_mode, event_time)]);
    };

    let zoom = canvas.engine_ref().camera.total_zoom();
    let moved_px = (pos - tap.start).length() * zoom;
    let in_time = event_time.saturating_duration_since(tap.started) <= LINK_TAP_MAX_DURATION;
    if moved_px > LINK_TAP_MAX_MOVE_PX || !in_time {
        // Not a tap: hand over everything that was held back.
        tap.held.push((pen_event, pen_mode, event_time));
        return LinkTapOutcome::Dispatch(tap.held);
    }
    if is_down {
        tap.held.push((pen_event, pen_mode, event_time));
        LINK_TAP.with(|t| t.replace(Some(tap)));
        return LinkTapOutcome::Dispatch(vec![]);
    }
    // Lifted quickly and without moving: a tap.
    LinkTapOutcome::Follow(tap.action)
}

/// Follows a link of a PDF page: scrolls to the target or opens the address outside the app.
pub(crate) fn follow_pdf_link(canvas: &RnCanvas, action: PdfLinkAction) -> WidgetFlags {
    match action {
        PdfLinkAction::GoTo(pos) => canvas.engine_mut().scroll_to_doc_pos(pos),
        PdfLinkAction::OpenUri(uri) => {
            let window = canvas.root().and_downcast::<gtk4::Window>();
            gtk4::UriLauncher::new(&uri).launch(
                window.as_ref(),
                gtk4::gio::Cancellable::NONE,
                move |res| {
                    if let Err(e) = res {
                        tracing::error!("Opening link '{uri}' failed, Err: {e:?}");
                    }
                },
            );
            WidgetFlags::default()
        }
    }
}

/// A stylus input that was detected, shown in the settings to help with setting up the pen buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DetectedPenInput {
    Tip,
    /// The eraser tool, reported for the eraser end of a pen, and on Windows usually also for the upper pen button.
    Eraser,
    /// A pen button reported as gdk button.
    Button(u32),
}

thread_local! {
    static LAST_PEN_INPUT: std::cell::Cell<Option<DetectedPenInput>> = const { std::cell::Cell::new(None) };
}

/// The most recently detected stylus input.
pub(crate) fn last_detected_pen_input() -> Option<DetectedPenInput> {
    LAST_PEN_INPUT.with(|c| c.get())
}

thread_local! {
    /// The canvas in the other half of the split view that a dragged selection is currently over.
    static SELECTION_DROP_TARGET: RefCell<Option<RnCanvas>> = const { RefCell::new(None) };
    /// The last pen position (document coordinates of the dragging canvas) while dragging a selection.
    static SELECTION_DRAG_POS: Cell<Option<Vector2>> = const { Cell::new(None) };
}

/// A canvas in the other half of the split view that a selection can be dropped on.
struct SelectionDropTarget {
    canvas: RnCanvas,
    /// The pointer position in the target canvas widget coordinates.
    widget_pos: Vector2,
    /// Whether the target is in the right half of the split view.
    is_split: bool,
}

/// Find the canvas in the other half of the split view, when the event is located above it.
fn selection_drop_target(canvas: &RnCanvas, event: &gdk::Event) -> Option<SelectionDropTarget> {
    let appwindow = canvas.root()?.downcast::<RnAppWindow>().ok()?;
    let overlays = appwindow.overlays();
    if !overlays.split_shown() {
        return None;
    }
    let native = Native::for_surface(&event.surface()?)?;
    let (surface_trans_x, surface_trans_y) = native.surface_transform();
    let (x, y) = event.position()?;
    let point = graphene::Point::new((x - surface_trans_x) as f32, (y - surface_trans_y) as f32);

    // As long as the pen is above the own document, it is a regular move.
    let above_own_canvas = native
        .compute_point(canvas, &point)
        .is_some_and(|p| canvas.contains(p.x() as f64, p.y() as f64));
    if above_own_canvas {
        return None;
    }
    for (i, tabview) in overlays.tabviews().iter().enumerate() {
        let Some(page) = tabview.selected_page() else {
            continue;
        };
        let Ok(wrapper) = page.child().downcast::<RnCanvasWrapper>() else {
            continue;
        };
        let target = wrapper.canvas();
        if target == *canvas {
            continue;
        }
        let Some(p) = native.compute_point(&target, &point) else {
            continue;
        };
        if target.contains(p.x() as f64, p.y() as f64) {
            return Some(SelectionDropTarget {
                canvas: target,
                widget_pos: p.to_p2d_vec(),
                is_split: i == 1,
            });
        }
    }
    None
}

/// Highlight the canvas that a dragged selection would be dropped on.
fn set_selection_drop_highlight(target: Option<&RnCanvas>) {
    SELECTION_DROP_TARGET.with(|current| {
        let mut current = current.borrow_mut();
        if current.as_ref() == target {
            return;
        }
        if let Some(old) = current.take() {
            old.remove_css_class("selection-drop-target");
        }
        if let Some(target) = target {
            target.add_css_class("selection-drop-target");
            *current = Some(target.clone());
        }
    });
}

/// Move the selection of `source` into the document of the other half of the split view.
fn move_selection_to_other_document(source: &RnCanvas, target: SelectionDropTarget) {
    let Some((content, bounds, widget_flags)) = source.engine_mut().take_selection() else {
        return;
    };
    source.emit_handle_widget_flags(widget_flags);

    // Keep the spot where the selection was grabbed under the pen.
    let grab_offset = SELECTION_DRAG_POS
        .with(|p| p.get())
        .map(|pos| (pos - bounds.mins).clamp(Vector2::ZERO, bounds.extents()))
        .unwrap_or(bounds.extents() * 0.5);

    if let Some(appwindow) = source.root().and_then(|r| r.downcast::<RnAppWindow>().ok()) {
        appwindow
            .overlays()
            .set_split_active(target.is_split, &appwindow);
    }

    let target_canvas = target.canvas;
    let pos = target_canvas
        .engine_ref()
        .camera
        .transform()
        .inverse()
        .transform_point2(target.widget_pos)
        - grab_offset;
    let widget_flags = target_canvas.engine_mut().insert_stroke_content(
        content,
        pos,
        ImageSizeOption::RespectOriginalSize,
    );
    target_canvas.emit_handle_widget_flags(widget_flags);
    target_canvas.grab_focus();
}

fn record_pen_input(input: DetectedPenInput) {
    LAST_PEN_INPUT.with(|c| c.set(Some(input)));
}

/// Handles a pointer controller event.
///
/// Returns:
/// - the propagation of the event, which is `glib::Propagation::Stop` when the event
///   should be inhibited from propagating
/// - the new pen state
/// - whether a stylus input session is active
pub(crate) fn handle_pointer_controller_event(
    canvas: &RnCanvas,
    event: &gdk::Event,
    mut pen_state: PenState,
    mut stylus_active: bool,
) -> (glib::Propagation, PenState, bool) {
    let now = Instant::now();
    let mut widget_flags = WidgetFlags::default();
    let touch_drawing = canvas.touch_drawing();
    let gdk_event_type = event.event_type();
    let gdk_modifiers = event.modifier_state();
    let _gdk_device = event.device().unwrap();
    let backlog_policy = canvas.engine_ref().penholder.backlog_policy();
    let is_stylus = event_is_stylus(event);

    //std::thread::sleep(std::time::Duration::from_millis(100));
    //super::input::debug_gdk_event(event);

    if reject_pointer_input(event, touch_drawing) {
        return (glib::Propagation::Proceed, pen_state, stylus_active);
    }

    // GTK can deliver mouse motion events while a stylus is hovering or drawing.
    // They must not reuse the stylus state, otherwise the pen position jumps to
    // the last mouse position and generates an unwanted pen event.
    if is_stylus {
        stylus_active = gdk_event_type != gdk::EventType::ProximityOut;
    } else if stylus_active {
        // A deliberate mouse click hands control back to the mouse.
        match gdk_event_type {
            gdk::EventType::ButtonPress | gdk::EventType::ButtonRelease => {
                stylus_active = false;
            }
            _ => return (glib::Propagation::Proceed, pen_state, stylus_active),
        }
    }

    let mut handle_pen_event = false;
    let mut propagation = glib::Propagation::Proceed;
    let mut link_action: Option<PdfLinkAction> = None;

    match gdk_event_type {
        gdk::EventType::MotionNotify => {
            trace!(
                "canvas event MotionNotify - gdk_modifiers: {gdk_modifiers:?}, is_stylus: {is_stylus}"
            );
            handle_pen_event = true;

            if is_stylus {
                // like in gtk4 'gesturestylus.c:120' stylus proximity is detected this way,
                // in case ProximityIn & ProximityOut is not reported.
                if gdk_modifiers.contains(gdk::ModifierType::BUTTON1_MASK) {
                    pen_state = PenState::Down;
                } else {
                    pen_state = PenState::Proximity;
                }
            }
        }
        gdk::EventType::ButtonPress => {
            let button_event = event.downcast_ref::<gdk::ButtonEvent>().unwrap();
            let gdk_button = button_event.button();
            let mut handle_shortcut_key = false;

            trace!("canvas event ButtonPress - gdk_button: {gdk_button}, is_stylus: {is_stylus}");

            if is_stylus {
                let eraser_tool = retrieve_pen_mode(event) == Some(PenMode::Eraser);
                record_pen_input(match gdk_button {
                    _ if eraser_tool => DetectedPenInput::Eraser,
                    gdk::BUTTON_PRIMARY => DetectedPenInput::Tip,
                    button => DetectedPenInput::Button(button),
                });

                if gdk_button == gdk::BUTTON_PRIMARY
                    || gdk_button == gdk::BUTTON_SECONDARY
                    || gdk_button == gdk::BUTTON_MIDDLE
                {
                    handle_pen_event = true;
                    handle_shortcut_key = true;
                }
            } else {
                #[allow(clippy::collapsible_else_if)]
                if gdk_button == gdk::BUTTON_PRIMARY || gdk_button == gdk::BUTTON_SECONDARY {
                    handle_pen_event = true;
                    handle_shortcut_key = true;
                    pen_state = PenState::Down;
                }
            }

            if handle_shortcut_key {
                let shortcut_key = retrieve_button_shortcut_key(gdk_button, is_stylus);

                if let Some(shortcut_key) = shortcut_key {
                    let (ep, wf) = canvas
                        .engine_mut()
                        .handle_pressed_shortcut_key(shortcut_key, now);
                    widget_flags |= wf;
                    propagation = ep.into_glib();
                }
            }
        }
        gdk::EventType::ButtonRelease => {
            let button_event = event.downcast_ref::<gdk::ButtonEvent>().unwrap();
            let gdk_button = button_event.button();

            trace!("canvas event ButtonRelease - gdk_button: {gdk_button}, is_stylus: {is_stylus}");

            if is_stylus {
                if gdk_button == gdk::BUTTON_PRIMARY
                    || gdk_button == gdk::BUTTON_SECONDARY
                    || gdk_button == gdk::BUTTON_MIDDLE
                {
                    handle_pen_event = true;
                }

                // again, this is the method to detect proximity on stylus.
                if gdk_button == gdk::BUTTON_PRIMARY {
                    pen_state = PenState::Up;
                } else {
                    // Workaround for https://github.com/flxzt/rnote/issues/785
                    // On window only one button release event is sent when the
                    // pen leaves the screen, and if the button is pressed this
                    // is not a gdk::BUTTON_PRIMARY
                    #[allow(clippy::collapsible_else_if)]
                    if cfg!(target_os = "windows") {
                        pen_state = PenState::Up;
                    } else {
                        pen_state = PenState::Proximity;
                    }
                }
            } else {
                #[allow(clippy::collapsible_else_if)]
                if gdk_button == gdk::BUTTON_PRIMARY || gdk_button == gdk::BUTTON_SECONDARY {
                    pen_state = PenState::Up;
                    handle_pen_event = true;
                }
            };
        }
        gdk::EventType::ProximityIn => {
            pen_state = PenState::Proximity;
            handle_pen_event = true;
        }
        gdk::EventType::ProximityOut => {
            pen_state = PenState::Up;
            handle_pen_event = true;
        }
        // We early-returned when detecting touch input and touch-drawing is not enabled,
        // so it is fine to always handle it here.
        gdk::EventType::TouchBegin => {
            pen_state = PenState::Down;
            handle_pen_event = true;
        }
        gdk::EventType::TouchUpdate => {
            pen_state = PenState::Down;
            handle_pen_event = true;
        }
        gdk::EventType::TouchEnd => {
            pen_state = PenState::Up;
            handle_pen_event = true;
        }
        gdk::EventType::TouchCancel => {
            pen_state = PenState::Up;
            handle_pen_event = true;
        }
        _ => {}
    };

    // Dragging a selection into the other half of the split view moves it into that document.
    let dragging_selection =
        handle_pen_event && canvas.engine_ref().penholder.is_dragging_selection();
    let drop_target = if dragging_selection {
        selection_drop_target(canvas, event)
    } else {
        None
    };
    set_selection_drop_highlight(drop_target.as_ref().map(|t| &t.canvas));
    if drop_target.is_some() && pen_state != PenState::Up {
        // Above the other document the selection waits at the edge of its own document.
        canvas.emit_handle_widget_flags(widget_flags);
        return (glib::Propagation::Stop, pen_state, stylus_active);
    }

    if handle_pen_event {
        let Some(elements) = retrieve_pointer_elements(canvas, now, event, backlog_policy) else {
            return (glib::Propagation::Proceed, pen_state, stylus_active);
        };
        let modifier_keys = retrieve_modifier_keys(event.modifier_state());
        let pen_mode = retrieve_pen_mode(event);

        for (element, event_time) in elements {
            trace!(?element, ?pen_state, ?modifier_keys, ?pen_mode, event_time_delta=?now.duration_since(event_time), msg="handle pen event element");

            // Workaround for https://github.com/flxzt/rnote/issues/785
            // only one event is sent when the pen approaches the screen
            // on Windows whereas rnote expects 2 (switch to proximity
            // then down). This forces the pen to be down when on the
            // screen
            #[cfg(target_os = "windows")]
            {
                if element.pressure > 0.0 && is_stylus {
                    pen_state = PenState::Down;
                }
            }

            let pen_event = match pen_state {
                PenState::Up => PenEvent::Up {
                    element,
                    modifier_keys: modifier_keys.clone(),
                },
                PenState::Proximity => PenEvent::Proximity {
                    element,
                    modifier_keys: modifier_keys.clone(),
                },
                PenState::Down => PenEvent::Down {
                    element,
                    modifier_keys: modifier_keys.clone(),
                },
            };

            // Tapping a link on a PDF page follows it instead of drawing a dot.
            let to_dispatch = match link_tap_filter(canvas, pen_event, pen_mode, event_time) {
                LinkTapOutcome::Dispatch(events) => events,
                LinkTapOutcome::Follow(action) => {
                    link_action = Some(action);
                    vec![]
                }
            };
            for (pen_event, pen_mode, event_time) in to_dispatch {
                match &pen_event {
                    PenEvent::Down { element, .. } => {
                        canvas.grab_focus();
                        canvas.enable_drawing_cursor(true);
                        let drag_pos = dragging_selection.then_some(element.pos);
                        SELECTION_DRAG_POS.with(|p| p.set(drag_pos));
                    }
                    _ => canvas.enable_drawing_cursor(false),
                }
                let (ep, wf) = canvas
                    .engine_mut()
                    .handle_pen_event(pen_event, pen_mode, event_time);
                widget_flags |= wf;
                propagation = ep.into_glib();
            }
        }
    }

    if let Some(action) = link_action {
        // The tap is used up by the link.
        propagation = glib::Propagation::Stop;
        widget_flags |= follow_pdf_link(canvas, action);
    }

    canvas.emit_handle_widget_flags(widget_flags);

    if let Some(target) = drop_target {
        // The selection was released above the other document.
        set_selection_drop_highlight(None);
        move_selection_to_other_document(canvas, target);
        SELECTION_DRAG_POS.with(|p| p.set(None));
        propagation = glib::Propagation::Stop;
    }

    (propagation, pen_state, stylus_active)
}

pub(crate) fn handle_key_controller_key_pressed(
    canvas: &RnCanvas,
    gdk_key: gdk::Key,
    gdk_modifiers: gdk::ModifierType,
) -> glib::Propagation {
    trace!("canvas event key pressed - gdk_key: {gdk_key:?}, gdk_modifiers: {gdk_modifiers:?}");
    canvas.grab_focus();

    let now = Instant::now();
    let keyboard_key = retrieve_keyboard_key(gdk_key);
    let modifier_keys = retrieve_modifier_keys(gdk_modifiers);
    let shortcut_key = retrieve_keyboard_shortcut_key(gdk_key, gdk_modifiers);

    let (propagation, widget_flags) = if let Some(shortcut_key) = shortcut_key {
        canvas
            .engine_mut()
            .handle_pressed_shortcut_key(shortcut_key, now)
    } else {
        canvas.engine_mut().handle_pen_event(
            PenEvent::KeyPressed {
                keyboard_key,
                modifier_keys,
            },
            None,
            now,
        )
    };

    canvas.emit_handle_widget_flags(widget_flags);
    propagation.into_glib()
}

pub(crate) fn handle_key_controller_key_released(
    _canvas: &RnCanvas,
    gdk_key: gdk::Key,
    gdk_modifiers: gdk::ModifierType,
) {
    trace!("canvas event key released - gdk_key: {gdk_key:?}, gdk_modifiers: {gdk_modifiers:?}");
}

pub(crate) fn handle_imcontext_text_commit(canvas: &RnCanvas, text: &str) {
    let now = Instant::now();

    let (_ep, widget_flags) = canvas.engine_mut().handle_pen_event(
        PenEvent::Text {
            text: text.to_string(),
        },
        None,
        now,
    );
    canvas.emit_handle_widget_flags(widget_flags);
}

#[allow(unused)]
fn trace_gdk_event(event: &gdk::Event) {
    let pos = event
        .position()
        .map(|(x, y)| format!("x: {x:.1}, y: {y:.1}"));
    trace!(
        msg="Gdk event",
        pos=?pos,
        device=?event.device(),
        modifier=?event.modifier_state(),
        event_type=?event.event_type(),
        tool_type=?event.device_tool().map(|t| t.tool_type()),
        input_source=?event.device().map(|d| d.source())
    );
}

/// Returns true if input should be rejected
pub(crate) fn reject_pointer_input(event: &gdk::Event, touch_drawing: bool) -> bool {
    if touch_drawing {
        if event.device().unwrap().num_touches() > 1 {
            return true;
        }
    } else {
        let event_type = event.event_type();
        if event.is_pointer_emulated()
            || event_type == gdk::EventType::TouchBegin
            || event_type == gdk::EventType::TouchUpdate
            || event_type == gdk::EventType::TouchEnd
            || event_type == gdk::EventType::TouchCancel
        {
            return true;
        }
    }
    false
}

fn event_is_stylus(event: &gdk::Event) -> bool {
    // As in gtk4 'gtkgesturestylus.c:106' we detect if the pointer is a stylus when it has a device tool
    event.device_tool().is_some()
}

fn retrieve_pointer_elements(
    canvas: &RnCanvas,
    now: Instant,
    event: &gdk::Event,
    backlog_policy: BacklogPolicy,
) -> Option<Vec<(Element, Instant)>> {
    // Retrieve the transform directly from the event, just like in `gtkgesturestylus.c`'s `get_backlog()`
    let event_native = Native::for_surface(&event.surface()?)?;
    let (surface_trans_x, surface_trans_y) = event_native.surface_transform();
    // retrieving the pressure only works when the event has a device tool (== is a stylus),
    // else we get SIGSEGV when trying to access (TODO: report this to gtk-rs)
    let is_stylus = event_is_stylus(event);
    let event_time = event.time();

    let mut elements = Vec::with_capacity(1);

    // Transforms the pos given in surface coordinate space to the canvas document coordinate space
    let transform_pos = |pos: Vector2| -> Vector2 {
        event_native
            .compute_point(
                canvas,
                &graphene::Point::from_p2d_vec(
                    pos - Vector2::new(surface_trans_x, surface_trans_y),
                ),
            )
            .map(|p| {
                canvas
                    .engine_ref()
                    .camera
                    .transform()
                    .inverse()
                    .transform_point2(p.to_p2d_vec())
            })
            .unwrap()
    };

    if event.event_type() == gdk::EventType::MotionNotify
        && backlog_policy != BacklogPolicy::Disable
    {
        let mut prev_delta = Duration::ZERO;

        let mut entries = vec![];
        for entry in event.history().into_iter().rev() {
            let available_axes = entry.flags();
            if !(available_axes.contains(gdk::AxisFlags::X)
                && available_axes.contains(gdk::AxisFlags::Y))
            {
                continue;
            }

            let entry_delta = Duration::from_millis(event_time.saturating_sub(entry.time()) as u64);
            let Some(entry_time) = now.checked_sub(entry_delta) else {
                continue;
            };

            if let BacklogPolicy::Limit(delta_limit) = backlog_policy {
                // We go back in time, so `entry_delta` will increase
                //
                // If the backlog input rate is higher than the limit, filter it out
                if entry_delta.saturating_sub(prev_delta) < delta_limit {
                    continue;
                }
            }
            prev_delta = entry_delta;

            let axes = entry.axes();
            let pos = transform_pos(Vector2::new(
                axes[crate::utils::axis_use_idx(gdk::AxisUse::X)],
                axes[crate::utils::axis_use_idx(gdk::AxisUse::Y)],
            ));
            let pressure = if is_stylus {
                axes[crate::utils::axis_use_idx(gdk::AxisUse::Pressure)]
            } else {
                Element::PRESSURE_DEFAULT
            };

            entries.push((Element::new(pos, pressure), entry_time));
        }

        elements.extend(entries.into_iter().rev());
    }

    let pos = event
        .position()
        .map(|(x, y)| transform_pos(Vector2::new(x, y)))?;

    let pressure = if is_stylus {
        event.axis(gdk::AxisUse::Pressure).unwrap()
    } else {
        Element::PRESSURE_DEFAULT
    };

    elements.push((Element::new(pos, pressure), now));

    Some(elements)
}

pub(crate) fn retrieve_button_shortcut_key(
    gdk_button: u32,
    is_stylus: bool,
) -> Option<ShortcutKey> {
    match (is_stylus, gdk_button) {
        (_, gdk::BUTTON_PRIMARY) => None,
        (false, gdk::BUTTON_SECONDARY) => Some(ShortcutKey::MouseSecondaryButton),
        (true, gdk::BUTTON_SECONDARY) => Some(ShortcutKey::StylusPrimaryButton),
        (true, gdk::BUTTON_MIDDLE) => Some(ShortcutKey::StylusSecondaryButton),
        (_, _) => None,
    }
}

pub(crate) fn retrieve_modifier_keys(modifier: gdk::ModifierType) -> HashSet<ModifierKey> {
    let mut keys = HashSet::new();

    if modifier.contains(gdk::ModifierType::SHIFT_MASK) {
        keys.insert(ModifierKey::KeyboardShift);
    }
    if modifier.contains(gdk::ModifierType::CONTROL_MASK) {
        keys.insert(ModifierKey::KeyboardCtrl);
    }
    if modifier.contains(gdk::ModifierType::ALT_MASK) {
        keys.insert(ModifierKey::KeyboardAlt);
    }

    keys
}

fn retrieve_pen_mode(event: &gdk::Event) -> Option<PenMode> {
    let device_tool = event.device_tool()?;
    match device_tool.tool_type() {
        gdk::DeviceToolType::Pen => Some(PenMode::Pen),
        gdk::DeviceToolType::Eraser => Some(PenMode::Eraser),
        _ => None,
    }
}

pub(crate) fn retrieve_keyboard_shortcut_key(
    gdk_key: gdk::Key,
    modifier: gdk::ModifierType,
) -> Option<ShortcutKey> {
    match gdk_key {
        gdk::Key::space if modifier.contains(gdk::ModifierType::CONTROL_MASK) => {
            Some(ShortcutKey::KeyboardCtrlSpace)
        }
        _ => None,
    }
}

pub(crate) fn retrieve_keyboard_key(gdk_key: gdk::Key) -> KeyboardKey {
    if let Some(keychar) = gdk_key.to_unicode() {
        KeyboardKey::Unicode(keychar).filter_convert_unicode_control_chars()
    } else {
        // Mapping based on https://developer.mozilla.org/en-US/docs/Web/API/UI_Events/Keyboard_event_key_values
        match gdk_key {
            gdk::Key::BackSpace => KeyboardKey::BackSpace,
            gdk::Key::Tab => KeyboardKey::HorizontalTab,
            gdk::Key::KP_Tab => KeyboardKey::HorizontalTab,
            gdk::Key::ISO_Left_Tab => KeyboardKey::HorizontalTab,
            gdk::Key::Linefeed => KeyboardKey::Linefeed,
            gdk::Key::Return => KeyboardKey::CarriageReturn,
            gdk::Key::KP_Enter => KeyboardKey::CarriageReturn,
            gdk::Key::ISO_Enter => KeyboardKey::CarriageReturn,
            gdk::Key::_3270_Enter => KeyboardKey::CarriageReturn,
            gdk::Key::Escape => KeyboardKey::Escape,
            gdk::Key::Delete => KeyboardKey::Delete,
            gdk::Key::KP_Delete => KeyboardKey::Delete,
            gdk::Key::Down => KeyboardKey::NavDown,
            gdk::Key::KP_Down => KeyboardKey::NavDown,
            gdk::Key::Up => KeyboardKey::NavUp,
            gdk::Key::KP_Up => KeyboardKey::NavUp,
            gdk::Key::Left => KeyboardKey::NavLeft,
            gdk::Key::KP_Left => KeyboardKey::NavLeft,
            gdk::Key::Right => KeyboardKey::NavRight,
            gdk::Key::KP_Right => KeyboardKey::NavRight,
            gdk::Key::Shift_L => KeyboardKey::ShiftLeft,
            gdk::Key::Shift_R => KeyboardKey::ShiftRight,
            gdk::Key::Control_L => KeyboardKey::CtrlLeft,
            gdk::Key::Control_R => KeyboardKey::CtrlRight,
            gdk::Key::Home => KeyboardKey::Home,
            gdk::Key::KP_Home => KeyboardKey::Home,
            gdk::Key::End => KeyboardKey::End,
            gdk::Key::KP_End => KeyboardKey::End,
            _ => KeyboardKey::Unsupported,
        }
    }
}
