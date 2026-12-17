//! Seitenübersicht für die Seitenleiste.
//!
//! Zeigt alle Seiten des Dokuments als kleine Bilder. Hat das Dokument importierte PDF-Seiten, sind das die
//! Seiten, sonst die Seiten des Formats. PDF-Seiten lassen sich hier drehen (die Handschrift darauf bleibt,
//! wie sie ist), und alle Seiten lassen sich umsortieren: mit den Pfeilknöpfen oder durch Ziehen am Griff.
//! Tippen auf ein Bild springt zu der Seite.

// Imports
use crate::{RnAppWindow, RnCanvas};
use futures::channel::oneshot;
use gettextrs::gettext;
use gtk4::{
    Align, Button, DragSource, DropTarget, GestureClick, Label, ListBox, Orientation, Picture,
    PolicyType, ScrolledWindow, SelectionMode, Widget, gdk, glib, glib::clone, prelude::*,
    subclass::prelude::*,
};
use p2d::bounding_volume::Aabb;
use rayon::prelude::*;
use rnote_engine::Image;
use rnote_engine::engine::{DocPage, PdfLinkAction, PdfOutline, StrokeContent};
use std::cell::{Cell, RefCell};
use std::time::Duration;
use tracing::error;

/// Wartezeit nach einer Änderung, bevor die Bilder neu gezeichnet werden.
const RENDER_DELAY: Duration = Duration::from_millis(400);
/// Breite der Seitenbilder in Pixeln.
const THUMB_WIDTH: i32 = 120;
/// Höchste Höhe eines Seitenbilds, damit sehr lange Seiten die Liste nicht sprengen.
const THUMB_MAX_HEIGHT: i32 = 480;

/// Zeichnet eine Seite klein. Läuft in einem Hintergrund-Thread.
fn render_thumbnail(content: &StrokeContent, px_width: f64) -> anyhow::Result<Option<Image>> {
    let Some(bounds) = content.bounds() else {
        return Ok(None);
    };
    let extents = bounds.extents();
    if extents[0] <= 0.0 || extents[1] <= 0.0 || px_width <= 0.0 {
        return Ok(None);
    }
    let scale = px_width / extents[0];
    let width_px = (extents[0] * scale).ceil().max(1.0) as i32;
    let height_px = (extents[1] * scale).ceil().clamp(1.0, 8192.0) as i32;
    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width_px, height_px)?;
    {
        let cx = cairo::Context::new(&surface)?;
        cx.scale(scale, scale);
        cx.translate(-bounds.mins[0], -bounds.mins[1]);
        content.draw_to_cairo(&cx, true, false, false, 0.0, scale)?;
    }
    Ok(Some(Image::try_from_cairo_surface(surface, bounds)?))
}

fn thumb_height(bounds: Aabb) -> i32 {
    let extents = bounds.extents();
    if extents[0] <= 0.0 {
        return THUMB_WIDTH;
    }
    ((THUMB_WIDTH as f64 * extents[1] / extents[0]).round() as i32).clamp(16, THUMB_MAX_HEIGHT)
}

fn icon_button(icon_name: &str, tooltip: &str) -> Button {
    let button = Button::from_icon_name(icon_name);
    button.set_tooltip_text(Some(tooltip));
    button.add_css_class("flat");
    button.add_css_class("page-action");
    button
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct RnPageOverview {
        pub(crate) appwindow: glib::WeakRef<RnAppWindow>,
        pub(crate) vbox: RefCell<Option<gtk4::Box>>,
        pub(crate) scroller: RefCell<Option<ScrolledWindow>>,
        pub(crate) list: RefCell<Option<ListBox>>,
        pub(crate) empty_label: RefCell<Option<Label>>,
        pub(crate) outline_expander: RefCell<Option<gtk4::Expander>>,
        pub(crate) outline_list: RefCell<Option<ListBox>>,
        /// Was ein Eintrag im Inhaltsverzeichnis tut, in der Reihenfolge der Zeilen.
        pub(crate) outline_actions: RefCell<Vec<Option<PdfLinkAction>>>,
        pub(crate) dirty: Cell<bool>,
        pub(crate) rendering: Cell<bool>,
        pub(crate) render_timeout: RefCell<Option<glib::SourceId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnPageOverview {
        const NAME: &'static str = "RnPageOverview";
        type Type = super::RnPageOverview;
        type ParentType = Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk4::BinLayout>();
            klass.set_css_name("pageoverview");
        }
    }

    impl ObjectImpl for RnPageOverview {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();

            let hint = Label::new(Some(&gettext(
                "Tap a page to go there. Drag the handle or use the arrows to move a page.",
            )));
            hint.set_wrap(true);
            hint.set_xalign(0.0);
            hint.add_css_class("dim-label");
            hint.add_css_class("caption");
            hint.set_margin_start(12);
            hint.set_margin_end(12);
            hint.set_margin_top(8);
            hint.set_margin_bottom(4);

            let list = ListBox::new();
            list.set_selection_mode(SelectionMode::None);
            list.add_css_class("page-list");

            let empty_label = Label::new(Some(&gettext("No document open")));
            empty_label.add_css_class("dim-label");
            empty_label.set_margin_top(24);
            empty_label.set_visible(false);

            // Inhaltsverzeichnis importierter PDFs
            let outline_list = ListBox::new();
            outline_list.set_selection_mode(SelectionMode::None);
            outline_list.set_activate_on_single_click(true);
            outline_list.add_css_class("navigation-sidebar");
            outline_list.add_css_class("pdf-outline");
            outline_list.connect_row_activated(clone!(
                #[weak(rename_to=overview)]
                obj,
                move |_, row| overview.outline_row_activated(row)
            ));
            let outline_expander = gtk4::Expander::builder()
                .label(gettext("Table of Contents"))
                .expanded(true)
                .visible(false)
                .margin_start(6)
                .margin_end(6)
                .margin_top(4)
                .margin_bottom(4)
                .child(&outline_list)
                .build();

            let inner = gtk4::Box::new(Orientation::Vertical, 0);
            inner.append(&outline_expander);
            inner.append(&list);
            inner.append(&empty_label);

            let scroller = ScrolledWindow::builder()
                .hscrollbar_policy(PolicyType::Never)
                .vscrollbar_policy(PolicyType::Automatic)
                .hexpand(true)
                .vexpand(true)
                .child(&inner)
                .build();

            let vbox = gtk4::Box::new(Orientation::Vertical, 0);
            vbox.append(&hint);
            vbox.append(&scroller);
            vbox.set_parent(&*obj);

            obj.connect_map(|overview| {
                if overview.imp().dirty.get() {
                    overview.schedule_render();
                }
            });

            self.vbox.replace(Some(vbox));
            self.scroller.replace(Some(scroller));
            self.list.replace(Some(list));
            self.empty_label.replace(Some(empty_label));
            self.outline_expander.replace(Some(outline_expander));
            self.outline_list.replace(Some(outline_list));
        }

        fn dispose(&self) {
            if let Some(id) = self.render_timeout.take() {
                id.remove();
            }
            if let Some(vbox) = self.vbox.take() {
                vbox.unparent();
            }
        }
    }

    impl WidgetImpl for RnPageOverview {}
}

glib::wrapper! {
    pub(crate) struct RnPageOverview(ObjectSubclass<imp::RnPageOverview>)
        @extends Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for RnPageOverview {
    fn default() -> Self {
        Self::new()
    }
}

impl RnPageOverview {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn init(&self, appwindow: &RnAppWindow) {
        self.imp().appwindow.set(Some(appwindow));
        appwindow.overlays().connect_active_canvas_changed(clone!(
            #[weak(rename_to=overview)]
            self,
            move |_| overview.schedule_render()
        ));
        self.schedule_render();
    }

    fn active_canvas(&self) -> Option<RnCanvas> {
        self.imp().appwindow.upgrade()?.active_tab_canvas()
    }

    /// Aufgerufen, wenn sich das Dokument geändert haben könnte.
    pub(crate) fn doc_changed(&self, canvas: &RnCanvas, content_changed: bool) {
        if content_changed && self.active_canvas().as_ref() == Some(canvas) {
            self.schedule_render();
        }
    }

    /// Die Bilder etwas verzögert neu zeichnen. Ist die Übersicht nicht sichtbar, passiert das erst beim Einblenden.
    fn schedule_render(&self) {
        let imp = self.imp();
        imp.dirty.set(true);
        if !self.is_mapped() || imp.rendering.get() || imp.render_timeout.borrow().is_some() {
            return;
        }
        let id = glib::timeout_add_local_once(
            RENDER_DELAY,
            clone!(
                #[weak(rename_to=overview)]
                self,
                move || {
                    overview.imp().render_timeout.take();
                    overview.render();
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
        imp.dirty.set(false);
        let Some(canvas) = self.active_canvas() else {
            self.rebuild_outline(vec![]);
            self.rebuild_list(vec![], vec![]);
            return;
        };
        let outlines = canvas.engine_ref().pdf_outlines();
        self.rebuild_outline(outlines);
        let pages = canvas.engine_ref().extract_doc_page_contents();
        let infos: Vec<DocPage> = pages.iter().map(|(page, _)| *page).collect();
        let contents: Vec<StrokeContent> = pages.into_iter().map(|(_, content)| content).collect();
        let px_width = (THUMB_WIDTH * self.scale_factor()) as f64;

        imp.rendering.set(true);
        let (tx, rx) = oneshot::channel::<Vec<Option<Image>>>();
        rayon::spawn(move || {
            let images = contents
                .par_iter()
                .map(|content| {
                    render_thumbnail(content, px_width).unwrap_or_else(|e| {
                        error!("Rendering a page thumbnail failed, Err: {e:?}");
                        None
                    })
                })
                .collect();
            let _ = tx.send(images);
        });
        glib::spawn_future_local(clone!(
            #[weak(rename_to=overview)]
            self,
            async move {
                let result = rx.await;
                overview.imp().rendering.set(false);
                if let Ok(images) = result {
                    let textures = images
                        .into_iter()
                        .map(|image| {
                            image.and_then(|image| match image.to_memtexture() {
                                Ok(texture) => Some(texture.upcast::<gdk::Texture>()),
                                Err(e) => {
                                    error!("Creating page thumbnail texture failed, Err: {e:?}");
                                    None
                                }
                            })
                        })
                        .collect();
                    overview.rebuild_list(infos, textures);
                }
                if overview.imp().dirty.get() {
                    overview.schedule_render();
                }
            }
        ));
    }

    /// Zeigt das Inhaltsverzeichnis der importierten PDFs. Ohne Inhaltsverzeichnis bleibt der Bereich verborgen.
    fn rebuild_outline(&self, outlines: Vec<PdfOutline>) {
        let imp = self.imp();
        let (Some(expander), Some(list)) = (
            imp.outline_expander.borrow().clone(),
            imp.outline_list.borrow().clone(),
        ) else {
            return;
        };
        let mut actions = imp.outline_actions.borrow_mut();
        actions.clear();
        list.remove_all();
        let several = outlines.len() > 1;
        for (pdf_i, outline) in outlines.into_iter().enumerate() {
            if several {
                let title = outline
                    .title
                    .clone()
                    .unwrap_or_else(|| format!("PDF {}", pdf_i + 1));
                let header = Label::new(Some(&title));
                header.set_xalign(0.0);
                header.add_css_class("heading");
                header.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                header.set_margin_top(6);
                header.set_margin_start(6);
                let row = gtk4::ListBoxRow::builder()
                    .child(&header)
                    .activatable(false)
                    .selectable(false)
                    .build();
                list.append(&row);
                actions.push(None);
            }
            for item in outline.items {
                let label = Label::new(Some(&item.title));
                label.set_xalign(0.0);
                label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                label.set_tooltip_text(Some(&item.title));
                label.set_margin_start(6 + 14 * item.level.min(6) as i32);
                label.set_margin_top(2);
                label.set_margin_bottom(2);
                if item.level == 0 {
                    label.add_css_class("outline-top");
                }
                if item.action.is_none() {
                    // Die Seite wurde nicht importiert oder gelöscht.
                    label.add_css_class("dim-label");
                }
                let row = gtk4::ListBoxRow::builder()
                    .child(&label)
                    .activatable(item.action.is_some())
                    .build();
                list.append(&row);
                actions.push(item.action);
            }
        }
        expander.set_visible(!actions.is_empty());
    }

    fn outline_row_activated(&self, row: &gtk4::ListBoxRow) {
        let action = {
            let actions = self.imp().outline_actions.borrow();
            let Ok(index) = usize::try_from(row.index()) else {
                return;
            };
            actions.get(index).cloned().flatten()
        };
        let Some(action) = action else {
            return;
        };
        let Some(appwindow) = self.imp().appwindow.upgrade() else {
            return;
        };
        let Some(canvas) = appwindow.active_tab_canvas() else {
            return;
        };
        let widget_flags = crate::canvas::follow_pdf_link(&canvas, action);
        appwindow.handle_widget_flags(widget_flags, &canvas);
    }

    fn rebuild_list(&self, pages: Vec<DocPage>, textures: Vec<Option<gdk::Texture>>) {
        let imp = self.imp();
        let Some(list) = imp.list.borrow().clone() else {
            return;
        };
        let scroll_value = imp
            .scroller
            .borrow()
            .as_ref()
            .map(|s| s.vadjustment().value());
        list.remove_all();
        let n = pages.len();
        for (index, page) in pages.into_iter().enumerate() {
            let texture = textures.get(index).cloned().flatten();
            list.append(&self.build_row(index, n, page, texture));
        }
        if let Some(label) = imp.empty_label.borrow().as_ref() {
            label.set_visible(n == 0);
        }
        // Nach dem Neuaufbau an derselben Stelle der Liste bleiben.
        if let (Some(value), Some(scroller)) = (scroll_value, imp.scroller.borrow().clone()) {
            glib::idle_add_local_once(move || {
                scroller.vadjustment().set_value(value);
            });
        }
    }

    fn build_row(
        &self,
        index: usize,
        n: usize,
        page: DocPage,
        texture: Option<gdk::Texture>,
    ) -> gtk4::Box {
        let row = gtk4::Box::new(Orientation::Horizontal, 8);
        row.add_css_class("page-row");
        row.set_margin_top(4);
        row.set_margin_bottom(4);
        row.set_margin_start(6);
        row.set_margin_end(6);

        // Griff zum Ziehen
        let handle = gtk4::Image::from_icon_name("page-drag-handle-symbolic");
        handle.add_css_class("page-drag-handle");
        handle.set_tooltip_text(Some(&gettext("Drag to Move the Page")));
        handle.set_cursor_from_name(Some("grab"));
        handle.set_width_request(28);
        handle.set_valign(Align::Fill);

        // Bild der Seite
        let picture = Picture::new();
        picture.set_paintable(texture.as_ref());
        picture.set_can_shrink(true);
        picture.set_content_fit(gtk4::ContentFit::Fill);
        picture.set_size_request(THUMB_WIDTH, thumb_height(page.bounds));
        picture.set_valign(Align::Center);
        picture.set_halign(Align::Start);
        picture.add_css_class("page-thumbnail");
        picture.set_cursor_from_name(Some("pointer"));
        let click = GestureClick::new();
        click.connect_released(clone!(
            #[weak(rename_to=overview)]
            self,
            move |_, _, _, _| overview.go_to_page(page.bounds)
        ));
        picture.add_controller(click);

        // Nummer und Knöpfe
        let side = gtk4::Box::new(Orientation::Vertical, 4);
        side.set_valign(Align::Center);
        let label = Label::new(Some(&format!("{} {}", gettext("Page"), index + 1)));
        label.set_xalign(0.0);
        label.add_css_class("heading");
        side.append(&label);

        if page.is_pdf {
            let rotate_row = gtk4::Box::new(Orientation::Horizontal, 2);
            let rotate_left =
                icon_button("page-rotate-left-symbolic", &gettext("Rotate Page Left"));
            rotate_left.connect_clicked(clone!(
                #[weak(rename_to=overview)]
                self,
                move |_| overview.rotate_page(index, false)
            ));
            let rotate_right =
                icon_button("page-rotate-right-symbolic", &gettext("Rotate Page Right"));
            rotate_right.connect_clicked(clone!(
                #[weak(rename_to=overview)]
                self,
                move |_| overview.rotate_page(index, true)
            ));
            rotate_row.append(&rotate_left);
            rotate_row.append(&rotate_right);
            side.append(&rotate_row);
        }

        let move_row = gtk4::Box::new(Orientation::Horizontal, 2);
        let up = icon_button("dir-up-symbolic", &gettext("Move Page Up"));
        up.set_sensitive(index > 0);
        up.connect_clicked(clone!(
            #[weak(rename_to=overview)]
            self,
            move |_| overview.move_page(index, index.saturating_sub(1))
        ));
        let down = icon_button("dir-down-symbolic", &gettext("Move Page Down"));
        down.set_sensitive(index + 1 < n);
        down.connect_clicked(clone!(
            #[weak(rename_to=overview)]
            self,
            move |_| overview.move_page(index, index + 1)
        ));
        move_row.append(&up);
        move_row.append(&down);
        side.append(&move_row);

        row.append(&handle);
        row.append(&picture);
        row.append(&side);

        // Ziehen am Griff verschiebt die Seite. Nur am Griff, damit Wischen in der Liste weiter scrollt.
        let source = DragSource::new();
        source.set_actions(gdk::DragAction::MOVE);
        source.set_content(Some(&gdk::ContentProvider::for_value(
            &(index as u32).to_value(),
        )));
        source.connect_drag_begin(clone!(
            #[weak]
            picture,
            move |source, _| {
                let paintable = gtk4::WidgetPaintable::new(Some(&picture));
                source.set_icon(Some(&paintable), 0, 0);
            }
        ));
        handle.add_controller(source);

        let target = DropTarget::new(u32::static_type(), gdk::DragAction::MOVE);
        target.connect_drop(clone!(
            #[weak(rename_to=overview)]
            self,
            #[upgrade_or]
            false,
            move |_, value, _, _| {
                let Ok(from) = value.get::<u32>() else {
                    return false;
                };
                let from = from as usize;
                if from == index {
                    return false;
                }
                // Erst nach dem Ablegen umbauen, die Liste wird dabei neu erzeugt.
                glib::idle_add_local_once(clone!(
                    #[weak]
                    overview,
                    move || overview.move_page(from, index)
                ));
                true
            }
        ));
        row.add_controller(target);

        row
    }

    fn go_to_page(&self, bounds: Aabb) {
        let Some(appwindow) = self.imp().appwindow.upgrade() else {
            return;
        };
        let Some(canvas) = appwindow.active_tab_canvas() else {
            return;
        };
        let widget_flags = canvas.engine_mut().scroll_to_doc_pos(bounds.mins);
        appwindow.handle_widget_flags(widget_flags, &canvas);
    }

    fn rotate_page(&self, index: usize, clockwise: bool) {
        let Some(appwindow) = self.imp().appwindow.upgrade() else {
            return;
        };
        let Some(canvas) = appwindow.active_tab_canvas() else {
            return;
        };
        let widget_flags = canvas.engine_mut().rotate_doc_page(index, clockwise);
        appwindow.handle_widget_flags(widget_flags, &canvas);
    }

    fn move_page(&self, from: usize, to: usize) {
        let Some(appwindow) = self.imp().appwindow.upgrade() else {
            return;
        };
        let Some(canvas) = appwindow.active_tab_canvas() else {
            return;
        };
        let widget_flags = canvas.engine_mut().move_doc_page(from, to);
        appwindow.handle_widget_flags(widget_flags, &canvas);
    }
}
