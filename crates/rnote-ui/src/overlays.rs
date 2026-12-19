// Imports
use crate::RnPensSideBar;
use crate::canvaswrapper::RnCanvasWrapper;
use crate::{RnAppWindow, RnColorPicker, RnPenPicker, dialogs};
use core::time::Duration;
use gtk4::{
    CompositeTemplate, Overlay, ProgressBar, ScrolledWindow, Widget, gio, glib, glib::clone,
    prelude::*, subclass::prelude::*,
};
use rnote_engine::ext::GdkRGBAExt;
use rnote_engine::pens::PenStyle;
use rnote_engine::pens::pensconfig::brushconfig::BrushStyle;
use std::cell::{Cell, RefCell};
use tracing::error;

mod imp {
    use super::*;

    #[derive(Default, Debug, CompositeTemplate)]
    #[template(resource = "/com/github/flxzt/rnote/ui/overlays.ui")]
    pub(crate) struct RnOverlays {
        pub(crate) progresspulses_active: Cell<usize>,
        pub(crate) progresspulse_id: RefCell<Option<glib::SourceId>>,
        /// Whether the right pane of the split view has the focus.
        pub(crate) split_active: Cell<bool>,

        #[template_child]
        pub(crate) toolbar_overlay: TemplateChild<Overlay>,
        #[template_child]
        pub(crate) toast_overlay: TemplateChild<adw::ToastOverlay>,
        #[template_child]
        pub(crate) progressbar: TemplateChild<ProgressBar>,
        #[template_child]
        pub(crate) penpicker: TemplateChild<RnPenPicker>,
        #[template_child]
        pub(crate) colorpicker: TemplateChild<RnColorPicker>,
        #[template_child]
        pub(crate) tabview: TemplateChild<adw::TabView>,
        #[template_child]
        pub(crate) split_paned: TemplateChild<gtk4::Paned>,
        #[template_child]
        pub(crate) main_pane: TemplateChild<gtk4::Box>,
        #[template_child]
        pub(crate) main_split_tabbar: TemplateChild<adw::TabBar>,
        #[template_child]
        pub(crate) split_pane: TemplateChild<gtk4::Box>,
        #[template_child]
        pub(crate) split_tabview: TemplateChild<adw::TabView>,
        #[template_child]
        pub(crate) sidebar_box: TemplateChild<gtk4::Box>,
        #[template_child]
        pub(crate) sidebar_scroller: TemplateChild<ScrolledWindow>,
        #[template_child]
        pub(crate) penssidebar: TemplateChild<RnPensSideBar>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnOverlays {
        const NAME: &'static str = "RnOverlays";
        type Type = super::RnOverlays;
        type ParentType = Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for RnOverlays {
        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: once_cell::sync::Lazy<Vec<glib::subclass::Signal>> =
                once_cell::sync::Lazy::new(|| {
                    vec![glib::subclass::Signal::builder("active-canvas-changed").build()]
                });
            SIGNALS.as_ref()
        }

        fn constructed(&self) {
            self.parent_constructed();

            self.setup_toolbar_overlay();
        }

        fn dispose(&self) {
            self.dispose_template();
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for RnOverlays {}
    impl RnOverlays {
        fn setup_toolbar_overlay(&self) {
            self.toolbar_overlay
                .set_measure_overlay(&*self.colorpicker, true);
            self.toolbar_overlay
                .set_measure_overlay(&*self.penpicker, true);
            self.toolbar_overlay
                .set_measure_overlay(&*self.sidebar_box, true);
        }
    }
}

/// The default timeout for regular text toasts.
pub(crate) const TEXT_TOAST_TIMEOUT_DEFAULT: Option<Duration> = Some(Duration::from_secs(5));

glib::wrapper! {
    pub(crate) struct RnOverlays(ObjectSubclass<imp::RnOverlays>)
        @extends Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for RnOverlays {
    fn default() -> Self {
        Self::new()
    }
}

impl RnOverlays {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn penpicker(&self) -> RnPenPicker {
        self.imp().penpicker.get()
    }

    pub(crate) fn colorpicker(&self) -> RnColorPicker {
        self.imp().colorpicker.get()
    }

    pub(crate) fn toast_overlay(&self) -> adw::ToastOverlay {
        self.imp().toast_overlay.get()
    }

    pub(crate) fn progressbar(&self) -> ProgressBar {
        self.imp().progressbar.get()
    }

    /// The tab view of the main (left) pane.
    pub(crate) fn tabview(&self) -> adw::TabView {
        self.imp().tabview.get()
    }

    /// The tab view of the right pane of the split view.
    pub(crate) fn split_tabview(&self) -> adw::TabView {
        self.imp().split_tabview.get()
    }

    /// Both tab views, the main one first.
    pub(crate) fn tabviews(&self) -> [adw::TabView; 2] {
        [self.tabview(), self.split_tabview()]
    }

    /// Whether two documents are shown side by side.
    pub(crate) fn split_shown(&self) -> bool {
        self.split_tabview().n_pages() > 0
    }

    /// The tab view that has the focus: the one the user last touched.
    pub(crate) fn active_tabview(&self) -> adw::TabView {
        if self.imp().split_active.get() && self.split_shown() {
            self.split_tabview()
        } else {
            self.tabview()
        }
    }

    /// The tab view that holds the given page.
    pub(crate) fn tabview_of_page(&self, page: &adw::TabPage) -> adw::TabView {
        let split_tabview = self.split_tabview();
        let in_split = split_tabview
            .pages()
            .snapshot()
            .iter()
            .any(|o| o.downcast_ref::<adw::TabPage>() == Some(page));
        if in_split {
            split_tabview
        } else {
            self.tabview()
        }
    }

    /// All tab pages of both panes, the main pane first.
    pub(crate) fn all_pages(&self) -> Vec<adw::TabPage> {
        self.tabviews()
            .iter()
            .flat_map(|v| v.pages().snapshot())
            .map(|o| o.downcast::<adw::TabPage>().unwrap())
            .collect()
    }

    pub(crate) fn connect_active_canvas_changed<F: Fn(&Self) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("active-canvas-changed", false, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            f(&obj);
            None
        })
    }

    pub(crate) fn emit_active_canvas_changed(&self) {
        self.emit_by_name::<()>("active-canvas-changed", &[]);
    }

    /// Give the focus to the left (false) or right (true) pane.
    pub(crate) fn set_split_active(&self, split_active: bool, appwindow: &RnAppWindow) {
        let split_active = split_active && self.split_shown();
        if self.imp().split_active.get() == split_active {
            return;
        }
        self.imp().split_active.set(split_active);
        self.update_split_css();
        if let Some(canvas) = appwindow.active_tab_canvas() {
            // The pen style is shared between all documents, so the newly focused document
            // must pick up a style that was chosen while the other one had the focus.
            let widget_flags = canvas.engine_mut().reinstall_pen_current_style();
            appwindow.handle_widget_flags(widget_flags, &canvas);
            canvas.grab_focus();
        }
        appwindow.refresh_ui();
        self.emit_active_canvas_changed();
    }

    fn update_split_css(&self) {
        let imp = self.imp();
        let shown = self.split_shown();
        let split_active = imp.split_active.get();
        if shown && !split_active {
            imp.main_pane.add_css_class("split-pane-active");
        } else {
            imp.main_pane.remove_css_class("split-pane-active");
        }
        if shown && split_active {
            imp.split_pane.add_css_class("split-pane-active");
        } else {
            imp.split_pane.remove_css_class("split-pane-active");
        }
    }

    /// Show or hide the right pane, depending on whether it holds documents.
    pub(crate) fn update_split_visibility(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();
        let shown = self.split_shown();
        let was_shown = imp.split_pane.is_visible();
        imp.split_pane.set_visible(shown);
        imp.main_split_tabbar.set_visible(shown);
        appwindow.tabbar().set_visible(!shown);
        if shown && !was_shown {
            // Start with two equally wide panes.
            let width = imp.split_paned.width();
            if width > 0 {
                imp.split_paned.set_position(width / 2);
            }
        }
        if !shown && imp.split_active.get() {
            imp.split_active.set(false);
            appwindow.refresh_ui();
            self.emit_active_canvas_changed();
        }
        self.update_split_css();
    }

    /// Move the given page into the other pane and give that pane the focus.
    ///
    /// When the page is the only one in the left pane, a new empty document is opened on the right instead,
    /// so that a second file can be opened there.
    pub(crate) fn split_toggle_page(&self, page: &adw::TabPage, appwindow: &RnAppWindow) {
        let tabview = self.tabview();
        let split_tabview = self.split_tabview();
        if self.tabview_of_page(page) == split_tabview {
            split_tabview.transfer_page(page, &tabview, tabview.n_pages());
            tabview.set_selected_page(page);
            self.set_split_active(false, appwindow);
        } else if tabview.n_pages() <= 1 {
            let wrapper = appwindow.new_canvas_wrapper();
            let new_page = split_tabview.append(&wrapper);
            split_tabview.set_selected_page(&new_page);
            self.set_split_active(true, appwindow);
            self.dispatch_toast_text(
                "Öffne jetzt die zweite Datei, sie erscheint rechts.",
                TEXT_TOAST_TIMEOUT_DEFAULT,
            );
        } else {
            tabview.transfer_page(page, &split_tabview, split_tabview.n_pages());
            split_tabview.set_selected_page(page);
            self.set_split_active(true, appwindow);
        }
    }

    /// Move all documents of the right pane back into the left pane.
    pub(crate) fn split_close(&self, appwindow: &RnAppWindow) {
        let tabview = self.tabview();
        let split_tabview = self.split_tabview();
        let selected = split_tabview.selected_page();
        let was_split_active = self.imp().split_active.get();
        for page in split_tabview
            .pages()
            .snapshot()
            .into_iter()
            .map(|o| o.downcast::<adw::TabPage>().unwrap())
        {
            split_tabview.transfer_page(&page, &tabview, tabview.n_pages());
        }
        if let Some(selected) = selected
            && was_split_active
        {
            tabview.set_selected_page(&selected);
        }
        self.set_split_active(false, appwindow);
        self.update_split_visibility(appwindow);
    }

    /// Legt ein Widget über die Zeichenfläche, wie die Werkzeugleisten.
    pub(crate) fn add_toolbar_overlay(&self, widget: &impl IsA<gtk4::Widget>) {
        self.imp().toolbar_overlay.add_overlay(widget);
    }

    pub(crate) fn sidebar_box(&self) -> gtk4::Box {
        self.imp().sidebar_box.get()
    }

    pub(crate) fn sidebar_scroller(&self) -> ScrolledWindow {
        self.imp().sidebar_scroller.get()
    }

    pub(crate) fn penssidebar(&self) -> RnPensSideBar {
        self.imp().penssidebar.get()
    }

    pub(crate) fn init(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();
        imp.colorpicker.get().init(appwindow);
        imp.penssidebar.get().init(appwindow);
        imp.penpicker.get().init(appwindow);
        imp.penssidebar.get().brush_page().init(appwindow);
        imp.penssidebar.get().shaper_page().init(appwindow);
        imp.penssidebar.get().typewriter_page().init(appwindow);
        imp.penssidebar.get().eraser_page().init(appwindow);
        imp.penssidebar.get().selector_page().init(appwindow);
        imp.penssidebar.get().tools_page().init(appwindow);
        imp.penssidebar.get().stamp_page().init(appwindow);

        self.setup_colorpicker(appwindow);
        self.setup_tabview(appwindow);
    }

    fn setup_colorpicker(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();

        imp.colorpicker.connect_notify_local(
            Some("stroke-color"),
            clone!(
                #[weak]
                appwindow,
                move |colorpicker, _paramspec| {
                    let Some(canvas) = appwindow.active_tab_canvas() else {
                        return;
                    };
                    let stroke_color = colorpicker.stroke_color().into_compose_color();
                    let current_pen_style = canvas.engine_ref().current_pen_style_w_override();

                    match current_pen_style {
                        PenStyle::Typewriter => {
                            let widget_flags = canvas.engine_mut().text_change_color(stroke_color);
                            appwindow.handle_widget_flags(widget_flags, &canvas);
                        }
                        PenStyle::Selector => {
                            let widget_flags = canvas
                                .engine_mut()
                                .change_selection_stroke_colors(stroke_color);
                            appwindow.handle_widget_flags(widget_flags, &canvas);
                        }
                        PenStyle::Brush
                        | PenStyle::Shaper
                        | PenStyle::Eraser
                        | PenStyle::Tools
                        | PenStyle::Stamp => {}
                    }

                    // We have a global colorpicker, so we apply it to all styles.
                    // The highlighter keeps its own color: it is only changed while it is active.
                    let highlighter_active = current_pen_style == PenStyle::Brush
                        && appwindow
                            .engine_config()
                            .read()
                            .pens_config
                            .brush_config
                            .style
                            == BrushStyle::Marker;
                    let mut engine_config = appwindow.engine_config().write();
                    if highlighter_active {
                        engine_config
                            .pens_config
                            .brush_config
                            .marker_options
                            .stroke_color = Some(stroke_color);
                    } else {
                        engine_config
                            .pens_config
                            .set_all_stroke_colors_except_highlighter(stroke_color);
                    }
                }
            ),
        );

        imp.colorpicker.connect_notify_local(
            Some("fill-color"),
            clone!(
                #[weak]
                appwindow,
                move |colorpicker, _paramspec| {
                    let Some(canvas) = appwindow.active_tab_canvas() else {
                        return;
                    };
                    let fill_color = colorpicker.fill_color().into_compose_color();
                    let stroke_style = canvas.engine_ref().current_pen_style_w_override();

                    match stroke_style {
                        PenStyle::Selector => {
                            let widget_flags =
                                canvas.engine_mut().change_selection_fill_colors(fill_color);
                            appwindow.handle_widget_flags(widget_flags, &canvas);
                        }
                        PenStyle::Typewriter
                        | PenStyle::Brush
                        | PenStyle::Shaper
                        | PenStyle::Eraser
                        | PenStyle::Tools
                        | PenStyle::Stamp => {}
                    }

                    // We have a global colorpicker, so we apply it to all styles
                    appwindow
                        .engine_config()
                        .write()
                        .pens_config
                        .set_all_fill_colors(fill_color);
                }
            ),
        );
    }

    fn setup_tabview(&self, appwindow: &RnAppWindow) {
        self.setup_split_focus(appwindow);
        for tabview in self.tabviews() {
            self.setup_single_tabview(&tabview, appwindow);
        }
    }

    /// Give a pane the focus as soon as it is touched with the pen, the mouse or a finger.
    fn setup_split_focus(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();
        for (pane, is_split) in [(imp.main_pane.get(), false), (imp.split_pane.get(), true)] {
            let controller = gtk4::EventControllerLegacy::new();
            controller.set_propagation_phase(gtk4::PropagationPhase::Capture);
            controller.connect_event(clone!(
                #[weak(rename_to=overlays)]
                self,
                #[weak]
                appwindow,
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |_, event| {
                    if matches!(
                        event.event_type(),
                        gtk4::gdk::EventType::ButtonPress | gtk4::gdk::EventType::TouchBegin
                    ) {
                        overlays.set_split_active(is_split, &appwindow);
                    }
                    glib::Propagation::Proceed
                }
            ));
            pane.add_controller(controller);
        }
    }

    fn setup_single_tabview(&self, tabview: &adw::TabView, appwindow: &RnAppWindow) {
        let is_split = *tabview == self.split_tabview();

        tabview.connect_selected_page_notify(clone!(
            #[weak(rename_to=overlays)]
            self,
            #[weak]
            appwindow,
            move |tabview| {
                appwindow.tabs_set_unselected_inactive();
                // Activate the newly selected document of this pane, it is visible now.
                if let Some(page) = tabview.selected_page() {
                    let canvas = page.child().downcast::<RnCanvasWrapper>().unwrap().canvas();
                    let widget_flags = canvas.engine_mut().set_active(true);
                    appwindow.handle_widget_flags(widget_flags, &canvas);
                }
                if *tabview == overlays.active_tabview() {
                    appwindow.refresh_ui();
                    overlays.emit_active_canvas_changed();
                }
            }
        ));

        tabview.connect_page_attached(clone!(
            #[weak(rename_to=overlays)]
            self,
            #[weak]
            appwindow,
            move |_, page, _| {
                let canvaswrapper = page.child().downcast::<RnCanvasWrapper>().unwrap();
                canvaswrapper.init_reconnect(&appwindow);
                canvaswrapper.connect_to_tab_page(page);
                let widget_flags = canvaswrapper.canvas().engine_mut().set_active(true);
                appwindow.handle_widget_flags(widget_flags, &canvaswrapper.canvas());
                if is_split {
                    overlays.update_split_visibility(&appwindow);
                }
            }
        ));

        tabview.connect_page_detached(clone!(
            #[weak(rename_to=overlays)]
            self,
            #[weak]
            appwindow,
            move |_, page, _| {
                let canvaswrapper = page.child().downcast::<RnCanvasWrapper>().unwrap();
                let _ = canvaswrapper.canvas().engine_mut().set_active(false);
                canvaswrapper.disconnect_connections();
                if is_split {
                    overlays.update_split_visibility(&appwindow);
                } else {
                    // The left pane must never stay empty while the right one holds documents.
                    glib::idle_add_local_once(clone!(
                        #[weak]
                        overlays,
                        #[weak]
                        appwindow,
                        move || {
                            if overlays.tabview().n_pages() == 0 && overlays.split_shown() {
                                overlays.split_close(&appwindow);
                            }
                        }
                    ));
                }
            }
        ));

        tabview.connect_close_page(clone!(
            #[weak]
            appwindow,
            #[upgrade_or]
            glib::Propagation::Stop,
            move |_, page| {
                glib::spawn_future_local(clone!(
                    #[weak]
                    appwindow,
                    #[weak]
                    page,
                    async move {
                        let close_finish_confirm = if page
                            .child()
                            .downcast::<RnCanvasWrapper>()
                            .unwrap()
                            .canvas()
                            .unsaved_changes()
                        {
                            dialogs::dialog_close_tab(&appwindow, &page).await
                        } else {
                            true
                        };

                        appwindow.close_tab_finish(&page, close_finish_confirm);
                    }
                ));

                glib::Propagation::Stop
            }
        ));

        tabview.connect_setup_menu(clone!(
            #[weak(rename_to=overlays)]
            self,
            #[weak]
            appwindow,
            move |tabview, page| {
                if let Some(page) = page {
                    let action_active_tab_move_left = appwindow
                        .lookup_action("active-tab-move-left")
                        .unwrap()
                        .downcast::<gio::SimpleAction>()
                        .unwrap();
                    let action_active_tab_move_right = appwindow
                        .lookup_action("active-tab-move-right")
                        .unwrap()
                        .downcast::<gio::SimpleAction>()
                        .unwrap();
                    let action_active_tab_close = appwindow
                        .lookup_action("active-tab-close")
                        .unwrap()
                        .downcast::<gio::SimpleAction>()
                        .unwrap();
                    let action_active_tab_move_window = appwindow
                        .lookup_action("active-tab-move-to-new-window")
                        .unwrap()
                        .downcast::<gio::SimpleAction>()
                        .unwrap();

                    // The menu acts on the active tab, so focus this pane and select the page.
                    overlays.set_split_active(is_split, &appwindow);
                    tabview.set_selected_page(page);

                    let n_pages = tabview.n_pages();
                    let n_all_pages = appwindow.n_tabs_open() as i32;
                    let pos = tabview.page_position(page);
                    action_active_tab_move_left.set_enabled(pos > 0);
                    action_active_tab_move_right.set_enabled(pos + 1 < n_pages);
                    action_active_tab_close.set_enabled(n_all_pages > 1);
                    action_active_tab_move_window.set_enabled(n_all_pages > 1);
                }
            }
        ));

        tabview.connect_create_window(clone!(
            #[weak]
            appwindow,
            #[upgrade_or_default]
            move |_tab| {
                use crate::RnApp;
                if let Some(rn_app_out) = appwindow.application() {
                    let rnapp = rn_app_out.downcast::<RnApp>().unwrap();
                    Some(rnapp.new_appwindow_init_return_tab())
                } else {
                    None
                }
            }
        ));
    }

    pub(crate) fn progressbar_start_pulsing(&self) {
        const PULSE_INTERVAL: std::time::Duration = std::time::Duration::from_millis(300);

        self.imp()
            .progresspulses_active
            .set(self.imp().progresspulses_active.get().saturating_add(1));

        if let Some(src) =
            self.imp()
                .progresspulse_id
                .replace(Some(glib::source::timeout_add_local(
                    PULSE_INTERVAL,
                    clone!(
                        #[weak(rename_to=appwindow)]
                        self,
                        #[upgrade_or]
                        glib::ControlFlow::Break,
                        move || {
                            appwindow.progressbar().pulse();

                            glib::ControlFlow::Continue
                        }
                    ),
                )))
        {
            src.remove();
        }
    }

    pub(crate) fn progressbar_finish(&self) {
        const FINISH_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(300);

        self.progressbar().set_fraction(1.);
        self.imp()
            .progresspulses_active
            .set(self.imp().progresspulses_active.get().saturating_sub(1));

        if self.imp().progresspulses_active.get() == 0 {
            if let Some(src) = self.imp().progresspulse_id.take() {
                src.remove();
            }
            glib::source::timeout_add_local_once(
                FINISH_TIMEOUT,
                clone!(
                    #[weak(rename_to=appwindow)]
                    self,
                    move || {
                        appwindow.progressbar().set_fraction(0.);
                    }
                ),
            );
        }
    }

    #[allow(unused)]
    pub(crate) fn progressbar_abort(&self) {
        self.imp()
            .progresspulses_active
            .set(self.imp().progresspulses_active.get().saturating_sub(1));

        if self.imp().progresspulses_active.get() == 0 {
            if let Some(src) = self.imp().progresspulse_id.take() {
                src.remove();
            }
            self.progressbar().set_fraction(0.);
        }
    }

    pub(crate) fn dispatch_toast_w_button<F: Fn(&adw::Toast) + 'static>(
        &self,
        text: &str,
        button_label: &str,
        button_callback: F,
        timeout: Option<Duration>,
    ) -> glib::WeakRef<adw::Toast> {
        let toast = adw::Toast::builder()
            .title(text)
            .priority(adw::ToastPriority::High)
            .button_label(button_label)
            .timeout(timeout.map(|t| t.as_secs() as u32).unwrap_or(0))
            .build();
        toast.connect_button_clicked(button_callback);
        let toast_ref = glib::WeakRef::new();
        toast_ref.set(Some(&toast));
        self.toast_overlay().add_toast(toast);
        toast_ref
    }

    /// Ensures that only one toast per `singleton_toast` is queued at the same time by dismissing the previous toast.
    ///
    /// `singleton_toast` is a weak reference to a `Toast` which should be held somewhere by the caller.
    /// On subsequent calls the held reference will be replaced by one of the new dispatched toast.
    /// The caller should not modify this weak reference themselves.
    pub(crate) fn dispatch_toast_w_button_singleton<F: Fn(&adw::Toast) + 'static>(
        &self,
        text: &str,
        button_label: &str,
        button_callback: F,
        timeout: Option<Duration>,
        singleton_toast: &glib::WeakRef<adw::Toast>,
    ) {
        if let Some(previous_toast) = singleton_toast.upgrade() {
            previous_toast.dismiss();
        }
        singleton_toast.set(
            self.dispatch_toast_w_button(text, button_label, button_callback, timeout)
                .upgrade()
                .as_ref(),
        );
    }

    pub(crate) fn dispatch_toast_text(&self, text: &str, timeout: Option<Duration>) -> adw::Toast {
        let toast = adw::Toast::builder()
            .title(text)
            .priority(adw::ToastPriority::High)
            .timeout(timeout.map(|t| t.as_secs() as u32).unwrap_or(0))
            .build();
        self.toast_overlay().add_toast(toast.clone());
        toast
    }

    pub(crate) fn dispatch_toast_text_singleton(
        &self,
        text: &str,
        timeout: Option<Duration>,
        singleton_toast: &mut Option<adw::Toast>,
    ) {
        if let Some(previous_toast) = singleton_toast {
            previous_toast.dismiss();
        }
        *singleton_toast = Some(self.dispatch_toast_text(text, timeout));
    }

    pub(crate) fn dispatch_toast_error(&self, err: &str) -> adw::Toast {
        let toast = adw::Toast::builder()
            .title(err)
            .priority(adw::ToastPriority::High)
            .timeout(0)
            .build();
        self.toast_overlay().add_toast(toast.clone());
        error!("{err}");
        toast
    }
}
