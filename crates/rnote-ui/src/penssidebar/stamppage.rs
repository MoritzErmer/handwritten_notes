// Imports
use crate::RnAppWindow;
use gettextrs::gettext;
use gtk4::{
    ArrowType, Button, DrawingArea, FlowBox, Label, MenuButton, Orientation, Popover,
    SelectionMode, Separator, SpinButton, glib, glib::clone, prelude::*, subclass::prelude::*,
};
use rnote_compose::Color;
use rnote_engine::ext::GdkRGBAExt;
use rnote_engine::pens::PenStyle;
use rnote_engine::pens::pensconfig::StampConfig;
use rnote_engine::pens::stampcatalog::{StampCategory, StampType};
use std::cell::RefCell;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct RnStampPage {
        pub(crate) current_preview: RefCell<Option<DrawingArea>>,
        pub(crate) category_buttons: RefCell<Vec<MenuButton>>,
        pub(crate) stroke_width_spinner: RefCell<Option<SpinButton>>,
        pub(crate) scale_spinner: RefCell<Option<SpinButton>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnStampPage {
        const NAME: &'static str = "RnStampPage";
        type Type = super::RnStampPage;
        type ParentType = gtk4::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk4::BoxLayout>();
        }
    }

    impl ObjectImpl for RnStampPage {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            if let Some(layout) = obj
                .layout_manager()
                .and_then(|l| l.downcast::<gtk4::BoxLayout>().ok())
            {
                layout.set_orientation(Orientation::Vertical);
                layout.set_spacing(6);
            }
            obj.set_hexpand(false);
            obj.set_vexpand(false);
        }

        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for RnStampPage {}
}

glib::wrapper! {
    pub(crate) struct RnStampPage(ObjectSubclass<imp::RnStampPage>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for RnStampPage {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) fn stamp_name(stamp: StampType) -> String {
    match stamp {
        StampType::And => gettext("AND Gate"),
        StampType::Or => gettext("OR Gate"),
        StampType::Not => gettext("NOT Gate"),
        StampType::Nand => gettext("NAND Gate"),
        StampType::Nor => gettext("NOR Gate"),
        StampType::Xor => gettext("XOR Gate"),
        StampType::Xnor => gettext("XNOR Gate"),
        StampType::Buffer => gettext("Buffer"),
        StampType::IecAnd => gettext("AND Gate (IEC)"),
        StampType::IecOr => gettext("OR Gate (IEC)"),
        StampType::IecNot => gettext("NOT Gate (IEC)"),
        StampType::IecNand => gettext("NAND Gate (IEC)"),
        StampType::IecNor => gettext("NOR Gate (IEC)"),
        StampType::IecXor => gettext("XOR Gate (IEC)"),
        StampType::IecXnor => gettext("XNOR Gate (IEC)"),
        StampType::Mux => gettext("Multiplexer"),
        StampType::Demux => gettext("Demultiplexer"),
        StampType::DFlipFlop => gettext("D Flip-Flop"),
        StampType::Alu => gettext("ALU"),
        StampType::HalfAdder => gettext("Half Adder"),
        StampType::FullAdder => gettext("Full Adder"),
        StampType::Resistor => gettext("Resistor"),
        StampType::Capacitor => gettext("Capacitor"),
        StampType::Inductor => gettext("Inductor"),
        StampType::Diode => gettext("Diode"),
        StampType::VoltageSource => gettext("Voltage Source"),
        StampType::Ground => gettext("Ground"),
        StampType::Switch => gettext("Switch"),
        StampType::Lamp => gettext("Lamp"),
        StampType::TransistorNpn => gettext("NPN Transistor"),
        StampType::Arrow => gettext("Arrow"),
        StampType::DoubleArrow => gettext("Double Arrow"),
        StampType::Checkmark => gettext("Checkmark"),
        StampType::Cross => gettext("Cross"),
        StampType::Star => gettext("Star"),
        StampType::ClockWave => gettext("Clock Signal"),
        StampType::JunctionDot => gettext("Junction Dot"),
    }
}

fn category_name(category: StampCategory) -> String {
    match category {
        StampCategory::GatesAnsi => gettext("Logic Gates (US)"),
        StampCategory::GatesIec => gettext("Logic Gates (IEC)"),
        StampCategory::Blocks => gettext("Digital Blocks"),
        StampCategory::Circuit => gettext("Circuit Symbols"),
        StampCategory::Shapes => gettext("Arrows and Shapes"),
    }
}

/// A drawing area that shows a preview of a stamp in the current foreground color.
fn stamp_preview(stamp: StampType, width: i32, height: i32) -> DrawingArea {
    let area = DrawingArea::builder()
        .content_width(width)
        .content_height(height)
        .can_target(false)
        .build();
    set_preview_stamp(&area, stamp);
    area
}

fn set_preview_stamp(area: &DrawingArea, stamp: StampType) {
    let geometry = stamp.geometry();
    area.set_draw_func(move |area, cx, w, h| {
        let color: Color = area.color().into_compose_color();
        if let Err(e) = geometry.draw_fitted_to_cairo(cx, w as f64, h as f64, color, 1.5) {
            tracing::error!("Drawing stamp preview failed, Err: {e:?}");
        }
    });
    area.queue_draw();
}

impl RnStampPage {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    /// Sets the direction in which the stamp popovers open (away from the screen edge).
    pub(crate) fn set_popover_direction(&self, direction: ArrowType) {
        for button in self.imp().category_buttons.borrow().iter() {
            button.set_direction(direction);
        }
    }

    pub(crate) fn init(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();

        // The currently selected stamp
        let current_preview = stamp_preview(StampType::default(), 40, 40);
        current_preview.set_can_target(true);
        current_preview.set_margin_bottom(3);
        current_preview.set_parent(self);
        imp.current_preview.replace(Some(current_preview));

        self.append_separator();

        // One button per category, opening a popover with all stamps of that category
        let mut category_buttons = vec![];
        for category in StampCategory::ALL {
            let stamps = category.stamps();
            let Some(first) = stamps.first().copied() else {
                continue;
            };

            let flowbox = FlowBox::builder()
                .selection_mode(SelectionMode::None)
                .max_children_per_line(4)
                .min_children_per_line(4)
                .homogeneous(true)
                .row_spacing(3)
                .column_spacing(3)
                .build();
            let popover = Popover::new();
            let popover_box = gtk4::Box::new(Orientation::Vertical, 6);
            let title = Label::new(Some(&category_name(category)));
            title.add_css_class("heading");
            popover_box.append(&title);
            popover_box.append(&flowbox);
            popover.set_child(Some(&popover_box));

            for stamp in stamps {
                let button = Button::builder()
                    .child(&stamp_preview(stamp, 56, 44))
                    .tooltip_text(stamp_name(stamp))
                    .build();
                button.add_css_class("flat");
                button.connect_clicked(clone!(
                    #[weak(rename_to=stamppage)]
                    self,
                    #[weak]
                    appwindow,
                    #[weak]
                    popover,
                    move |_| {
                        appwindow
                            .engine_config()
                            .write()
                            .pens_config
                            .stamp_config
                            .stamp = stamp;
                        stamppage.refresh_ui(&appwindow);
                        popover.popdown();
                        appwindow.set_pen_style_with_lock(PenStyle::Stamp);
                    }
                ));
                flowbox.insert(&button, -1);
            }

            let menubutton = MenuButton::builder()
                .child(&stamp_preview(first, 32, 26))
                .popover(&popover)
                .tooltip_text(category_name(category))
                .direction(ArrowType::Left)
                .build();
            menubutton.add_css_class("flat");
            menubutton.set_parent(self);
            category_buttons.push(menubutton);
        }
        imp.category_buttons.replace(category_buttons);

        self.append_separator();

        // Stroke width
        let stroke_width_spinner = SpinButton::with_range(
            StampConfig::STROKE_WIDTH_MIN,
            StampConfig::STROKE_WIDTH_MAX,
            0.5,
        );
        stroke_width_spinner.set_orientation(Orientation::Vertical);
        stroke_width_spinner.set_digits(1);
        stroke_width_spinner.set_tooltip_text(Some(&gettext("Stamp Line Width")));
        stroke_width_spinner.connect_value_changed(clone!(
            #[weak]
            appwindow,
            move |spinner| {
                appwindow
                    .engine_config()
                    .write()
                    .pens_config
                    .stamp_config
                    .stroke_width = spinner.value();
            }
        ));
        stroke_width_spinner.set_parent(self);
        imp.stroke_width_spinner.replace(Some(stroke_width_spinner));

        // Size when placing with a click, in percent
        let scale_spinner = SpinButton::with_range(
            StampConfig::SCALE_MIN * 100.0,
            StampConfig::SCALE_MAX * 100.0,
            25.0,
        );
        scale_spinner.set_orientation(Orientation::Vertical);
        scale_spinner.set_digits(0);
        scale_spinner.set_tooltip_text(Some(&gettext(
            "Stamp Size in Percent (when placed with a tap, drag to choose any size)",
        )));
        scale_spinner.connect_value_changed(clone!(
            #[weak]
            appwindow,
            move |spinner| {
                appwindow
                    .engine_config()
                    .write()
                    .pens_config
                    .stamp_config
                    .scale = spinner.value() / 100.0;
            }
        ));
        scale_spinner.set_parent(self);
        imp.scale_spinner.replace(Some(scale_spinner));
    }

    fn append_separator(&self) {
        let separator = Separator::new(Orientation::Horizontal);
        separator.set_parent(self);
    }

    pub(crate) fn refresh_ui(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();
        let stamp_config = appwindow
            .engine_config()
            .read()
            .pens_config
            .stamp_config
            .clone();

        if let Some(preview) = imp.current_preview.borrow().as_ref() {
            set_preview_stamp(preview, stamp_config.stamp);
            preview.set_tooltip_text(Some(&stamp_name(stamp_config.stamp)));
        }
        if let Some(spinner) = imp.stroke_width_spinner.borrow().as_ref() {
            spinner.set_value(stamp_config.stroke_width);
        }
        if let Some(spinner) = imp.scale_spinner.borrow().as_ref() {
            spinner.set_value(stamp_config.scale * 100.0);
        }
    }
}
