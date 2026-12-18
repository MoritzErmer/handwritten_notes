//! Seite des Stempel-Werkzeugs in der Werkzeugleiste.
//!
//! Stempel werden aus der eigenen Handschrift gemacht: Handschrift mit dem Auswahlwerkzeug markieren und
//! „Als Stempel speichern" tippen. Hier wird der Stempel gewählt, die Größe eingestellt, und es lassen sich alle
//! Stellen auflisten, an denen ein Stempel in den Notizen steht.

// Imports
use crate::RnAppWindow;
use crate::stamps::{self, USAGE_THUMB_WIDTH, UsageHit};
use adw::prelude::*;
use gettextrs::gettext;
use gtk4::{
    Align, ArrowType, Button, DrawingArea, FlowBox, GestureClick, GestureLongPress, Label, ListBox,
    MenuButton, Orientation, Picture, PolicyType, Popover, ScrolledWindow, SelectionMode,
    Separator, SpinButton, ToggleButton, glib, glib::clone, subclass::prelude::*,
};
use rnote_engine::pens::PenStyle;
use rnote_engine::pens::pensconfig::StampConfig;
use rnote_engine::pens::stamplibrary::CustomStamp;
use std::cell::{Cell, RefCell};

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct RnStampPage {
        pub(crate) appwindow: glib::WeakRef<RnAppWindow>,
        pub(crate) current_preview: RefCell<Option<DrawingArea>>,
        pub(crate) menu_buttons: RefCell<Vec<MenuButton>>,
        pub(crate) scale_spinner: RefCell<Option<SpinButton>>,
        // Popover "Meine Stempel"
        pub(crate) library_flowbox: RefCell<Option<FlowBox>>,
        pub(crate) library_empty_label: RefCell<Option<Label>>,
        pub(crate) library_popover: RefCell<Option<Popover>>,
        pub(crate) library_title: RefCell<Option<Label>>,
        pub(crate) library_back_button: RefCell<Option<Button>>,
        pub(crate) library_new_folder_button: RefCell<Option<Button>>,
        /// Der in „Meine Stempel“ geöffnete Ordner. `None`: die oberste Ebene.
        pub(crate) current_folder: RefCell<Option<String>>,
        /// Die kleinen Menüs, die an den Stempel- und Ordnerknöpfen hängen.
        pub(crate) library_item_popovers: RefCell<Vec<Popover>>,
        // Popover "Fundstellen"
        pub(crate) usages_popover: RefCell<Option<Popover>>,
        pub(crate) usages_filter_box: RefCell<Option<gtk4::Box>>,
        pub(crate) usages_status: RefCell<Option<Label>>,
        pub(crate) usages_list: RefCell<Option<ListBox>>,
        pub(crate) usages_hits: RefCell<Vec<UsageHit>>,
        /// Nur Fundstellen dieses Stempels zeigen. `None`: alle.
        pub(crate) usages_filter: RefCell<Option<String>>,
        pub(crate) usages_searching: Cell<bool>,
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
            for popover in self.library_item_popovers.take() {
                popover.unparent();
            }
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

/// Eine Fläche, die einen Stempel klein zeigt. Ohne Stempel bleibt sie leer.
fn stamp_preview(stamp: Option<CustomStamp>, width: i32, height: i32) -> DrawingArea {
    let area = DrawingArea::builder()
        .content_width(width)
        .content_height(height)
        .can_target(false)
        .build();
    set_preview_stamp(&area, stamp);
    area
}

fn set_preview_stamp(area: &DrawingArea, stamp: Option<CustomStamp>) {
    area.set_draw_func(move |_area, cx, w, h| {
        let Some(stamp) = stamp.as_ref() else {
            return;
        };
        if let Err(e) = stamp.draw_fitted_to_cairo(cx, w as f64, h as f64) {
            tracing::error!("Drawing stamp preview failed, Err: {e:?}");
        }
    });
    area.queue_draw();
}

fn flat_icon_button(icon_name: &str, tooltip: &str) -> Button {
    let button = Button::from_icon_name(icon_name);
    button.set_tooltip_text(Some(tooltip));
    button.add_css_class("flat");
    button
}

impl RnStampPage {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    /// Sets the direction in which the stamp popovers open (away from the screen edge).
    pub(crate) fn set_popover_direction(&self, direction: ArrowType) {
        for button in self.imp().menu_buttons.borrow().iter() {
            button.set_direction(direction);
        }
    }

    pub(crate) fn init(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();
        imp.appwindow.set(Some(appwindow));

        // Der gewählte Stempel
        let current_preview = stamp_preview(None, 40, 40);
        current_preview.set_can_target(true);
        current_preview.set_margin_bottom(3);
        current_preview.set_parent(self);
        imp.current_preview.replace(Some(current_preview));

        self.append_separator();

        let library_button = MenuButton::builder()
            .icon_name("view-grid-symbolic")
            .popover(&self.build_library_popover(appwindow))
            .tooltip_text(gettext("My Stamps"))
            .direction(ArrowType::Left)
            .build();
        library_button.add_css_class("flat");
        library_button.set_parent(self);

        let save_button = flat_icon_button(
            "selection-save-stamp-symbolic",
            &gettext("Save Selection as Stamp"),
        );
        save_button.set_action_name(Some("win.selection-save-stamp"));
        save_button.set_parent(self);

        let usages_button = MenuButton::builder()
            .icon_name("stamp-usages-symbolic")
            .popover(&self.build_usages_popover(appwindow))
            .tooltip_text(gettext("Where Stamps Are Used"))
            .direction(ArrowType::Left)
            .build();
        usages_button.add_css_class("flat");
        usages_button.set_parent(self);

        imp.menu_buttons
            .replace(vec![library_button, usages_button]);

        self.append_separator();

        // Größe beim Setzen mit einem Tippen, in Prozent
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

        self.refresh_library(appwindow);
    }

    fn append_separator(&self) {
        let separator = Separator::new(Orientation::Horizontal);
        separator.set_parent(self);
    }

    fn build_library_popover(&self, appwindow: &RnAppWindow) -> Popover {
        let imp = self.imp();
        let popover = Popover::new();
        let vbox = gtk4::Box::new(Orientation::Vertical, 6);
        vbox.set_width_request(300);

        // Kopfzeile: zurück, Titel, neuer Ordner
        let header = gtk4::Box::new(Orientation::Horizontal, 3);
        let back_button = flat_icon_button("go-previous-symbolic", &gettext("All Stamps"));
        back_button.connect_clicked(clone!(
            #[weak(rename_to=stamppage)]
            self,
            #[weak]
            appwindow,
            move |_| stamppage.open_folder(&appwindow, None)
        ));
        header.append(&back_button);
        let title = Label::builder()
            .label(gettext("My Stamps"))
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        title.add_css_class("heading");
        header.append(&title);
        let new_folder_button = flat_icon_button("folder-new-symbolic", &gettext("New Folder"));
        new_folder_button.connect_clicked(clone!(
            #[weak(rename_to=stamppage)]
            self,
            #[weak]
            appwindow,
            move |_| stamppage.create_folder(&appwindow, None)
        ));
        header.append(&new_folder_button);
        vbox.append(&header);

        let empty_label = Label::builder()
            .label(gettext(
                "No stamps yet. Write something, select it with the selector and tap “Save Selection as Stamp”.",
            ))
            .wrap(true)
            .max_width_chars(30)
            .justify(gtk4::Justification::Center)
            .build();
        empty_label.add_css_class("dim-label");
        vbox.append(&empty_label);

        let flowbox = FlowBox::builder()
            .selection_mode(SelectionMode::None)
            .max_children_per_line(4)
            .min_children_per_line(3)
            .homogeneous(true)
            .row_spacing(3)
            .column_spacing(3)
            .build();
        let scroller = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .propagate_natural_height(true)
            .max_content_height(420)
            .child(&flowbox)
            .build();
        vbox.append(&scroller);

        let save_button = Button::with_label(&gettext("Save Selection as Stamp"));
        save_button.set_action_name(Some("win.selection-save-stamp"));
        save_button.connect_clicked(clone!(
            #[weak]
            popover,
            move |_| popover.popdown()
        ));
        vbox.append(&save_button);

        let hint = Label::builder()
            .label(gettext(
                "Hold a stamp or folder to rename, move or delete it",
            ))
            .wrap(true)
            .max_width_chars(34)
            .justify(gtk4::Justification::Center)
            .build();
        hint.add_css_class("dim-label");
        hint.add_css_class("caption");
        vbox.append(&hint);

        popover.set_child(Some(&vbox));
        popover.connect_show(clone!(
            #[weak(rename_to=stamppage)]
            self,
            #[weak]
            appwindow,
            move |_| stamppage.refresh_library(&appwindow)
        ));

        imp.library_flowbox.replace(Some(flowbox));
        imp.library_empty_label.replace(Some(empty_label));
        imp.library_title.replace(Some(title));
        imp.library_back_button.replace(Some(back_button));
        imp.library_new_folder_button
            .replace(Some(new_folder_button));
        imp.library_popover.replace(Some(popover.clone()));
        popover
    }

    /// Der in „Meine Stempel“ geöffnete Ordner. Neue Stempel landen dort.
    pub(crate) fn current_folder(&self) -> Option<String> {
        self.imp().current_folder.borrow().clone()
    }

    fn open_folder(&self, appwindow: &RnAppWindow, folder: Option<String>) {
        self.imp().current_folder.replace(folder);
        self.refresh_library(appwindow);
    }

    /// Baut die Knöpfe für die Ordner und Stempel der aktuellen Ebene neu auf.
    pub(crate) fn refresh_library(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();
        let lib = stamps::stamp_library();
        // ein gelöschter oder umbenannter Ordner ist nicht mehr da
        let folder = imp
            .current_folder
            .borrow()
            .clone()
            .filter(|f| lib.has_folder(f));
        imp.current_folder.replace(folder.clone());

        if let Some(title) = imp.library_title.borrow().as_ref() {
            title.set_label(&folder.clone().unwrap_or_else(|| gettext("My Stamps")));
        }
        if let Some(button) = imp.library_back_button.borrow().as_ref() {
            button.set_visible(folder.is_some());
        }
        if let Some(button) = imp.library_new_folder_button.borrow().as_ref() {
            button.set_visible(folder.is_none());
        }
        let folder_name = folder.clone().unwrap_or_default();
        let n_stamps = lib.stamps_in(&folder_name).count();
        let n_folders = if folder.is_none() {
            lib.folders.len()
        } else {
            0
        };
        if let Some(label) = imp.library_empty_label.borrow().as_ref() {
            label.set_visible(n_stamps + n_folders == 0);
            label.set_label(&if folder.is_some() {
                gettext("This folder is empty. Select handwriting and tap “Save Selection as Stamp” to save a stamp here, or move stamps here.")
            } else {
                gettext("No stamps yet. Write something, select it with the selector and tap “Save Selection as Stamp”.")
            });
        }
        let Some(flowbox) = imp.library_flowbox.borrow().clone() else {
            return;
        };
        for popover in imp.library_item_popovers.take() {
            popover.unparent();
        }
        flowbox.remove_all();
        if folder.is_none() {
            for name in lib.folders.iter() {
                let count = lib.stamps_in(name).count();
                flowbox.insert(&self.folder_button(appwindow, name.clone(), count), -1);
            }
        }
        for stamp in lib.stamps_in(&folder_name) {
            flowbox.insert(&self.library_button(appwindow, stamp.clone()), -1);
        }
    }

    fn folder_button(&self, appwindow: &RnAppWindow, name: String, count: usize) -> Button {
        let vbox = gtk4::Box::new(Orientation::Vertical, 2);
        let icon = gtk4::Image::from_icon_name("folder-symbolic");
        icon.set_pixel_size(32);
        icon.set_size_request(56, 36);
        vbox.append(&icon);
        vbox.append(&item_label(&name));
        let count_label = Label::new(Some(&count.to_string()));
        count_label.add_css_class("dim-label");
        count_label.add_css_class("caption");
        vbox.append(&count_label);
        let button = Button::builder().child(&vbox).tooltip_text(&name).build();
        button.add_css_class("flat");
        button.connect_clicked(clone!(
            #[weak(rename_to=stamppage)]
            self,
            #[weak]
            appwindow,
            #[strong]
            name,
            move |_| stamppage.open_folder(&appwindow, Some(name.clone()))
        ));

        let menu = MenuBox::new();
        menu.add(
            &gettext("Rename"),
            clone!(
                #[weak(rename_to=stamppage)]
                self,
                #[weak]
                appwindow,
                #[strong]
                name,
                move || stamppage.rename_folder(&appwindow, name.clone())
            ),
        );
        menu.add_destructive(
            &gettext("Delete Folder"),
            clone!(
                #[weak(rename_to=stamppage)]
                self,
                #[weak]
                appwindow,
                #[strong]
                name,
                move || stamppage.delete_folder(&appwindow, name.clone(), count)
            ),
        );
        self.attach_item_menu(&button, menu);
        button
    }

    fn library_button(&self, appwindow: &RnAppWindow, stamp: CustomStamp) -> Button {
        let vbox = gtk4::Box::new(Orientation::Vertical, 2);
        vbox.append(&stamp_preview(Some(stamp.clone()), 56, 44));
        vbox.append(&item_label(&stamp.name));
        let button = Button::builder()
            .child(&vbox)
            .tooltip_text(&stamp.name)
            .build();
        button.add_css_class("flat");
        let id = stamp.id.clone();
        button.connect_clicked(clone!(
            #[weak(rename_to=stamppage)]
            self,
            #[weak]
            appwindow,
            move |_| {
                appwindow
                    .engine_config()
                    .write()
                    .pens_config
                    .stamp_config
                    .stamp = Some(stamp.clone());
                stamppage.refresh_ui(&appwindow);
                if let Some(popover) = stamppage.imp().library_popover.borrow().as_ref() {
                    popover.popdown();
                }
                appwindow.set_pen_style_with_lock(PenStyle::Stamp);
            }
        ));

        let menu = MenuBox::new();
        menu.add(
            &gettext("Rename"),
            clone!(
                #[weak(rename_to=stamppage)]
                self,
                #[weak]
                appwindow,
                #[strong]
                id,
                move || stamppage.rename_stamp(&appwindow, id.clone())
            ),
        );
        // Verschieben: eine zweite Seite im selben Menü mit allen Ordnern
        let lib = stamps::stamp_library();
        let current = lib.stamp(&id).map(|s| s.folder.clone()).unwrap_or_default();
        let mut targets: Vec<(String, String)> = vec![];
        if !current.is_empty() {
            targets.push((String::new(), gettext("Out of the Folder")));
        }
        for f in lib.folders.iter().filter(|f| **f != current) {
            targets.push((f.clone(), f.clone()));
        }
        let move_page = menu.add_subpage(&gettext("Move to Folder"));
        for (folder, label) in targets {
            move_page.add(
                &label,
                clone!(
                    #[weak(rename_to=stamppage)]
                    self,
                    #[weak]
                    appwindow,
                    #[strong]
                    id,
                    move || {
                        stamps::modify_library(|lib| lib.move_stamp(&id, &folder));
                        stamppage.refresh_library_later(&appwindow);
                    }
                ),
            );
        }
        move_page.add(
            &gettext("New Folder…"),
            clone!(
                #[weak(rename_to=stamppage)]
                self,
                #[weak]
                appwindow,
                #[strong]
                id,
                move || stamppage.create_folder(&appwindow, Some(id.clone()))
            ),
        );
        menu.add(
            &gettext("Replace with Selection"),
            clone!(
                #[weak(rename_to=stamppage)]
                self,
                #[weak]
                appwindow,
                #[strong]
                id,
                move || {
                    if let Some(popover) = stamppage.imp().library_popover.borrow().as_ref() {
                        popover.popdown();
                    }
                    stamps::replace_stamp_with_selection(&appwindow, &id);
                }
            ),
        );
        menu.add_destructive(
            &gettext("Delete Stamp"),
            clone!(
                #[weak]
                appwindow,
                #[strong]
                id,
                move || {
                    stamps::modify_library(|lib| lib.remove_stamp(&id));
                    // nach dem Schließen des kleinen Menüs neu aufbauen, es hängt am Knopf
                    glib::idle_add_local_once(clone!(
                        #[weak]
                        appwindow,
                        move || stamps::sync_chosen_stamp(&appwindow)
                    ));
                }
            ),
        );
        self.attach_item_menu(&button, menu);
        button
    }

    /// Hängt ein Menü an einen Knopf, das sich mit Halten oder Rechtsklick öffnet.
    fn attach_item_menu(&self, button: &Button, menu: MenuBox) {
        let popover = Popover::new();
        popover.set_child(Some(&menu.stack));
        popover.set_parent(button);
        popover.connect_closed(clone!(
            #[strong(rename_to=stack)]
            menu.stack,
            move |_| stack.set_visible_child_name("main")
        ));
        for item_button in menu.all_items() {
            item_button.connect_clicked(clone!(
                #[weak]
                popover,
                move |_| popover.popdown()
            ));
        }
        let long_press = GestureLongPress::new();
        long_press.connect_pressed(clone!(
            #[weak]
            popover,
            #[weak]
            button,
            move |gesture, _, _| {
                gesture.set_state(gtk4::EventSequenceState::Claimed);
                // the click that ends the long press must not open the item
                button.set_sensitive(false);
                popover.popup();
                glib::timeout_add_local_once(
                    std::time::Duration::from_millis(400),
                    clone!(
                        #[weak]
                        button,
                        move || button.set_sensitive(true)
                    ),
                );
            }
        ));
        button.add_controller(long_press);
        let right_click = GestureClick::builder().button(3).build();
        right_click.connect_pressed(clone!(
            #[weak]
            popover,
            move |gesture, _, _, _| {
                gesture.set_state(gtk4::EventSequenceState::Claimed);
                popover.popup();
            }
        ));
        button.add_controller(right_click);
        self.imp().library_item_popovers.borrow_mut().push(popover);
    }

    /// Baut die Sammlung neu auf, nachdem das kleine Menü am Knopf geschlossen ist.
    fn refresh_library_later(&self, appwindow: &RnAppWindow) {
        glib::idle_add_local_once(clone!(
            #[weak(rename_to=stamppage)]
            self,
            #[weak]
            appwindow,
            move || stamppage.refresh_library(&appwindow)
        ));
    }

    /// Legt einen neuen Ordner an. Mit `move_stamp` wird dieser Stempel gleich hineingelegt.
    fn create_folder(&self, appwindow: &RnAppWindow, move_stamp: Option<String>) {
        glib::spawn_future_local(clone!(
            #[weak(rename_to=stamppage)]
            self,
            #[weak]
            appwindow,
            async move {
                let Some(name) = ask_name(
                    &appwindow,
                    &gettext("New Folder"),
                    "",
                    &gettext("Create"),
                    |name| !stamps::stamp_library().has_folder(name),
                )
                .await
                else {
                    return;
                };
                stamps::modify_library(|lib| {
                    lib.add_folder(&name);
                    if let Some(id) = move_stamp.as_ref() {
                        lib.move_stamp(id, &name);
                    }
                });
                stamppage.refresh_library(&appwindow);
            }
        ));
    }

    fn rename_folder(&self, appwindow: &RnAppWindow, old: String) {
        glib::spawn_future_local(clone!(
            #[weak(rename_to=stamppage)]
            self,
            #[weak]
            appwindow,
            async move {
                let old_name = old.clone();
                let Some(new) = ask_name(
                    &appwindow,
                    &gettext("Rename Folder"),
                    &old,
                    &gettext("Rename"),
                    move |name| name == old_name || !stamps::stamp_library().has_folder(name),
                )
                .await
                else {
                    return;
                };
                stamps::modify_library(|lib| lib.rename_folder(&old, &new));
                stamps::sync_chosen_stamp(&appwindow);
                stamppage.refresh_library(&appwindow);
            }
        ));
    }

    fn delete_folder(&self, appwindow: &RnAppWindow, name: String, count: usize) {
        if count == 0 {
            stamps::modify_library(|lib| lib.delete_folder(&name, false));
            self.refresh_library_later(appwindow);
            return;
        }
        glib::spawn_future_local(clone!(
            #[weak(rename_to=stamppage)]
            self,
            #[weak]
            appwindow,
            async move {
                let body = if count == 1 {
                    gettext("The folder contains one stamp.")
                } else {
                    gettext("The folder contains {} stamps.").replace("{}", &count.to_string())
                };
                let dialog = adw::AlertDialog::new(
                    Some(&gettext("Delete “{}”?").replace("{}", &name)),
                    Some(&body),
                );
                dialog.add_responses(&[
                    ("cancel", &gettext("Cancel")),
                    ("keep", &gettext("Keep Stamps")),
                    ("all", &gettext("Delete Stamps Too")),
                ]);
                dialog.set_response_appearance("all", adw::ResponseAppearance::Destructive);
                dialog.set_default_response(Some("keep"));
                dialog.set_close_response("cancel");
                let response = dialog.choose_future(Some(&appwindow)).await;
                let with_stamps = match response.as_str() {
                    "keep" => false,
                    "all" => true,
                    _ => return,
                };
                stamps::modify_library(|lib| lib.delete_folder(&name, with_stamps));
                stamps::sync_chosen_stamp(&appwindow);
                stamppage.refresh_library(&appwindow);
            }
        ));
    }

    fn rename_stamp(&self, appwindow: &RnAppWindow, id: String) {
        let Some(old) = stamps::stamp_library().stamp(&id).map(|s| s.name.clone()) else {
            return;
        };
        glib::spawn_future_local(clone!(
            #[weak]
            appwindow,
            async move {
                let Some(new) = ask_name(
                    &appwindow,
                    &gettext("Rename Stamp"),
                    &old,
                    &gettext("Rename"),
                    |_| true,
                )
                .await
                else {
                    return;
                };
                stamps::modify_library(|lib| lib.rename_stamp(&id, &new));
                stamps::sync_chosen_stamp(&appwindow);
            }
        ));
    }

    fn build_usages_popover(&self, appwindow: &RnAppWindow) -> Popover {
        let imp = self.imp();
        let popover = Popover::new();
        let vbox = gtk4::Box::new(Orientation::Vertical, 6);
        vbox.set_width_request(USAGE_THUMB_WIDTH + 40);

        let title = Label::new(Some(&gettext("Where Stamps Are Used")));
        title.add_css_class("heading");
        vbox.append(&title);

        // Filter: alle Stempel oder ein bestimmter
        let filter_box = gtk4::Box::new(Orientation::Horizontal, 3);
        let filter_scroller = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Automatic)
            .vscrollbar_policy(PolicyType::Never)
            .child(&filter_box)
            .build();
        vbox.append(&filter_scroller);

        let status = Label::builder()
            .wrap(true)
            .max_width_chars(34)
            .justify(gtk4::Justification::Center)
            .build();
        status.add_css_class("dim-label");
        vbox.append(&status);

        let list = ListBox::builder()
            .selection_mode(SelectionMode::None)
            .activate_on_single_click(true)
            .build();
        list.add_css_class("boxed-list");
        let scroller = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .min_content_height(120)
            .max_content_height(520)
            .propagate_natural_height(true)
            .child(&list)
            .build();
        vbox.append(&scroller);

        list.connect_row_activated(clone!(
            #[weak(rename_to=stamppage)]
            self,
            #[weak]
            appwindow,
            #[weak]
            popover,
            move |_, row| {
                let index = row.widget_name().parse::<usize>().ok();
                let Some(hit) =
                    index.and_then(|i| stamppage.imp().usages_hits.borrow().get(i).cloned())
                else {
                    return;
                };
                popover.popdown();
                glib::spawn_future_local(clone!(
                    #[weak]
                    appwindow,
                    async move {
                        stamps::go_to_usage(&appwindow, &hit).await;
                    }
                ));
            }
        ));

        popover.set_child(Some(&vbox));
        popover.connect_show(clone!(
            #[weak(rename_to=stamppage)]
            self,
            #[weak]
            appwindow,
            move |_| stamppage.search_usages(&appwindow)
        ));

        imp.usages_filter_box.replace(Some(filter_box));
        imp.usages_status.replace(Some(status));
        imp.usages_list.replace(Some(list));
        imp.usages_popover.replace(Some(popover.clone()));
        popover
    }

    fn rebuild_usages_filter(&self) {
        let imp = self.imp();
        let Some(filter_box) = imp.usages_filter_box.borrow().clone() else {
            return;
        };
        while let Some(child) = filter_box.first_child() {
            filter_box.remove(&child);
        }
        let library = stamps::library();
        let current = imp.usages_filter.borrow().clone();
        // Ein gelöschter Stempel als Filter zeigt sonst nichts mehr an
        if current
            .as_ref()
            .is_some_and(|id| !library.iter().any(|s| &s.id == id))
        {
            imp.usages_filter.replace(None);
        }

        let all = ToggleButton::with_label(&gettext("All"));
        all.add_css_class("flat");
        all.set_active(imp.usages_filter.borrow().is_none());
        all.connect_toggled(clone!(
            #[weak(rename_to=stamppage)]
            self,
            move |toggle| {
                if toggle.is_active() {
                    stamppage.imp().usages_filter.replace(None);
                    stamppage.rebuild_usages_list();
                }
            }
        ));
        filter_box.append(&all);

        for stamp in library {
            let toggle = ToggleButton::builder()
                .child(&stamp_preview(Some(stamp.clone()), 36, 24))
                .tooltip_text(&stamp.name)
                .group(&all)
                .build();
            toggle.add_css_class("flat");
            toggle.set_active(imp.usages_filter.borrow().as_ref() == Some(&stamp.id));
            let id = stamp.id.clone();
            toggle.connect_toggled(clone!(
                #[weak(rename_to=stamppage)]
                self,
                move |toggle| {
                    if toggle.is_active() {
                        stamppage.imp().usages_filter.replace(Some(id.clone()));
                        stamppage.rebuild_usages_list();
                    }
                }
            ));
            filter_box.append(&toggle);
        }
    }

    fn search_usages(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();
        self.rebuild_usages_filter();
        if imp.usages_searching.get() {
            return;
        }
        imp.usages_searching.set(true);
        if let Some(status) = imp.usages_status.borrow().as_ref() {
            status.set_label(&gettext("Searching…"));
            status.set_visible(true);
        }
        let scale_factor = self.scale_factor();
        glib::spawn_future_local(clone!(
            #[weak(rename_to=stamppage)]
            self,
            #[weak]
            appwindow,
            async move {
                let hits = stamps::find_usages(&appwindow, scale_factor).await;
                stamppage.imp().usages_searching.set(false);
                stamppage.imp().usages_hits.replace(hits);
                stamppage.rebuild_usages_list();
            }
        ));
    }

    fn rebuild_usages_list(&self) {
        let imp = self.imp();
        let Some(list) = imp.usages_list.borrow().clone() else {
            return;
        };
        list.remove_all();
        let filter = imp.usages_filter.borrow().clone();
        let hits = imp.usages_hits.borrow().clone();
        let mut n_shown = 0;
        for (index, hit) in hits.iter().enumerate() {
            if filter.as_ref().is_some_and(|id| id != &hit.usage.stamp_id) {
                continue;
            }
            n_shown += 1;
            list.append(&usage_row(index, hit));
        }

        if let Some(status) = imp.usages_status.borrow().as_ref() {
            if imp.usages_searching.get() {
                return;
            }
            let dir_name = imp
                .appwindow
                .upgrade()
                .and_then(|appwindow| stamps::search_dir(&appwindow))
                .and_then(|dir| dir.file_name().map(|n| n.to_string_lossy().to_string()));
            let text = match (n_shown, dir_name) {
                (0, Some(dir)) => {
                    gettext("No stamps found in the open notes and in “{}”").replace("{}", &dir)
                }
                (0, None) => gettext("No stamps found in the open notes"),
                (1, _) => gettext("One place"),
                (n, _) => gettext("{} places").replace("{}", &n.to_string()),
            };
            status.set_label(&text);
        }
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
            let tooltip = stamp_config
                .stamp
                .as_ref()
                .map(|s| s.name.clone())
                .unwrap_or_else(|| gettext("No stamp chosen yet"));
            set_preview_stamp(preview, stamp_config.stamp);
            preview.set_tooltip_text(Some(&tooltip));
        }
        if let Some(spinner) = imp.scale_spinner.borrow().as_ref() {
            spinner.set_value(stamp_config.scale * 100.0);
        }
    }
}

/// Eine Zeile der Fundstellen: Name der Notiz und Seite, darunter die Stelle klein.
fn usage_row(index: usize, hit: &UsageHit) -> gtk4::ListBoxRow {
    let vbox = gtk4::Box::new(Orientation::Vertical, 4);
    vbox.set_margin_top(6);
    vbox.set_margin_bottom(6);
    vbox.set_margin_start(6);
    vbox.set_margin_end(6);

    let mut text = hit.title.clone();
    if let Some(page) = hit.usage.page {
        text.push_str(" · ");
        text.push_str(&gettext("Page {}").replace("{}", &(page + 1).to_string()));
    }
    let label = Label::builder()
        .label(text)
        .halign(Align::Start)
        .ellipsize(gtk4::pango::EllipsizeMode::Middle)
        .build();
    vbox.append(&label);

    if let Some(texture) = hit.texture.as_ref() {
        let picture = Picture::for_paintable(texture);
        picture.set_can_shrink(true);
        picture.set_content_fit(gtk4::ContentFit::Contain);
        picture.set_halign(Align::Start);
        let height = (USAGE_THUMB_WIDTH as f64 * texture.height() as f64
            / texture.width().max(1) as f64)
            .round() as i32;
        picture.set_size_request(USAGE_THUMB_WIDTH, height.clamp(16, 160));
        vbox.append(&picture);
    }

    let row = gtk4::ListBoxRow::builder()
        .child(&vbox)
        .activatable(true)
        .build();
    row.set_widget_name(&index.to_string());
    row
}

/// Der Name unter einem Stempel oder Ordner.
fn item_label(text: &str) -> Label {
    let label = Label::builder()
        .label(text)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .max_width_chars(8)
        .build();
    label.add_css_class("caption");
    label
}

/// Fragt nach einem Namen. `valid` prüft, ob der Name frei ist. `None`, wenn abgebrochen wurde.
async fn ask_name(
    appwindow: &RnAppWindow,
    heading: &str,
    initial: &str,
    confirm: &str,
    valid: impl Fn(&str) -> bool + 'static,
) -> Option<String> {
    let dialog = adw::AlertDialog::new(Some(heading), None);
    dialog.add_responses(&[("cancel", &gettext("Cancel")), ("ok", confirm)]);
    dialog.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("ok"));
    dialog.set_close_response("cancel");
    let entry = gtk4::Entry::builder()
        .text(initial)
        .activates_default(true)
        .build();
    let check = move |entry: &gtk4::Entry, dialog: &adw::AlertDialog| {
        let name = entry.text();
        let name = name.trim();
        let ok = !name.is_empty() && valid(name);
        dialog.set_response_enabled("ok", ok);
        if ok || name.is_empty() {
            entry.remove_css_class("error");
        } else {
            entry.add_css_class("error");
        }
    };
    check(&entry, &dialog);
    entry.connect_changed(clone!(
        #[weak]
        dialog,
        move |entry| check(entry, &dialog)
    ));
    dialog.set_extra_child(Some(&entry));
    entry.grab_focus();
    let response = dialog.choose_future(Some(appwindow)).await;
    let name = entry.text().trim().to_string();
    (response == "ok" && !name.is_empty()).then_some(name)
}

/// Ein kleines Menü aus Knöpfen, mit Unterseiten (etwa „In Ordner verschieben“).
struct MenuBox {
    stack: gtk4::Stack,
    main: gtk4::Box,
    pages: RefCell<Vec<gtk4::Box>>,
}

/// Eine Unterseite eines [MenuBox].
struct MenuPage {
    list: gtk4::Box,
}

/// Knöpfe mit dieser Klasse blättern nur im Menü und schließen es nicht.
const MENU_NAV_CLASS: &str = "stamp-menu-nav";

fn menu_item(label: &str, destructive: bool) -> Button {
    let text = Label::builder().label(label).halign(Align::Start).build();
    let button = Button::builder().child(&text).build();
    button.add_css_class("flat");
    if destructive {
        button.add_css_class("destructive-action");
    }
    button
}

impl MenuBox {
    fn new() -> Self {
        let stack = gtk4::Stack::builder()
            .transition_type(gtk4::StackTransitionType::SlideLeftRight)
            .vhomogeneous(false)
            .interpolate_size(true)
            .build();
        let main = gtk4::Box::new(Orientation::Vertical, 0);
        stack.add_named(&main, Some("main"));
        Self {
            stack,
            main: main.clone(),
            pages: RefCell::new(vec![main]),
        }
    }

    fn add(&self, label: &str, f: impl Fn() + 'static) {
        let button = menu_item(label, false);
        button.connect_clicked(move |_| f());
        self.main.append(&button);
    }

    fn add_destructive(&self, label: &str, f: impl Fn() + 'static) {
        let button = menu_item(label, true);
        button.connect_clicked(move |_| f());
        self.main.append(&button);
    }

    /// Ein Eintrag, der eine Unterseite öffnet. Die Unterseite hat oben einen Zurück-Knopf.
    fn add_subpage(&self, label: &str) -> MenuPage {
        let name = format!("sub{}", self.pages.borrow().len());
        let opener = menu_item(&format!("{label} ›"), false);
        opener.add_css_class(MENU_NAV_CLASS);
        let stack = self.stack.clone();
        let target = name.clone();
        opener.connect_clicked(move |_| stack.set_visible_child_name(&target));
        self.main.append(&opener);

        let list = gtk4::Box::new(Orientation::Vertical, 0);
        let back = menu_item(&format!("‹ {label}"), false);
        back.add_css_class(MENU_NAV_CLASS);
        back.add_css_class("heading");
        let stack = self.stack.clone();
        back.connect_clicked(move |_| stack.set_visible_child_name("main"));
        list.append(&back);
        list.append(&Separator::new(Orientation::Horizontal));
        self.stack.add_named(&list, Some(&name));
        self.pages.borrow_mut().push(list.clone());
        MenuPage { list }
    }

    /// Alle Einträge, die etwas tun (nicht die zum Blättern). Nach einem Tippen darauf schließt das Menü.
    fn all_items(&self) -> Vec<Button> {
        let mut items = vec![];
        for page in self.pages.borrow().iter() {
            let mut child = page.first_child();
            while let Some(widget) = child {
                if let Ok(button) = widget.clone().downcast::<Button>()
                    && !button.has_css_class(MENU_NAV_CLASS)
                {
                    items.push(button);
                }
                child = widget.next_sibling();
            }
        }
        items
    }
}

impl MenuPage {
    fn add(&self, label: &str, f: impl Fn() + 'static) {
        let button = menu_item(label, false);
        button.connect_clicked(move |_| f());
        self.list.append(&button);
    }
}
