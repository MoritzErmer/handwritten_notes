// Imports
use crate::{
    RnAppMenu, RnAppWindow, RnCalculator, RnDocPreview, RnLectureAudio, RnPageOverview,
    RnSearchPanel, RnSettingsPanel, RnWorkspaceBrowser,
};
use gtk4::{
    Button, CompositeTemplate, GestureDrag, PackType, Widget, glib, glib::clone, prelude::*,
    subclass::prelude::*,
};
use std::cell::Cell;

/// Kleinste Breite, auf die die Seitenleiste gezogen werden kann.
const SIDEBAR_MIN_WIDTH: i32 = 330;
/// Wird die Leiste schmaler als das gezogen, blendet sie sich beim Loslassen aus.
const SIDEBAR_HIDE_WIDTH: i32 = 170;
/// Platz, der für die Zeichenfläche mindestens bleibt.
const CANVAS_MIN_WIDTH: i32 = 320;

mod imp {
    use super::*;

    #[derive(Debug, CompositeTemplate, Default)]
    #[template(resource = "/com/github/flxzt/rnote/ui/sidebar.ui")]
    pub(crate) struct RnSidebar {
        #[template_child]
        pub(crate) headerbar: TemplateChild<adw::HeaderBar>,
        #[template_child]
        pub(crate) left_close_button: TemplateChild<Button>,
        #[template_child]
        pub(crate) right_close_button: TemplateChild<Button>,
        #[template_child]
        pub(crate) appmenu: TemplateChild<RnAppMenu>,
        #[template_child]
        pub(crate) sidebar_stack: TemplateChild<adw::ViewStack>,
        #[template_child]
        pub(crate) workspacebrowser: TemplateChild<RnWorkspaceBrowser>,
        #[template_child]
        pub(crate) settings_panel: TemplateChild<RnSettingsPanel>,
        #[template_child]
        pub(crate) calculator: TemplateChild<RnCalculator>,
        #[template_child]
        pub(crate) doc_preview: TemplateChild<RnDocPreview>,
        #[template_child]
        pub(crate) page_overview: TemplateChild<RnPageOverview>,
        #[template_child]
        pub(crate) lecture_audio: TemplateChild<RnLectureAudio>,
        #[template_child]
        pub(crate) search_panel: TemplateChild<RnSearchPanel>,
        #[template_child]
        pub(crate) view_switcher: TemplateChild<adw::InlineViewSwitcher>,
        #[template_child]
        pub(crate) hbox: TemplateChild<gtk4::Box>,
        #[template_child]
        pub(crate) toolbarview: TemplateChild<adw::ToolbarView>,
        #[template_child]
        pub(crate) resize_handle: TemplateChild<gtk4::Box>,
        pub(crate) switcher_labels: Cell<Option<bool>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnSidebar {
        const NAME: &'static str = "RnSidebar";
        type Type = super::RnSidebar;
        type ParentType = Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for RnSidebar {
        fn constructed(&self) {
            self.parent_constructed();
        }

        fn dispose(&self) {
            self.dispose_template();
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for RnSidebar {
        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);
            // Mit genug Platz stehen die Namen der Seiten neben den Symbolen.
            let labels = width >= 540;
            if self.switcher_labels.get() != Some(labels) {
                self.switcher_labels.set(Some(labels));
                let switcher = self.view_switcher.get();
                glib::idle_add_local_once(move || {
                    switcher.set_display_mode(if labels {
                        adw::InlineViewSwitcherDisplayMode::Both
                    } else {
                        adw::InlineViewSwitcherDisplayMode::Icons
                    });
                });
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct RnSidebar(ObjectSubclass<imp::RnSidebar>)
        @extends Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for RnSidebar {
    fn default() -> Self {
        Self::new()
    }
}

impl RnSidebar {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn headerbar(&self) -> adw::HeaderBar {
        self.imp().headerbar.get()
    }

    pub(crate) fn left_close_button(&self) -> Button {
        self.imp().left_close_button.get()
    }

    pub(crate) fn right_close_button(&self) -> Button {
        self.imp().right_close_button.get()
    }

    pub(crate) fn appmenu(&self) -> RnAppMenu {
        self.imp().appmenu.get()
    }

    pub(crate) fn sidebar_stack(&self) -> adw::ViewStack {
        self.imp().sidebar_stack.get()
    }

    pub(crate) fn workspacebrowser(&self) -> RnWorkspaceBrowser {
        self.imp().workspacebrowser.get()
    }

    pub(crate) fn settings_panel(&self) -> RnSettingsPanel {
        self.imp().settings_panel.get()
    }

    pub(crate) fn doc_preview(&self) -> RnDocPreview {
        self.imp().doc_preview.get()
    }

    pub(crate) fn page_overview(&self) -> RnPageOverview {
        self.imp().page_overview.get()
    }

    pub(crate) fn lecture_audio(&self) -> RnLectureAudio {
        self.imp().lecture_audio.get()
    }

    pub(crate) fn search_panel(&self) -> RnSearchPanel {
        self.imp().search_panel.get()
    }

    pub(crate) fn init(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();

        if let Some(settings) = appwindow.app().app_settings() {
            imp.calculator.get().init(&settings);
            settings
                .bind(
                    "sidebar-page",
                    &imp.sidebar_stack.get(),
                    "visible-child-name",
                )
                .build();
            let width = settings.int("sidebar-width").max(SIDEBAR_MIN_WIDTH);
            set_sidebar_width(&appwindow.split_view(), width);
        }
        self.setup_resize_handle(appwindow);
        appwindow
            .split_view()
            .connect_sidebar_position_notify(clone!(
                #[weak(rename_to=sidebar)]
                self,
                move |split_view| sidebar.place_resize_handle(split_view.sidebar_position())
            ));
        self.place_resize_handle(appwindow.split_view().sidebar_position());

        imp.appmenu.get().init(appwindow);
        imp.workspacebrowser.get().init(appwindow);
        imp.settings_panel.get().init(appwindow);
        imp.doc_preview.get().init(appwindow);
        imp.page_overview.get().init(appwindow);
        imp.lecture_audio.get().init(appwindow);
        imp.search_panel.get().init(appwindow);

        imp.left_close_button.connect_clicked(clone!(
            #[weak]
            appwindow,
            move |_| {
                appwindow.split_view().set_show_sidebar(false);
            }
        ));
        imp.right_close_button.connect_clicked(clone!(
            #[weak]
            appwindow,
            move |_| {
                appwindow.split_view().set_show_sidebar(false);
            }
        ));
    }
}

fn set_sidebar_width(split_view: &adw::OverlaySplitView, width: i32) {
    let width = width as f64;
    // Mindest- und Höchstbreite gleich: die Leiste hat genau diese Breite.
    if width > split_view.max_sidebar_width() {
        split_view.set_max_sidebar_width(width);
        split_view.set_min_sidebar_width(width);
    } else {
        split_view.set_min_sidebar_width(width);
        split_view.set_max_sidebar_width(width);
    }
}

impl RnSidebar {
    /// Der Griff liegt immer an der Kante zur Zeichenfläche.
    fn place_resize_handle(&self, position: PackType) {
        let imp = self.imp();
        let hbox = imp.hbox.get();
        let handle = imp.resize_handle.get();
        let content = imp.toolbarview.get();
        if position == PackType::Start {
            hbox.reorder_child_after(&handle, Some(&content));
        } else {
            hbox.reorder_child_after(&handle, None::<&Widget>);
        }
    }

    /// Breite der Seitenleiste mit Stift, Finger oder Maus am Griff ziehen.
    fn setup_resize_handle(&self, appwindow: &RnAppWindow) {
        let handle = self.imp().resize_handle.get();
        handle.set_cursor_from_name(Some("col-resize"));

        let drag = GestureDrag::builder().button(0).build();
        let start_width = std::rc::Rc::new(Cell::new(0));
        let start_x = std::rc::Rc::new(Cell::new(0.0));
        let hide = std::rc::Rc::new(Cell::new(false));

        drag.connect_drag_begin(clone!(
            #[weak]
            appwindow,
            #[weak]
            handle,
            #[strong]
            start_width,
            #[strong]
            start_x,
            #[strong]
            hide,
            move |g, x, y| {
                g.set_state(gtk4::EventSequenceState::Claimed);
                start_width.set(appwindow.split_view().min_sidebar_width().round() as i32);
                let p = handle
                    .compute_point(&appwindow, &gtk4::graphene::Point::new(x as f32, y as f32))
                    .map(|p| p.x() as f64)
                    .unwrap_or(x);
                start_x.set(p);
                hide.set(false);
                handle.add_css_class("dragging");
            }
        ));
        drag.connect_drag_update(clone!(
            #[weak]
            appwindow,
            #[weak]
            handle,
            #[strong]
            start_width,
            #[strong]
            start_x,
            #[strong]
            hide,
            move |g, ox, oy| {
                let Some((sx, sy)) = g.start_point() else {
                    return;
                };
                // In Fensterkoordinaten rechnen: der Griff wandert beim Ziehen mit.
                let Some(p) = handle.compute_point(
                    &appwindow,
                    &gtk4::graphene::Point::new((sx + ox) as f32, (sy + oy) as f32),
                ) else {
                    return;
                };
                let delta = p.x() as f64 - start_x.get();
                let split_view = appwindow.split_view();
                let sign = if split_view.sidebar_position() == PackType::Start {
                    1.0
                } else {
                    -1.0
                };
                let raw = start_width.get() + (sign * delta).round() as i32;
                hide.set(raw < SIDEBAR_HIDE_WIDTH);
                let max = (appwindow.width() - CANVAS_MIN_WIDTH).max(SIDEBAR_MIN_WIDTH);
                set_sidebar_width(&split_view, raw.clamp(SIDEBAR_MIN_WIDTH, max));
                if hide.get() {
                    handle.add_css_class("will-hide");
                } else {
                    handle.remove_css_class("will-hide");
                }
            }
        ));
        drag.connect_drag_end(clone!(
            #[weak]
            appwindow,
            #[weak]
            handle,
            #[strong]
            start_width,
            #[strong]
            hide,
            move |_, _, _| {
                handle.remove_css_class("dragging");
                handle.remove_css_class("will-hide");
                let split_view = appwindow.split_view();
                if hide.get() {
                    // Ganz zugezogen: ausblenden, die alte Breite bleibt für das nächste Einblenden.
                    set_sidebar_width(&split_view, start_width.get().max(SIDEBAR_MIN_WIDTH));
                    split_view.set_show_sidebar(false);
                    hide.set(false);
                    return;
                }
                if let Some(settings) = appwindow.app().app_settings() {
                    let w = split_view.min_sidebar_width().round() as i32;
                    if let Err(e) = settings.set_int("sidebar-width", w) {
                        tracing::warn!("Saving the sidebar width failed, Err: {e:?}");
                    }
                }
            }
        ));
        handle.add_controller(drag);

        // Doppelt tippen: zwischen schmaler und breiter Leiste wechseln.
        let dbl = gtk4::GestureClick::builder().button(0).build();
        dbl.connect_released(clone!(
            #[weak]
            appwindow,
            move |_, n, _, _| {
                if n != 2 {
                    return;
                }
                let split_view = appwindow.split_view();
                let cur = split_view.min_sidebar_width().round() as i32;
                let max = (appwindow.width() - CANVAS_MIN_WIDTH).max(SIDEBAR_MIN_WIDTH);
                let w = if cur < 440 { 520.min(max) } else { 340 };
                set_sidebar_width(&split_view, w);
                if let Some(settings) = appwindow.app().app_settings() {
                    let _ = settings.set_int("sidebar-width", w);
                }
            }
        ));
        handle.add_controller(dbl);
    }
}
