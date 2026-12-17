// Imports
use crate::RnAppWindow;
use gettextrs::gettext;
use gtk4::{
    Box, Button, CompositeTemplate, EventControllerLegacy, TemplateChild, ToggleButton, Widget,
    glib::{self, clone},
    prelude::*,
    subclass::prelude::*,
};
use rnote_engine::pens::pensconfig::brushconfig::BrushStyle;
use rnote_engine::pens::{PenMode, PenStyle};

mod imp {
    use super::*;

    #[derive(Default, Debug, CompositeTemplate)]
    #[template(resource = "/com/github/flxzt/rnote/ui/penpicker.ui")]
    pub(crate) struct RnPenPicker {
        #[template_child]
        pub(crate) toolbox: TemplateChild<Box>,
        #[template_child]
        pub(crate) brush_toggle: TemplateChild<ToggleButton>,
        #[template_child]
        pub(crate) highlighter_toggle: TemplateChild<ToggleButton>,
        /// The brush style that is restored when switching from the highlighter back to the brush.
        pub(crate) last_regular_brush_style: std::cell::Cell<Option<BrushStyle>>,
        #[template_child]
        pub(crate) shaper_toggle: TemplateChild<ToggleButton>,
        #[template_child]
        pub(crate) stamp_toggle: TemplateChild<ToggleButton>,
        #[template_child]
        pub(crate) typewriter_toggle: TemplateChild<ToggleButton>,
        #[template_child]
        pub(crate) eraser_toggle: TemplateChild<ToggleButton>,
        #[template_child]
        pub(crate) selector_toggle: TemplateChild<ToggleButton>,
        #[template_child]
        pub(crate) tools_toggle: TemplateChild<ToggleButton>,
        #[template_child]
        pub(crate) undo_button: TemplateChild<Button>,
        #[template_child]
        pub(crate) redo_button: TemplateChild<Button>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnPenPicker {
        const NAME: &'static str = "RnPenPicker";
        type Type = super::RnPenPicker;
        type ParentType = Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for RnPenPicker {
        fn dispose(&self) {
            self.dispose_template();
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for RnPenPicker {}
}

glib::wrapper! {
    pub(crate) struct RnPenPicker(ObjectSubclass<imp::RnPenPicker>)
        @extends Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for RnPenPicker {
    fn default() -> Self {
        Self::new()
    }
}

impl RnPenPicker {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    #[allow(unused)]
    pub(crate) fn brush_toggle(&self) -> ToggleButton {
        self.imp().brush_toggle.get()
    }

    #[allow(unused)]
    pub(crate) fn highlighter_toggle(&self) -> ToggleButton {
        self.imp().highlighter_toggle.get()
    }

    /// Activates the brush or the highlighter toggle, depending on the brush style.
    pub(crate) fn set_brush_toggles_active(&self, brush_style: BrushStyle) {
        if brush_style == BrushStyle::Marker {
            self.imp().highlighter_toggle.set_active(true);
        } else {
            self.imp().last_regular_brush_style.set(Some(brush_style));
            self.imp().brush_toggle.set_active(true);
        }
    }

    pub(crate) fn shaper_toggle(&self) -> ToggleButton {
        self.imp().shaper_toggle.get()
    }

    pub(crate) fn stamp_toggle(&self) -> ToggleButton {
        self.imp().stamp_toggle.get()
    }

    pub(crate) fn typewriter_toggle(&self) -> ToggleButton {
        self.imp().typewriter_toggle.get()
    }

    pub(crate) fn eraser_toggle(&self) -> ToggleButton {
        self.imp().eraser_toggle.get()
    }

    pub(crate) fn selector_toggle(&self) -> ToggleButton {
        self.imp().selector_toggle.get()
    }

    pub(crate) fn tools_toggle(&self) -> ToggleButton {
        self.imp().tools_toggle.get()
    }

    pub(crate) fn undo_button(&self) -> Button {
        self.imp().undo_button.get()
    }

    pub(crate) fn redo_button(&self) -> Button {
        self.imp().redo_button.get()
    }

    fn apply_brush_style(&self, appwindow: &RnAppWindow, brush_style: BrushStyle) {
        appwindow
            .engine_config()
            .write()
            .pens_config
            .brush_config
            .style = brush_style;
        appwindow
            .overlays()
            .penssidebar()
            .brush_page()
            .refresh_ui(appwindow);
        appwindow.sync_brush_colors();
    }

    pub(crate) fn init(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();

        // controller to switch pen mode when hovering with a pen/eraser over the toolbox toolbar
        let pointer_controller_toolbox = EventControllerLegacy::builder()
            .name("pointer_controller_toolbar")
            .propagation_phase(gtk4::PropagationPhase::Bubble)
            .build();

        pointer_controller_toolbox.connect_event(clone!(
            #[weak]
            appwindow,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, event| {
                if let Some(canvas) = appwindow.active_tab_canvas()
                    && let Some(device) = event.device_tool()
                {
                    match device.tool_type() {
                        gtk4::gdk::DeviceToolType::Pen => {
                            let widget_flags = canvas.engine_mut().change_pen_mode(PenMode::Pen);
                            canvas.emit_handle_widget_flags(widget_flags);
                        }
                        gtk4::gdk::DeviceToolType::Eraser => {
                            let widget_flags = canvas.engine_mut().change_pen_mode(PenMode::Eraser);
                            canvas.emit_handle_widget_flags(widget_flags);
                        }
                        _ => {}
                    }
                }

                glib::Propagation::Proceed
            }
        ));

        imp.toolbox.add_controller(pointer_controller_toolbox);

        imp.brush_toggle.connect_toggled(clone!(
            #[weak(rename_to=penpicker)]
            self,
            #[weak]
            appwindow,
            move |brush_toggle| {
                if brush_toggle.is_active() {
                    // Coming from the highlighter: restore the previous regular brush style
                    let current = appwindow
                        .engine_config()
                        .read()
                        .pens_config
                        .brush_config
                        .style;
                    if current == BrushStyle::Marker {
                        let restore = penpicker
                            .imp()
                            .last_regular_brush_style
                            .get()
                            .unwrap_or(BrushStyle::Solid);
                        penpicker.apply_brush_style(&appwindow, restore);
                    }
                    appwindow.set_pen_style_with_lock(PenStyle::Brush);
                }
            }
        ));

        imp.highlighter_toggle.connect_toggled(clone!(
            #[weak(rename_to=penpicker)]
            self,
            #[weak]
            appwindow,
            move |highlighter_toggle| {
                if highlighter_toggle.is_active() {
                    let current = appwindow
                        .engine_config()
                        .read()
                        .pens_config
                        .brush_config
                        .style;
                    if current != BrushStyle::Marker {
                        penpicker.imp().last_regular_brush_style.set(Some(current));
                        penpicker.apply_brush_style(&appwindow, BrushStyle::Marker);
                    }
                    appwindow.set_pen_style_with_lock(PenStyle::Brush);
                }
            }
        ));

        imp.shaper_toggle.connect_toggled(clone!(
            #[weak]
            appwindow,
            move |shaper_toggle| {
                if shaper_toggle.is_active() {
                    appwindow.set_pen_style_with_lock(PenStyle::Shaper);
                }
            }
        ));

        imp.stamp_toggle.connect_toggled(clone!(
            #[weak]
            appwindow,
            move |stamp_toggle| {
                if stamp_toggle.is_active() {
                    appwindow.set_pen_style_with_lock(PenStyle::Stamp);
                    let no_stamp = appwindow
                        .engine_config()
                        .read()
                        .pens_config
                        .stamp_config
                        .stamp
                        .is_none();
                    if no_stamp {
                        appwindow.overlays().dispatch_toast_text(
                            &gettext(
                                "No stamp yet: select your handwriting and tap “Save Selection as Stamp”",
                            ),
                            crate::overlays::TEXT_TOAST_TIMEOUT_DEFAULT,
                        );
                    }
                }
            }
        ));

        imp.typewriter_toggle.connect_toggled(clone!(
            #[weak]
            appwindow,
            move |typewriter_toggle| {
                if typewriter_toggle.is_active() {
                    appwindow.set_pen_style_with_lock(PenStyle::Typewriter);
                }
            }
        ));

        imp.eraser_toggle.get().connect_toggled(clone!(
            #[weak]
            appwindow,
            move |eraser_toggle| {
                if eraser_toggle.is_active() {
                    appwindow.set_pen_style_with_lock(PenStyle::Eraser);
                }
            }
        ));

        imp.selector_toggle.get().connect_toggled(clone!(
            #[weak]
            appwindow,
            move |selector_toggle| {
                if selector_toggle.is_active() {
                    appwindow.set_pen_style_with_lock(PenStyle::Selector);
                }
            }
        ));

        imp.tools_toggle.get().connect_toggled(clone!(
            #[weak]
            appwindow,
            move |tools_toggle| {
                if tools_toggle.is_active() {
                    appwindow.set_pen_style_with_lock(PenStyle::Tools);
                }
            }
        ));
    }
}
