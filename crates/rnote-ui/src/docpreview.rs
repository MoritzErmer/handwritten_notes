//! Verkleinerte Vorschau des ganzen Dokuments für die Seitenleiste.
//!
//! Das Dokument wird als ein durchgehender Streifen gezeigt, ohne Trennung in Seiten. Ein Rahmen zeigt,
//! welcher Ausschnitt gerade auf der Zeichenfläche zu sehen ist. Tippen oder Ziehen in der Vorschau
//! springt an diese Stelle des Dokuments.

// Imports
use crate::{RnAppWindow, RnCanvas};
use futures::channel::oneshot;
use gtk4::{
    GestureDrag, Orientation, PolicyType, ScrolledWindow, SizeRequestMode, Widget, gdk, glib,
    glib::clone, graphene, gsk, prelude::*, subclass::prelude::*,
};
use p2d::bounding_volume::Aabb;
use p2d::math::Vector2;
use rnote_engine::Image;
use rnote_engine::engine::StrokeContent;
use std::cell::{Cell, RefCell};
use std::time::Duration;
use tracing::error;

/// Wartezeit nach einer Änderung, bevor die Vorschau neu gezeichnet wird.
/// Beim Schreiben wird so höchstens alle paar hundert Millisekunden neu gezeichnet.
const RENDER_DELAY: Duration = Duration::from_millis(350);
/// Höhe der einzelnen Bildstreifen in Pixeln.
const TILE_HEIGHT_PX: f64 = 2048.0;
/// Obergrenze für die Pixel der ganzen Vorschau (rund 64 MB). Lange Dokumente werden darüber
/// etwas gröber gezeichnet, damit der Speicher nicht volläuft.
const MAX_TOTAL_PIXELS: f64 = 16_000_000.0;
/// Abstand der Vorschau zum Rand der Seitenleiste.
const MARGIN: i32 = 12;

/// Die Grenzen des Dokuments in Dokumentkoordinaten.
fn doc_bounds(canvas: &RnCanvas) -> Aabb {
    let engine = canvas.engine_ref();
    let doc = &engine.document;
    Aabb::new(
        Vector2::new(doc.x, doc.y),
        Vector2::new(doc.x + doc.width, doc.y + doc.height),
    )
}

/// Zeichnet den Inhalt in Bildstreifen. Läuft in einem Hintergrund-Thread.
fn render_tiles(
    content: &StrokeContent,
    bounds: Aabb,
    px_width: f64,
) -> anyhow::Result<Vec<(Image, Aabb)>> {
    let extents = bounds.extents();
    if extents[0] <= 0.0 || extents[1] <= 0.0 || px_width <= 0.0 {
        return Ok(Vec::new());
    }
    let mut scale = px_width / extents[0];
    let total = extents[0] * extents[1] * scale * scale;
    if total > MAX_TOTAL_PIXELS {
        scale *= (MAX_TOTAL_PIXELS / total).sqrt();
    }
    let width_px = (extents[0] * scale).ceil().max(1.0) as i32;
    let tile_height_doc = TILE_HEIGHT_PX / scale;

    let mut tiles = Vec::new();
    let mut y = bounds.mins[1];
    while y < bounds.maxs[1] {
        let y_end = (y + tile_height_doc).min(bounds.maxs[1]);
        let tile_bounds = Aabb::new(
            Vector2::new(bounds.mins[0], y),
            Vector2::new(bounds.maxs[0], y_end),
        );
        let height_px = ((y_end - y) * scale).ceil().max(1.0) as i32;
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width_px, height_px)?;
        {
            let cx = cairo::Context::new(&surface)?;
            cx.scale(scale, scale);
            cx.translate(-bounds.mins[0], -y);
            content.draw_to_cairo(&cx, true, false, false, 0.0, scale)?;
        }
        tiles.push((
            Image::try_from_cairo_surface(surface, tile_bounds)?,
            tile_bounds,
        ));
        y = y_end;
    }
    Ok(tiles)
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct RnDocPreviewArea {
        pub(crate) appwindow: glib::WeakRef<RnAppWindow>,
        /// Gezeichnete Bildstreifen mit ihren Grenzen in Dokumentkoordinaten.
        pub(crate) tiles: RefCell<Vec<(gdk::Texture, Aabb)>>,
        /// Grenzen des Dokuments, nach denen die Größe der Vorschau berechnet wird.
        pub(crate) bounds: Cell<Option<Aabb>>,
        pub(crate) dirty: Cell<bool>,
        pub(crate) rendering: Cell<bool>,
        pub(crate) render_timeout: RefCell<Option<glib::SourceId>>,
        pub(crate) rendered_width: Cell<i32>,
        pub(crate) dragging: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnDocPreviewArea {
        const NAME: &'static str = "RnDocPreviewArea";
        type Type = super::RnDocPreviewArea;
        type ParentType = Widget;
    }

    impl ObjectImpl for RnDocPreviewArea {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_cursor_from_name(Some("pointer"));
            obj.connect_map(|area| {
                if area.imp().dirty.get() {
                    area.schedule_render();
                }
            });
        }

        fn dispose(&self) {
            if let Some(id) = self.render_timeout.take() {
                id.remove();
            }
        }
    }

    impl WidgetImpl for RnDocPreviewArea {
        fn request_mode(&self) -> SizeRequestMode {
            SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                Orientation::Horizontal => (0, 0, -1, -1),
                _ => {
                    let width = if for_size > 0 { for_size } else { 200 };
                    let height = match self.bounds.get() {
                        Some(b) if b.extents()[0] > 0.0 => {
                            (width as f64 * b.extents()[1] / b.extents()[0]).ceil() as i32
                        }
                        _ => 0,
                    };
                    (height, height, -1, -1)
                }
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);
            let rendered = self.rendered_width.get();
            // Deutlich breiter oder schmaler geworden: schärfer neu zeichnen.
            if rendered > 0 && (width - rendered).abs() > rendered / 8 {
                self.obj().schedule_render();
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            let (width, height) = (obj.width() as f32, obj.height() as f32);
            let Some(bounds) = self.bounds.get() else {
                return;
            };
            if width <= 0.0 || height <= 0.0 {
                return;
            }
            let area = graphene::Rect::new(0.0, 0.0, width, height);
            let radius = graphene::Size::new(4.0, 4.0);
            let outline = gsk::RoundedRect::new(area, radius, radius, radius, radius);

            snapshot.push_rounded_clip(&outline);
            for (texture, tile_bounds) in self.tiles.borrow().iter() {
                let rect = obj.doc_to_widget_rect(bounds, *tile_bounds);
                snapshot.append_scaled_texture(texture, gsk::ScalingFilter::Linear, &rect);
            }

            // Ausschnitt, der gerade auf der Zeichenfläche zu sehen ist
            if let Some(viewport) = obj.current_viewport() {
                let accent = adw::StyleManager::default().accent_color_rgba();
                let rect = obj.doc_to_widget_rect(bounds, viewport);
                if let Some(rect) = rect.intersection(&area) {
                    let mut fill = accent;
                    fill.set_alpha(0.14);
                    snapshot.append_color(&fill, &rect);
                    let r = graphene::Size::new(3.0, 3.0);
                    let border = gsk::RoundedRect::new(rect, r, r, r, r);
                    snapshot.append_border(&border, &[2.0; 4], &[accent; 4]);
                }
            }
            snapshot.pop();

            // Feiner Rand um den Streifen
            let mut line = obj.color();
            line.set_alpha(0.18);
            snapshot.append_border(&outline, &[1.0; 4], &[line; 4]);
        }
    }
}

glib::wrapper! {
    pub(crate) struct RnDocPreviewArea(ObjectSubclass<imp::RnDocPreviewArea>)
        @extends Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl RnDocPreviewArea {
    fn new() -> Self {
        glib::Object::new()
    }

    fn active_canvas(&self) -> Option<RnCanvas> {
        self.imp().appwindow.upgrade()?.active_tab_canvas()
    }

    fn current_viewport(&self) -> Option<Aabb> {
        let canvas = self.active_canvas()?;
        let engine = canvas.engine_ref();
        Some(engine.camera.viewport())
    }

    fn scale(&self, bounds: Aabb) -> f64 {
        let w = bounds.extents()[0];
        if w > 0.0 {
            self.width() as f64 / w
        } else {
            1.0
        }
    }

    fn doc_to_widget_rect(&self, bounds: Aabb, rect: Aabb) -> graphene::Rect {
        let s = self.scale(bounds);
        let mins = (rect.mins - bounds.mins) * s;
        let ext = rect.extents() * s;
        graphene::Rect::new(mins[0] as f32, mins[1] as f32, ext[0] as f32, ext[1] as f32)
    }

    /// Der Rahmen des sichtbaren Ausschnitts in Koordinaten dieses Widgets.
    fn viewport_rect(&self) -> Option<graphene::Rect> {
        let bounds = self.imp().bounds.get()?;
        Some(self.doc_to_widget_rect(bounds, self.current_viewport()?))
    }

    /// Grenzen neu vom Dokument lesen. Gibt zurück, ob sie sich geändert haben.
    fn update_bounds(&self) -> bool {
        let new = self.active_canvas().map(|c| doc_bounds(&c));
        let changed = match (self.imp().bounds.get(), new) {
            (Some(a), Some(b)) => a.mins != b.mins || a.maxs != b.maxs,
            (None, None) => false,
            _ => true,
        };
        if changed {
            self.imp().bounds.set(new);
            self.queue_resize();
        }
        changed
    }

    /// Die Vorschau etwas verzögert neu zeichnen. Ist sie nicht sichtbar, passiert das erst beim Einblenden.
    fn schedule_render(&self) {
        let imp = self.imp();
        imp.dirty.set(true);
        if !self.is_mapped() || imp.rendering.get() || imp.render_timeout.borrow().is_some() {
            return;
        }
        let id = glib::timeout_add_local_once(
            RENDER_DELAY,
            clone!(
                #[weak(rename_to=area)]
                self,
                move || {
                    area.imp().render_timeout.take();
                    area.render();
                }
            ),
        );
        imp.render_timeout.replace(Some(id));
    }

    fn render(&self) {
        let imp = self.imp();
        if !self.is_mapped() || imp.rendering.get() {
            return;
        }
        let Some(canvas) = self.active_canvas() else {
            imp.tiles.borrow_mut().clear();
            imp.dirty.set(false);
            self.queue_draw();
            return;
        };
        self.update_bounds();
        let bounds = doc_bounds(&canvas);
        let content = canvas
            .engine_ref()
            .extract_document_content()
            .with_bounds(bounds);
        let width = self.width().max(1);
        let px_width = (width * self.scale_factor()) as f64;

        imp.dirty.set(false);
        imp.rendering.set(true);
        imp.rendered_width.set(width);

        let (tx, rx) = oneshot::channel::<anyhow::Result<Vec<(Image, Aabb)>>>();
        rayon::spawn(move || {
            let _ = tx.send(render_tiles(&content, bounds, px_width));
        });
        glib::spawn_future_local(clone!(
            #[weak(rename_to=area)]
            self,
            async move {
                let result = rx.await;
                let imp = area.imp();
                imp.rendering.set(false);
                match result {
                    Ok(Ok(images)) => {
                        let mut tiles = Vec::with_capacity(images.len());
                        for (image, tile_bounds) in images {
                            match image.to_memtexture() {
                                Ok(texture) => {
                                    tiles.push((texture.upcast::<gdk::Texture>(), tile_bounds))
                                }
                                Err(e) => {
                                    error!("Creating document preview texture failed, Err: {e:?}")
                                }
                            }
                        }
                        imp.tiles.replace(tiles);
                        area.queue_draw();
                    }
                    Ok(Err(e)) => error!("Rendering the document preview failed, Err: {e:?}"),
                    Err(_) => {}
                }
                if imp.dirty.get() {
                    area.schedule_render();
                }
            }
        ));
    }

    /// Den sichtbaren Ausschnitt an die angetippte Stelle der Vorschau legen.
    fn navigate_to(&self, x: f64, y: f64) {
        let Some(appwindow) = self.imp().appwindow.upgrade() else {
            return;
        };
        let Some(canvas) = appwindow.active_tab_canvas() else {
            return;
        };
        let Some(bounds) = self.imp().bounds.get() else {
            return;
        };
        let s = self.scale(bounds);
        let pos = bounds.mins + Vector2::new(x, y) / s;
        let widget_flags = {
            let mut engine = canvas.engine_mut();
            let zoom = engine.camera.total_zoom();
            let size = engine.camera.size();
            let viewport = engine.camera.viewport();
            let mut offset = engine.camera.offset();
            offset[1] = pos[1] * zoom - size[1] * 0.5;
            // Seitlich nur verschieben, wenn das Dokument breiter als der sichtbare Ausschnitt ist.
            if viewport.extents()[0] < bounds.extents()[0] {
                offset[0] = pos[0] * zoom - size[0] * 0.5;
            }
            engine.camera_set_offset(offset)
        };
        appwindow.handle_widget_flags(widget_flags, &canvas);
        self.queue_draw();
    }
}

mod imp_outer {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct RnDocPreview {
        pub(crate) scroller: RefCell<Option<ScrolledWindow>>,
        pub(crate) area: RefCell<Option<RnDocPreviewArea>>,
        pub(crate) adjustment_handlers: RefCell<Vec<(gtk4::Adjustment, glib::SignalHandlerId)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnDocPreview {
        const NAME: &'static str = "RnDocPreview";
        type Type = super::RnDocPreview;
        type ParentType = Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk4::BinLayout>();
            klass.set_css_name("docpreview");
        }
    }

    impl ObjectImpl for RnDocPreview {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();

            let area = RnDocPreviewArea::new();
            area.set_margin_top(MARGIN);
            area.set_margin_bottom(MARGIN);
            area.set_margin_start(MARGIN);
            area.set_margin_end(MARGIN);
            area.set_valign(gtk4::Align::Start);

            let scroller = ScrolledWindow::builder()
                .hscrollbar_policy(PolicyType::Never)
                .vscrollbar_policy(PolicyType::Automatic)
                .hexpand(true)
                .vexpand(true)
                .child(&area)
                .build();
            scroller.set_parent(&*obj);

            // Tippen springt an die Stelle, Ziehen wandert mit.
            let drag = GestureDrag::builder().button(0).build();
            drag.connect_drag_begin(clone!(
                #[weak]
                area,
                move |g, x, y| {
                    g.set_state(gtk4::EventSequenceState::Claimed);
                    area.imp().dragging.set(true);
                    area.navigate_to(x, y);
                }
            ));
            drag.connect_drag_update(clone!(
                #[weak]
                area,
                move |g, ox, oy| {
                    if let Some((sx, sy)) = g.start_point() {
                        area.navigate_to(sx + ox, sy + oy);
                    }
                }
            ));
            drag.connect_drag_end(clone!(
                #[weak]
                area,
                move |_, _, _| {
                    area.imp().dragging.set(false);
                }
            ));
            area.add_controller(drag);

            self.scroller.replace(Some(scroller));
            self.area.replace(Some(area));
        }

        fn dispose(&self) {
            for (adj, id) in self.adjustment_handlers.take() {
                adj.disconnect(id);
            }
            if let Some(scroller) = self.scroller.take() {
                scroller.unparent();
            }
        }
    }

    impl WidgetImpl for RnDocPreview {}
}

glib::wrapper! {
    pub(crate) struct RnDocPreview(ObjectSubclass<imp_outer::RnDocPreview>)
        @extends Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for RnDocPreview {
    fn default() -> Self {
        Self::new()
    }
}

impl RnDocPreview {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn area(&self) -> RnDocPreviewArea {
        self.imp().area.borrow().clone().unwrap()
    }

    pub(crate) fn init(&self, appwindow: &RnAppWindow) {
        self.area().imp().appwindow.set(Some(appwindow));

        appwindow
            .overlays()
            .tabview()
            .connect_selected_page_notify(clone!(
                #[weak(rename_to=preview)]
                self,
                move |_| preview.active_canvas_changed()
            ));
        self.active_canvas_changed();
    }

    /// Ein anderer Tab ist aktiv: Vorschau und Ausschnitt-Verfolgung umhängen.
    fn active_canvas_changed(&self) {
        let imp = self.imp();
        for (adj, id) in imp.adjustment_handlers.take() {
            adj.disconnect(id);
        }
        let area = self.area();
        area.imp().tiles.borrow_mut().clear();
        area.update_bounds();
        area.schedule_render();
        area.queue_draw();

        let Some(canvas) = area.active_canvas() else {
            return;
        };
        let mut handlers = Vec::new();
        for adj in [canvas.hadjustment(), canvas.vadjustment()]
            .into_iter()
            .flatten()
        {
            let id_value = adj.connect_value_changed(clone!(
                #[weak(rename_to=preview)]
                self,
                move |_| preview.view_changed()
            ));
            handlers.push((adj.clone(), id_value));
            let id_changed = adj.connect_changed(clone!(
                #[weak(rename_to=preview)]
                self,
                move |_| preview.view_changed()
            ));
            handlers.push((adj, id_changed));
        }
        imp.adjustment_handlers.replace(handlers);
    }

    /// Aufgerufen, wenn sich der Inhalt oder die Größe des Dokuments geändert haben könnte.
    pub(crate) fn doc_changed(&self, canvas: &RnCanvas, content_changed: bool) {
        let area = self.area();
        if area.active_canvas().as_ref() != Some(canvas) {
            return;
        }
        let bounds_changed = area.update_bounds();
        if content_changed || bounds_changed {
            area.schedule_render();
        }
    }

    /// Der sichtbare Ausschnitt hat sich bewegt: Rahmen neu zeichnen und in der Vorschau sichtbar halten.
    fn view_changed(&self) {
        let area = self.area();
        if !area.is_mapped() {
            return;
        }
        area.queue_draw();
        if area.imp().dragging.get() {
            return;
        }
        let Some(rect) = area.viewport_rect() else {
            return;
        };
        let Some(scroller) = self.imp().scroller.borrow().clone() else {
            return;
        };
        let vadj = scroller.vadjustment();
        let top = (area.margin_top() as f32 + rect.y()) as f64;
        let bottom = top + rect.height() as f64;
        let (value, page) = (vadj.value(), vadj.page_size());
        if top < value || bottom > value + page {
            vadj.set_value((top + bottom) * 0.5 - page * 0.5);
        }
    }
}
