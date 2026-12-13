// Imports
use crate::{appmenu::RnAppMenu, appwindow::RnAppWindow, canvasmenu::RnCanvasMenu};
use gettextrs::gettext;
use gtk4::{
    CompositeTemplate, Label, ToggleButton, Widget, glib, glib::clone, prelude::*,
    subclass::prelude::*,
};
use rnote_engine::document::Layout;
use std::cell::{Cell, RefCell};
use std::time::Duration;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/com/github/flxzt/rnote/ui/mainheader.ui")]
    pub(crate) struct RnMainHeader {
        #[template_child]
        pub(crate) headerbar: TemplateChild<adw::HeaderBar>,
        #[template_child]
        pub(crate) main_title: TemplateChild<adw::WindowTitle>,
        #[template_child]
        pub(crate) main_title_unsaved_indicator: TemplateChild<Label>,
        #[template_child]
        pub(crate) left_sidebar_reveal_toggle: TemplateChild<ToggleButton>,
        #[template_child]
        pub(crate) right_sidebar_reveal_toggle: TemplateChild<ToggleButton>,
        #[template_child]
        pub(crate) canvasmenu: TemplateChild<RnCanvasMenu>,
        #[template_child]
        pub(crate) appmenu: TemplateChild<RnAppMenu>,
        #[template_child]
        pub(crate) page_nav_box: TemplateChild<gtk4::Box>,
        #[template_child]
        pub(crate) page_nav_menubutton: TemplateChild<gtk4::MenuButton>,
        #[template_child]
        pub(crate) page_nav_spinbutton: TemplateChild<gtk4::SpinButton>,
        #[template_child]
        pub(crate) page_nav_count_label: TemplateChild<Label>,
        #[template_child]
        pub(crate) page_nav_go_button: TemplateChild<gtk4::Button>,

        pub(crate) page_nav_state: Cell<(usize, usize)>,
        pub(crate) page_nav_source: RefCell<Option<glib::SourceId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnMainHeader {
        const NAME: &'static str = "RnMainHeader";
        type Type = super::RnMainHeader;
        type ParentType = Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for RnMainHeader {
        fn constructed(&self) {
            self.parent_constructed();
        }

        fn dispose(&self) {
            if let Some(source) = self.page_nav_source.take() {
                source.remove();
            }
            self.dispose_template();
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }
    impl WidgetImpl for RnMainHeader {}
}

glib::wrapper! {
    pub(crate) struct RnMainHeader(ObjectSubclass<imp::RnMainHeader>)
        @extends Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for RnMainHeader {
    fn default() -> Self {
        Self::new()
    }
}

impl RnMainHeader {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn headerbar(&self) -> adw::HeaderBar {
        self.imp().headerbar.get()
    }

    pub(crate) fn main_title(&self) -> adw::WindowTitle {
        self.imp().main_title.get()
    }

    pub(crate) fn main_title_unsaved_indicator(&self) -> Label {
        self.imp().main_title_unsaved_indicator.get()
    }

    pub(crate) fn left_sidebar_reveal_toggle(&self) -> ToggleButton {
        self.imp().left_sidebar_reveal_toggle.get()
    }

    pub(crate) fn right_sidebar_reveal_toggle(&self) -> ToggleButton {
        self.imp().right_sidebar_reveal_toggle.get()
    }

    pub(crate) fn canvasmenu(&self) -> RnCanvasMenu {
        self.imp().canvasmenu.get()
    }

    pub(crate) fn appmenu(&self) -> RnAppMenu {
        self.imp().appmenu.get()
    }

    pub(crate) fn init(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();

        imp.canvasmenu.get().init(appwindow);
        imp.appmenu.get().init(appwindow);

        self.setup_page_navigation(appwindow);
    }

    /// Opens the "go to page" popover.
    pub(crate) fn open_go_to_page(&self) {
        let imp = self.imp();
        if imp.page_nav_box.is_visible() {
            imp.page_nav_menubutton.popup();
            imp.page_nav_spinbutton.grab_focus();
        }
    }

    fn setup_page_navigation(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();
        imp.page_nav_state.set((usize::MAX, usize::MAX));

        // Enter in the spin button commits the value and jumps to the page directly.
        // (GtkSpinButton's own "activate" signal requires pressing Enter twice when the value was typed in.)
        let key_controller = gtk4::EventControllerKey::builder()
            .propagation_phase(gtk4::PropagationPhase::Capture)
            .build();
        key_controller.connect_key_pressed(clone!(
            #[weak(rename_to=mainheader)]
            self,
            #[weak]
            appwindow,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, _| {
                if matches!(
                    key,
                    gtk4::gdk::Key::Return | gtk4::gdk::Key::KP_Enter | gtk4::gdk::Key::ISO_Enter
                ) {
                    mainheader.go_to_entered_page(&appwindow);
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            }
        ));
        imp.page_nav_spinbutton.add_controller(key_controller);
        imp.page_nav_go_button.connect_clicked(clone!(
            #[weak(rename_to=mainheader)]
            self,
            #[weak]
            appwindow,
            move |_| mainheader.go_to_entered_page(&appwindow)
        ));

        // Keep the page indicator up to date. Polling is used because the view can be changed in many ways
        // (scrolling, kinetic scrolling, zooming, keyboard, ..), and computing the current page is cheap.
        let source = glib::timeout_add_local(
            Duration::from_millis(200),
            clone!(
                #[weak(rename_to=mainheader)]
                self,
                #[weak]
                appwindow,
                #[upgrade_or]
                glib::ControlFlow::Break,
                move || {
                    mainheader.refresh_page_indicator(&appwindow);
                    glib::ControlFlow::Continue
                }
            ),
        );
        imp.page_nav_source.replace(Some(source));
    }

    fn go_to_entered_page(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();
        imp.page_nav_spinbutton.update();
        let page = (imp.page_nav_spinbutton.value() as usize).saturating_sub(1);
        if let Some(canvas) = appwindow.active_tab_canvas() {
            let widget_flags = canvas.engine_mut().go_to_page(page);
            appwindow.handle_widget_flags(widget_flags, &canvas);
            canvas.grab_focus();
        }
        imp.page_nav_menubutton.popdown();
    }

    /// Refreshes the page indicator ("current page / page count").
    pub(crate) fn refresh_page_indicator(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();
        let Some(canvas) = appwindow.active_tab_canvas() else {
            imp.page_nav_box.set_visible(false);
            return;
        };
        let (current, count) = {
            let engine = canvas.engine_ref();
            // Pages are only meaningful in layouts with a defined page structure
            let count = match engine.document.config.layout {
                Layout::FixedSize | Layout::ContinuousVertical => engine.doc_page_count(),
                Layout::SemiInfinite | Layout::Infinite => 0,
            };
            let current = engine.doc_current_page_index().unwrap_or(0);
            (current, count)
        };
        if (current, count) == imp.page_nav_state.get() {
            return;
        }
        imp.page_nav_state.set((current, count));

        imp.page_nav_box.set_visible(count > 0);
        if count == 0 {
            return;
        }
        imp.page_nav_menubutton
            .set_label(&format!("{} / {}", current + 1, count));
        imp.page_nav_count_label
            .set_label(&gettext("of {}").replace("{}", &count.to_string()));
        let adjustment = imp.page_nav_spinbutton.adjustment();
        adjustment.set_upper(count as f64);
        if !imp.page_nav_spinbutton.has_focus() {
            imp.page_nav_spinbutton.set_value((current + 1) as f64);
        }
    }
}
