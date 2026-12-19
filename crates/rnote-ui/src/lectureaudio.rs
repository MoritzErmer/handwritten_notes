//! Vorlesung aufnehmen: Seite "Audio" in der Seitenleiste und eine kleine Anzeige auf der Zeichenfläche.
//!
//! Während der Aufnahme merkt sich jeder neue Strich, an welcher Stelle der Aufnahme er geschrieben wurde.
//! Bei der Wiedergabe springt der Ton beim Blättern an die Stelle, an der auf der sichtbaren Seite das
//! Schreiben begann.

// Imports
use crate::{RnAppWindow, RnCanvas};
use gtk4::{
    Adjustment, Align, Button, DropDown, Image, Label, LevelBar, Orientation, PolicyType, Scale,
    ScrolledWindow, StringList, Switch, Widget, gio, glib, glib::clone, prelude::*,
    subclass::prelude::*,
};
use p2d::bounding_volume::{Aabb, BoundingVolume};
use p2d::math::Vector2;
use rnote_engine::lectureaudio::{AudioRecording, format_ms};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tracing::error;

/// Wie oft Zeit und Regler aktualisiert werden, solange etwas läuft.
const TICK: Duration = Duration::from_millis(250);
/// Wartezeit nach dem Blättern, bevor die Wiedergabe springt.
const FOLLOW_DELAY: Duration = Duration::from_millis(350);
/// Sprungweite der Vor- und Zurück-Knöpfe.
const SKIP_MS: u32 = 10_000;
/// Unter diesem Pegel gilt der Eingang als still.
const SILENCE_LEVEL: f32 = 0.004;
/// So lange darf es still sein, bevor gewarnt wird.
const SILENCE_WARN_AFTER: Duration = Duration::from_secs(4);
const NO_SOUND_TEXT: &str = "Es kommt kein Ton an. Ist das Mikrofon stummgeschaltet, ausgesteckt \
     oder in den Windows-Einstellungen (Datenschutz › Mikrofon) für Desktop-Apps gesperrt?";

fn icon_button(icon_name: &str, tooltip: &str) -> Button {
    let button = Button::from_icon_name(icon_name);
    button.set_tooltip_text(Some(tooltip));
    button.add_css_class("circular");
    button
}

fn heading(text: &str) -> Label {
    let label = Label::new(Some(text));
    label.set_xalign(0.0);
    label.add_css_class("heading");
    label
}

fn hint(text: &str) -> Label {
    let label = Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.add_css_class("dim-label");
    label.add_css_class("caption");
    label
}

/// Name einer Aufnahme für die Auswahlliste.
fn recording_title(rec: &AudioRecording) -> String {
    let date = chrono::DateTime::from_timestamp(rec.started, 0)
        .map(|d| {
            d.with_timezone(&chrono::Local)
                .format("%d.%m.%Y %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| format!("Aufnahme {}", rec.id));
    if rec.duration_ms > 0 {
        format!("{date} · {}", format_ms(rec.duration_ms))
    } else {
        date
    }
}

/// Ordner für neue Aufnahmen: neben dem Dokument, sonst im Datenordner der App.
fn recordings_dir(canvas: &RnCanvas) -> (PathBuf, String) {
    if let Some(path) = canvas.output_file().and_then(|f| f.path())
        && let (Some(dir), Some(stem)) = (path.parent(), path.file_stem())
    {
        let stem = stem.to_string_lossy().into_owned();
        return (dir.join(format!("{stem} Audio")), stem);
    }
    (
        glib::user_data_dir().join("rnote").join("recordings"),
        "Aufnahme".to_string(),
    )
}

fn new_recording_path(canvas: &RnCanvas) -> PathBuf {
    let (dir, stem) = recordings_dir(canvas);
    let now = chrono::Local::now().format("%Y-%m-%d %H-%M-%S");
    dir.join(format!("{stem} {now}.wav"))
}

/// Findet die Datei einer Aufnahme, auch wenn der Ordner mit dem Dokument verschoben wurde.
fn resolve_recording_file(canvas: &RnCanvas, rec: &AudioRecording) -> Option<PathBuf> {
    let stored = PathBuf::from(&rec.file);
    if stored.is_file() {
        return Some(stored);
    }
    let name = rec.file_name();
    if name.is_empty() {
        return None;
    }
    let (dir, _) = recordings_dir(canvas);
    let candidates = [
        dir.join(&name),
        glib::user_data_dir()
            .join("rnote")
            .join("recordings")
            .join(&name),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct RnLectureAudio {
        pub(crate) appwindow: glib::WeakRef<RnAppWindow>,
        /// Der Tab, in dem gerade aufgenommen wird. Kann ein anderer als der aktive sein.
        pub(crate) recording_canvas: glib::WeakRef<RnCanvas>,

        pub(crate) record_button: RefCell<Option<Button>>,
        pub(crate) pause_button: RefCell<Option<Button>>,
        pub(crate) stop_button: RefCell<Option<Button>>,
        pub(crate) record_label: RefCell<Option<Label>>,

        pub(crate) playback_box: RefCell<Option<gtk4::Box>>,
        pub(crate) empty_label: RefCell<Option<Label>>,
        pub(crate) recording_dropdown: RefCell<Option<DropDown>>,
        pub(crate) recording_names: RefCell<Option<StringList>>,
        /// Die Ids der Aufnahmen in der Reihenfolge der Auswahlliste.
        pub(crate) recording_ids: RefCell<Vec<u32>>,
        pub(crate) scale: RefCell<Option<Scale>>,
        pub(crate) time_label: RefCell<Option<Label>>,
        pub(crate) play_button: RefCell<Option<Button>>,
        pub(crate) follow_switch: RefCell<Option<Switch>>,
        pub(crate) notes_follow_switch: RefCell<Option<Switch>>,
        pub(crate) level_bar: RefCell<Option<LevelBar>>,

        /// Aufnahme-Knöpfe oben in der Kopfleiste.
        pub(crate) header_record: RefCell<Option<Button>>,
        pub(crate) header_level: RefCell<Option<LevelBar>>,
        pub(crate) header_label: RefCell<Option<Label>>,
        pub(crate) header_warning: RefCell<Option<Image>>,
        pub(crate) header_pause: RefCell<Option<Button>>,
        pub(crate) header_stop: RefCell<Option<Button>>,
        /// Seit wann der Eingang still ist, und ob dazu schon eine Meldung kam.
        pub(crate) silent_since: Cell<Option<Instant>>,
        pub(crate) silence_warned: Cell<bool>,
        /// Der Strich, dem die Ansicht beim Abspielen zuletzt gefolgt ist.
        pub(crate) followed_stroke: Cell<Option<rnote_engine::store::StrokeKey>>,
        pub(crate) page_label: RefCell<Option<Label>>,

        /// Kleine Anzeige unten links auf der Zeichenfläche.
        pub(crate) osd: RefCell<Option<gtk4::Box>>,
        pub(crate) osd_label: RefCell<Option<Label>>,

        pub(crate) adjustment_handlers: RefCell<Vec<(Adjustment, glib::SignalHandlerId)>>,
        pub(crate) follow_timeout: RefCell<Option<glib::SourceId>>,
        pub(crate) tick_source: RefCell<Option<glib::SourceId>>,
        /// Die Seite (Index), auf der der sichtbare Ausschnitt zuletzt lag.
        pub(crate) last_page: Cell<Option<usize>>,
        pub(crate) updating_dropdown: Cell<bool>,
        pub(crate) in_tick: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnLectureAudio {
        const NAME: &'static str = "RnLectureAudio";
        type Type = super::RnLectureAudio;
        type ParentType = Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk4::BinLayout>();
            klass.set_css_name("lectureaudio");
        }
    }

    impl ObjectImpl for RnLectureAudio {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().build();
        }

        fn dispose(&self) {
            if let Some(source) = self.tick_source.take() {
                source.remove();
            }
            if let Some(source) = self.follow_timeout.take() {
                source.remove();
            }
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for RnLectureAudio {}
}

glib::wrapper! {
    pub(crate) struct RnLectureAudio(ObjectSubclass<imp::RnLectureAudio>)
        @extends Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for RnLectureAudio {
    fn default() -> Self {
        Self::new()
    }
}

impl RnLectureAudio {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn build(&self) {
        let imp = self.imp();

        let vbox = gtk4::Box::new(Orientation::Vertical, 10);
        vbox.set_margin_start(14);
        vbox.set_margin_end(14);
        vbox.set_margin_top(12);
        vbox.set_margin_bottom(14);

        // Aufnahme
        vbox.append(&heading("Aufnahme"));
        let record_button = Button::with_label("Aufnahme starten");
        record_button.add_css_class("pill");
        record_button.add_css_class("destructive-action");
        record_button.add_css_class("lecture-record");
        record_button.connect_clicked(clone!(
            #[weak(rename_to=audio)]
            self,
            move |_| audio.start_recording()
        ));
        vbox.append(&record_button);

        let running = gtk4::Box::new(Orientation::Horizontal, 8);
        let record_label = Label::new(None);
        record_label.set_xalign(0.0);
        record_label.set_hexpand(true);
        record_label.add_css_class("numeric");
        record_label.add_css_class("lecture-recording-label");
        let pause_button = icon_button("media-playback-pause-symbolic", "Aufnahme pausieren");
        pause_button.connect_clicked(clone!(
            #[weak(rename_to=audio)]
            self,
            move |_| audio.toggle_recording_pause()
        ));
        let stop_button = icon_button("media-playback-stop-symbolic", "Aufnahme beenden");
        stop_button.connect_clicked(clone!(
            #[weak(rename_to=audio)]
            self,
            move |_| audio.stop_recording()
        ));
        let level_bar = LevelBar::for_interval(0.0, 1.0);
        level_bar.set_size_request(60, -1);
        level_bar.set_valign(Align::Center);
        level_bar.set_tooltip_text(Some("Pegel: schlägt aus, wenn Ton ankommt"));
        level_bar.set_visible(false);
        running.append(&record_label);
        running.append(&level_bar);
        running.append(&pause_button);
        running.append(&stop_button);
        vbox.append(&running);
        record_label.set_visible(false);
        pause_button.set_visible(false);
        stop_button.set_visible(false);

        vbox.append(&hint(
            "Während der Aufnahme merkt sich jeder Strich, wann du ihn geschrieben hast. \
             Die Aufnahme liegt in einem Ordner neben dem Dokument.",
        ));

        vbox.append(&gtk4::Separator::new(Orientation::Horizontal));

        // Wiedergabe
        vbox.append(&heading("Anhören"));
        let empty_label = hint("Dieses Dokument hat noch keine Aufnahme.");
        vbox.append(&empty_label);

        let playback = gtk4::Box::new(Orientation::Vertical, 8);
        let names = StringList::new(&[]);
        let dropdown = DropDown::new(Some(names.clone()), gtk4::Expression::NONE);
        dropdown.set_tooltip_text(Some("Aufnahme auswählen"));
        dropdown.connect_selected_notify(clone!(
            #[weak(rename_to=audio)]
            self,
            move |_| {
                if !audio.imp().updating_dropdown.get() {
                    audio.recording_selected();
                }
            }
        ));
        playback.append(&dropdown);

        let scale = Scale::with_range(Orientation::Horizontal, 0.0, 1.0, 1000.0);
        scale.set_draw_value(false);
        scale.set_hexpand(true);
        scale.connect_change_value(clone!(
            #[weak(rename_to=audio)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, _, value| {
                audio.seek(value.max(0.0) as u32);
                glib::Propagation::Proceed
            }
        ));
        playback.append(&scale);

        let controls = gtk4::Box::new(Orientation::Horizontal, 8);
        let time_label = Label::new(Some("0:00 / 0:00"));
        time_label.set_xalign(0.0);
        time_label.set_hexpand(true);
        time_label.add_css_class("numeric");
        let back = icon_button("media-seek-backward-symbolic", "10 Sekunden zurück");
        back.connect_clicked(clone!(
            #[weak(rename_to=audio)]
            self,
            move |_| audio.skip(false)
        ));
        let play = icon_button("media-playback-start-symbolic", "Abspielen");
        play.add_css_class("suggested-action");
        play.connect_clicked(clone!(
            #[weak(rename_to=audio)]
            self,
            move |_| audio.toggle_play()
        ));
        let forward = icon_button("media-seek-forward-symbolic", "10 Sekunden vor");
        forward.connect_clicked(clone!(
            #[weak(rename_to=audio)]
            self,
            move |_| audio.skip(true)
        ));
        controls.append(&time_label);
        controls.append(&back);
        controls.append(&play);
        controls.append(&forward);
        playback.append(&controls);

        let follow_row = gtk4::Box::new(Orientation::Horizontal, 8);
        let follow_label = Label::new(Some("Beim Blättern mitspringen"));
        follow_label.set_xalign(0.0);
        follow_label.set_hexpand(true);
        let follow_switch = Switch::new();
        follow_switch.set_active(true);
        follow_switch.set_valign(Align::Center);
        follow_row.append(&follow_label);
        follow_row.append(&follow_switch);
        playback.append(&follow_row);
        playback.append(&hint(
            "Kommst du auf eine Seite, springt der Ton an die Stelle, an der du dort zu schreiben angefangen hast.",
        ));

        let notes_row = gtk4::Box::new(Orientation::Horizontal, 8);
        let notes_label = Label::new(Some("Notizen laufen beim Abspielen mit"));
        notes_label.set_xalign(0.0);
        notes_label.set_hexpand(true);
        notes_label.set_wrap(true);
        let notes_follow_switch = Switch::new();
        notes_follow_switch.set_active(true);
        notes_follow_switch.set_valign(Align::Center);
        notes_row.append(&notes_label);
        notes_row.append(&notes_follow_switch);
        playback.append(&notes_row);
        playback.append(&hint(
            "Die Ansicht folgt dem Strich, den du an der gerade gespielten Stelle geschrieben hast, \
             auch wenn du im Ton vor- oder zurückspringst.",
        ));

        let page_label = hint("");
        playback.append(&page_label);

        let page_button = Button::with_label("Ab dieser Seite abspielen");
        page_button.connect_clicked(clone!(
            #[weak(rename_to=audio)]
            self,
            move |_| audio.play_from_current_page()
        ));
        playback.append(&page_button);

        let manage = gtk4::Box::new(Orientation::Horizontal, 8);
        manage.set_margin_top(6);
        let folder_button = Button::with_label("Ordner öffnen");
        folder_button.add_css_class("flat");
        folder_button.set_tooltip_text(Some("Ordner mit den Audiodateien öffnen"));
        folder_button.connect_clicked(clone!(
            #[weak(rename_to=audio)]
            self,
            move |_| audio.open_folder()
        ));
        let remove_button = Button::with_label("Aus Dokument entfernen");
        remove_button.add_css_class("flat");
        remove_button.set_tooltip_text(Some(
            "Die Aufnahme wird nicht mehr angeboten. Die Audiodatei bleibt erhalten.",
        ));
        remove_button.connect_clicked(clone!(
            #[weak(rename_to=audio)]
            self,
            move |_| audio.remove_selected_recording()
        ));
        manage.append(&folder_button);
        manage.append(&remove_button);
        playback.append(&manage);

        vbox.append(&playback);

        let scroller = ScrolledWindow::new();
        scroller.set_hscrollbar_policy(PolicyType::Never);
        scroller.set_vexpand(true);
        scroller.set_child(Some(&vbox));
        scroller.set_parent(self);

        imp.record_button.replace(Some(record_button));
        imp.pause_button.replace(Some(pause_button));
        imp.stop_button.replace(Some(stop_button));
        imp.record_label.replace(Some(record_label));
        imp.playback_box.replace(Some(playback));
        imp.empty_label.replace(Some(empty_label));
        imp.recording_dropdown.replace(Some(dropdown));
        imp.recording_names.replace(Some(names));
        imp.scale.replace(Some(scale));
        imp.time_label.replace(Some(time_label));
        imp.play_button.replace(Some(play));
        imp.follow_switch.replace(Some(follow_switch));
        imp.notes_follow_switch.replace(Some(notes_follow_switch));
        imp.level_bar.replace(Some(level_bar));
        imp.page_label.replace(Some(page_label));
    }

    /// Aufnahme, Pegel, Pause und Stopp oben in der Kopfleiste.
    fn build_header(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();
        let hbox = gtk4::Box::new(Orientation::Horizontal, 3);
        hbox.set_valign(Align::Center);

        let record = icon_button("media-record-symbolic", "Vorlesung aufnehmen");
        record.add_css_class("flat");
        record.add_css_class("lecture-header-record");
        record.connect_clicked(clone!(
            #[weak(rename_to=audio)]
            self,
            move |_| audio.start_recording()
        ));
        let warning = Image::from_icon_name("dialog-warning-symbolic");
        warning.add_css_class("warning");
        warning.set_tooltip_text(Some(NO_SOUND_TEXT));
        warning.set_visible(false);
        let level = LevelBar::for_interval(0.0, 1.0);
        level.set_size_request(48, -1);
        level.set_valign(Align::Center);
        level.set_tooltip_text(Some("Pegel: schlägt aus, wenn Ton ankommt"));
        level.add_css_class("lecture-level");
        let label = Label::new(None);
        label.add_css_class("numeric");
        label.add_css_class("lecture-recording-label");
        label.set_margin_start(2);
        label.set_margin_end(2);
        let pause = icon_button("media-playback-pause-symbolic", "Aufnahme pausieren");
        pause.add_css_class("flat");
        pause.connect_clicked(clone!(
            #[weak(rename_to=audio)]
            self,
            move |_| audio.toggle_recording_pause()
        ));
        let stop = icon_button("media-playback-stop-symbolic", "Aufnahme beenden");
        stop.add_css_class("flat");
        stop.connect_clicked(clone!(
            #[weak(rename_to=audio)]
            self,
            move |_| audio.stop_recording()
        ));
        hbox.append(&record);
        hbox.append(&warning);
        hbox.append(&level);
        hbox.append(&label);
        hbox.append(&pause);
        hbox.append(&stop);
        for w in [
            level.upcast_ref::<Widget>(),
            label.upcast_ref(),
            pause.upcast_ref(),
            stop.upcast_ref(),
        ] {
            w.set_visible(false);
        }
        appwindow.main_header().headerbar().pack_end(&hbox);

        imp.header_record.replace(Some(record));
        imp.header_level.replace(Some(level));
        imp.header_label.replace(Some(label));
        imp.header_warning.replace(Some(warning));
        imp.header_pause.replace(Some(pause));
        imp.header_stop.replace(Some(stop));
    }

    /// Kleine Anzeige unten links auf der Zeichenfläche, solange abgespielt wird.
    fn build_osd(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();
        let osd = gtk4::Box::new(Orientation::Horizontal, 6);
        osd.set_halign(Align::Start);
        osd.set_valign(Align::End);
        osd.set_margin_start(18);
        osd.set_margin_bottom(18);
        osd.add_css_class("overlay_toolbar");
        osd.add_css_class("lecture-osd");

        let label = Label::new(None);
        label.add_css_class("numeric");
        label.set_margin_start(4);
        label.set_margin_end(4);
        let back = icon_button("media-seek-backward-symbolic", "10 Sekunden zurück");
        back.add_css_class("flat");
        back.connect_clicked(clone!(
            #[weak(rename_to=audio)]
            self,
            move |_| audio.skip(false)
        ));
        let play = icon_button("media-playback-pause-symbolic", "Wiedergabe anhalten");
        play.add_css_class("flat");
        play.connect_clicked(clone!(
            #[weak(rename_to=audio)]
            self,
            move |_| audio.toggle_play()
        ));
        let forward = icon_button("media-seek-forward-symbolic", "10 Sekunden vor");
        forward.add_css_class("flat");
        forward.connect_clicked(clone!(
            #[weak(rename_to=audio)]
            self,
            move |_| audio.skip(true)
        ));
        osd.append(&label);
        osd.append(&back);
        osd.append(&play);
        osd.append(&forward);
        osd.set_visible(false);
        appwindow.overlays().add_toolbar_overlay(&osd);

        imp.osd.replace(Some(osd));
        imp.osd_label.replace(Some(label));
    }

    pub(crate) fn init(&self, appwindow: &RnAppWindow) {
        self.imp().appwindow.set(Some(appwindow));
        self.build_header(appwindow);
        self.build_osd(appwindow);
        appwindow.overlays().connect_active_canvas_changed(clone!(
            #[weak(rename_to=audio)]
            self,
            move |_| audio.active_canvas_changed()
        ));
        self.active_canvas_changed();
    }

    fn appwindow(&self) -> Option<RnAppWindow> {
        self.imp().appwindow.upgrade()
    }

    fn active_canvas(&self) -> Option<RnCanvas> {
        self.appwindow()?.active_tab_canvas()
    }

    fn show_alert(&self, heading: &str, body: &str) {
        use adw::prelude::{AdwDialogExt, AlertDialogExt};
        let dialog = adw::AlertDialog::new(Some(heading), Some(body));
        dialog.add_response("ok", "OK");
        dialog.set_default_response(Some("ok"));
        dialog.present(self.appwindow().as_ref());
    }

    fn toast_error(&self, text: &str) {
        if let Some(appwindow) = self.appwindow() {
            appwindow.overlays().dispatch_toast_error(text);
        }
    }

    /// Ein anderer Tab ist aktiv: Anzeige und Mitspringen umhängen.
    fn active_canvas_changed(&self) {
        let imp = self.imp();
        for (adj, id) in imp.adjustment_handlers.take() {
            adj.disconnect(id);
        }
        imp.last_page.set(None);
        if let Some(canvas) = self.active_canvas() {
            let mut handlers = Vec::new();
            for adj in [canvas.hadjustment(), canvas.vadjustment()]
                .into_iter()
                .flatten()
            {
                let id = adj.connect_value_changed(clone!(
                    #[weak(rename_to=audio)]
                    self,
                    move |_| audio.view_changed()
                ));
                handlers.push((adj, id));
            }
            imp.adjustment_handlers.replace(handlers);
            imp.last_page
                .set(self.current_page(&canvas).map(|(i, _)| i));
        }
        self.refresh();
    }

    /// Wird aufgerufen, wenn sich das Dokument geändert hat (z. B. geladen oder Aufnahme entfernt).
    pub(crate) fn doc_changed(&self, canvas: &RnCanvas) {
        if self.active_canvas().as_ref() == Some(canvas) {
            self.refresh_recording_list();
        }
    }

    /// Die Seite, auf der die Mitte des sichtbaren Ausschnitts liegt.
    fn current_page(&self, canvas: &RnCanvas) -> Option<(usize, Aabb)> {
        let engine = canvas.engine_ref();
        let viewport = engine.camera.viewport();
        let center = viewport.center();
        let pages = engine.doc_page_list();
        pages
            .iter()
            .enumerate()
            .find(|(_, p)| p.bounds.contains_local_point(center))
            .or_else(|| {
                // Zwischen zwei Seiten: die nächstgelegene nehmen.
                pages.iter().enumerate().min_by(|(_, a), (_, b)| {
                    let da = (a.bounds.center() - center).length();
                    let db = (b.bounds.center() - center).length();
                    da.total_cmp(&db)
                })
            })
            .map(|(i, p)| (i, p.bounds))
    }

    fn view_changed(&self) {
        let imp = self.imp();
        if let Some(source) = imp.follow_timeout.take() {
            source.remove();
        }
        let source = glib::timeout_add_local_once(
            FOLLOW_DELAY,
            clone!(
                #[weak(rename_to=audio)]
                self,
                move || {
                    audio.imp().follow_timeout.take();
                    audio.check_page_changed();
                }
            ),
        );
        imp.follow_timeout.replace(Some(source));
    }

    fn check_page_changed(&self) {
        let imp = self.imp();
        let Some(canvas) = self.active_canvas() else {
            return;
        };
        let Some((index, bounds)) = self.current_page(&canvas) else {
            return;
        };
        if imp.last_page.get() == Some(index) {
            return;
        }
        imp.last_page.set(Some(index));
        self.update_page_label(&canvas);
        let follow = imp
            .follow_switch
            .borrow()
            .as_ref()
            .is_some_and(|s| s.is_active());
        if !follow || self.recording_canvas().as_ref() == Some(&canvas) {
            return;
        }
        if canvas.engine_ref().audio_recordings().is_empty() {
            return;
        }
        self.jump_to_page(&canvas, bounds, true);
    }

    /// Springt in der Wiedergabe an den Anfang der Seite. Gibt zurück, ob die Seite Zeitstempel hat.
    fn jump_to_page(&self, canvas: &RnCanvas, bounds: Aabb, quiet: bool) -> bool {
        let current = canvas
            .engine_mut()
            .audio_player_status()
            .map(|s| s.recording);
        let stamp = canvas.engine_ref().audio_page_start(bounds, current);
        let Some(stamp) = stamp else {
            return false;
        };
        if current != Some(stamp.recording) {
            let was_playing = canvas
                .engine_mut()
                .audio_player_status()
                .is_some_and(|s| s.playing);
            canvas.engine_mut().audio_player_pause();
            if !self.open_player_inner(canvas, stamp.recording, quiet) {
                return false;
            }
            canvas.engine_mut().audio_player_seek(stamp.ms);
            if was_playing && let Err(e) = canvas.engine_mut().audio_player_play() {
                error!("Playing recording failed: {e:?}");
            }
        } else {
            canvas.engine_mut().audio_player_seek(stamp.ms);
        }
        self.refresh();
        true
    }

    fn play_from_current_page(&self) {
        let Some(canvas) = self.active_canvas() else {
            return;
        };
        let Some((_, bounds)) = self.current_page(&canvas) else {
            return;
        };
        if !self.jump_to_page(&canvas, bounds, false) {
            self.toast_error("Auf dieser Seite wurde während keiner Aufnahme geschrieben.");
            return;
        }
        if let Err(e) = canvas.engine_mut().audio_player_play() {
            error!("Playing recording failed: {e:?}");
            self.toast_error("Wiedergabe fehlgeschlagen.");
        }
        self.refresh();
    }

    fn recording_canvas(&self) -> Option<RnCanvas> {
        self.imp().recording_canvas.upgrade()
    }

    fn start_recording(&self) {
        let Some(canvas) = self.active_canvas() else {
            return;
        };
        if let Some(other) = self.recording_canvas()
            && other != canvas
        {
            self.toast_error("In einem anderen Tab läuft schon eine Aufnahme.");
            return;
        }
        canvas.engine_mut().audio_player_pause();
        self.imp().silent_since.set(None);
        self.imp().silence_warned.set(false);
        let path = new_recording_path(&canvas);
        let result = canvas.engine_mut().audio_recording_start(path);
        match result {
            Ok(widget_flags) => {
                self.imp().recording_canvas.set(Some(&canvas));
                if let Some(appwindow) = self.appwindow() {
                    appwindow.handle_widget_flags(widget_flags, &canvas);
                }
            }
            Err(e) => {
                error!("Starting recording failed: {e:?}");
                self.show_alert(
                    "Aufnahme konnte nicht starten",
                    &format!(
                        "{e}\n\nIst ein Mikrofon angeschlossen und in den Windows-Einstellungen \
                         (Datenschutz › Mikrofon) für Desktop-Apps freigegeben?"
                    ),
                );
            }
        }
        self.refresh_recording_list();
        self.refresh();
    }

    fn toggle_recording_pause(&self) {
        let Some(canvas) = self.recording_canvas() else {
            return;
        };
        let paused = canvas
            .engine_mut()
            .audio_recording_status()
            .is_some_and(|s| s.paused);
        canvas.engine_mut().audio_recording_set_paused(!paused);
        self.refresh();
    }

    fn stop_recording(&self) {
        let Some(canvas) = self.recording_canvas() else {
            return;
        };
        let widget_flags = canvas.engine_mut().audio_recording_stop();
        self.imp().recording_canvas.set(None);
        if let Some(appwindow) = self.appwindow() {
            appwindow.handle_widget_flags(widget_flags, &canvas);
            appwindow
                .overlays()
                .dispatch_toast_text("Aufnahme gespeichert", Some(Duration::from_secs(3)));
        }
        self.refresh_recording_list();
        self.refresh();
    }

    /// Die in der Auswahlliste gewählte Aufnahme.
    fn selected_recording_id(&self) -> Option<u32> {
        let imp = self.imp();
        let selected = imp.recording_dropdown.borrow().as_ref()?.selected();
        imp.recording_ids.borrow().get(selected as usize).copied()
    }

    fn open_player(&self, canvas: &RnCanvas, id: u32) -> bool {
        self.open_player_inner(canvas, id, false)
    }

    /// `quiet`: keine Meldung zeigen, z. B. beim Mitspringen nach jedem Blättern.
    fn open_player_inner(&self, canvas: &RnCanvas, id: u32, quiet: bool) -> bool {
        let rec = canvas
            .engine_ref()
            .audio_recordings()
            .iter()
            .find(|r| r.id == id)
            .cloned();
        let Some(rec) = rec else {
            return false;
        };
        let Some(path) = resolve_recording_file(canvas, &rec) else {
            if quiet {
                return false;
            }
            self.toast_error(&format!("Audiodatei nicht gefunden: {}", rec.file_name()));
            return false;
        };
        if let Err(e) = canvas.engine_mut().audio_player_open(id, &path) {
            error!("Opening recording failed: {e:?}");
            if !quiet {
                self.toast_error("Audiodatei konnte nicht geöffnet werden.");
            }
            return false;
        }
        self.select_in_dropdown(id);
        true
    }

    fn select_in_dropdown(&self, id: u32) {
        let imp = self.imp();
        let Some(pos) = imp.recording_ids.borrow().iter().position(|r| *r == id) else {
            return;
        };
        if let Some(dropdown) = imp.recording_dropdown.borrow().as_ref()
            && dropdown.selected() != pos as u32
        {
            imp.updating_dropdown.set(true);
            dropdown.set_selected(pos as u32);
            imp.updating_dropdown.set(false);
        }
    }

    fn recording_selected(&self) {
        let Some(canvas) = self.active_canvas() else {
            return;
        };
        let Some(id) = self.selected_recording_id() else {
            return;
        };
        let was_playing = canvas
            .engine_mut()
            .audio_player_status()
            .is_some_and(|s| s.playing);
        canvas.engine_mut().audio_player_close();
        if self.open_player(&canvas, id)
            && was_playing
            && let Err(e) = canvas.engine_mut().audio_player_play()
        {
            error!("Playing recording failed: {e:?}");
        }
        self.refresh();
    }

    /// Sorgt dafür, dass im aktiven Tab ein Player offen ist.
    fn ensure_player(&self, canvas: &RnCanvas) -> bool {
        if canvas.engine_mut().audio_player_status().is_some() {
            return true;
        }
        let Some(id) = self.selected_recording_id() else {
            return false;
        };
        if !self.open_player(canvas, id) {
            return false;
        }
        // Gleich dort beginnen, wo auf der sichtbaren Seite geschrieben wurde.
        if let Some((_, bounds)) = self.current_page(canvas)
            && let Some(stamp) = canvas.engine_ref().audio_page_start(bounds, Some(id))
            && stamp.recording == id
        {
            canvas.engine_mut().audio_player_seek(stamp.ms);
        }
        true
    }

    fn toggle_play(&self) {
        let Some(canvas) = self.active_canvas() else {
            return;
        };
        if !self.ensure_player(&canvas) {
            return;
        }
        let playing = canvas
            .engine_mut()
            .audio_player_status()
            .is_some_and(|s| s.playing);
        if playing {
            canvas.engine_mut().audio_player_pause();
        } else if let Err(e) = canvas.engine_mut().audio_player_play() {
            error!("Playing recording failed: {e:?}");
            self.toast_error("Wiedergabe fehlgeschlagen.");
        }
        self.refresh();
    }

    fn seek(&self, ms: u32) {
        let Some(canvas) = self.active_canvas() else {
            return;
        };
        if !self.ensure_player(&canvas) {
            return;
        }
        canvas.engine_mut().audio_player_seek(ms);
        self.imp().followed_stroke.set(None);
        self.follow_notes(&canvas);
        self.refresh();
    }

    fn skip(&self, forward: bool) {
        let Some(canvas) = self.active_canvas() else {
            return;
        };
        if !self.ensure_player(&canvas) {
            return;
        }
        let Some(status) = canvas.engine_mut().audio_player_status() else {
            return;
        };
        let ms = if forward {
            status.position_ms.saturating_add(SKIP_MS)
        } else {
            status.position_ms.saturating_sub(SKIP_MS)
        };
        canvas.engine_mut().audio_player_seek(ms);
        self.imp().followed_stroke.set(None);
        self.follow_notes(&canvas);
        self.refresh();
    }

    fn open_folder(&self) {
        let Some(canvas) = self.active_canvas() else {
            return;
        };
        let rec = self.selected_recording_id().and_then(|id| {
            canvas
                .engine_ref()
                .audio_recordings()
                .iter()
                .find(|r| r.id == id)
                .cloned()
        });
        let dir = rec
            .and_then(|rec| resolve_recording_file(&canvas, &rec))
            .and_then(|p| p.parent().map(|p| p.to_path_buf()))
            .unwrap_or_else(|| recordings_dir(&canvas).0);
        let _ = std::fs::create_dir_all(&dir);
        let file = gio::File::for_path(&dir);
        let launcher = gtk4::FileLauncher::new(Some(&file));
        let window = self.appwindow();
        launcher.launch(
            window.as_ref().map(|w| w.upcast_ref::<gtk4::Window>()),
            None::<&gio::Cancellable>,
            |result| {
                if let Err(e) = result {
                    error!("Opening recordings folder failed: {e:?}");
                }
            },
        );
    }

    fn remove_selected_recording(&self) {
        let Some(canvas) = self.active_canvas() else {
            return;
        };
        let Some(id) = self.selected_recording_id() else {
            return;
        };
        let was_recording = canvas
            .engine_mut()
            .audio_recording_status()
            .is_some_and(|s| s.recording == id);
        let widget_flags = canvas.engine_mut().audio_recording_remove(id);
        if was_recording {
            self.imp().recording_canvas.set(None);
        }
        if let Some(appwindow) = self.appwindow() {
            appwindow.handle_widget_flags(widget_flags, &canvas);
        }
        self.refresh_recording_list();
        self.refresh();
    }

    /// Baut die Auswahlliste der Aufnahmen des aktiven Dokuments neu.
    fn refresh_recording_list(&self) {
        let imp = self.imp();
        let recordings: Vec<AudioRecording> = self
            .active_canvas()
            .map(|c| c.engine_ref().audio_recordings().to_vec())
            .unwrap_or_default();
        let previous = self.selected_recording_id();
        let ids: Vec<u32> = recordings.iter().rev().map(|r| r.id).collect();
        let titles: Vec<String> = recordings.iter().rev().map(recording_title).collect();
        let current_titles: Vec<String> = imp
            .recording_names
            .borrow()
            .as_ref()
            .map(|n| {
                (0..n.n_items())
                    .filter_map(|i| n.string(i).map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        if *imp.recording_ids.borrow() != ids || current_titles != titles {
            imp.updating_dropdown.set(true);
            if let Some(names) = imp.recording_names.borrow().as_ref() {
                let refs: Vec<&str> = titles.iter().map(|s| s.as_str()).collect();
                names.splice(0, names.n_items(), &refs);
            }
            imp.recording_ids.replace(ids.clone());
            imp.updating_dropdown.set(false);
            // Neueste Aufnahme vorne; die vorherige Wahl bleibt, wenn es sie noch gibt.
            let keep = previous.and_then(|p| ids.iter().position(|i| *i == p));
            if let Some(dropdown) = imp.recording_dropdown.borrow().as_ref() {
                imp.updating_dropdown.set(true);
                dropdown.set_selected(keep.unwrap_or(0) as u32);
                imp.updating_dropdown.set(false);
            }
            if let Some(canvas) = self.active_canvas() {
                self.update_page_label(&canvas);
            }
        }
        let has = !ids.is_empty();
        if let Some(b) = imp.playback_box.borrow().as_ref() {
            b.set_visible(has);
        }
        if let Some(l) = imp.empty_label.borrow().as_ref() {
            l.set_visible(!has);
        }
    }

    fn update_page_label(&self, canvas: &RnCanvas) {
        let imp = self.imp();
        let text = match self.current_page(canvas) {
            Some((index, bounds)) => {
                let current = self.selected_recording_id();
                match canvas.engine_ref().audio_page_start(bounds, current) {
                    Some(stamp) => format!(
                        "Seite {}: Schreiben begann bei {}",
                        index + 1,
                        format_ms(stamp.ms)
                    ),
                    None => format!("Seite {}: ohne Aufnahme geschrieben", index + 1),
                }
            }
            None => String::new(),
        };
        if let Some(label) = imp.page_label.borrow().as_ref() {
            label.set_text(&text);
        }
    }

    /// Führt die Ansicht zu dem Strich, der an der gespielten Stelle geschrieben wurde.
    ///
    /// Gescrollt wird nur, wenn ein neuer Strich an der Reihe ist und er nicht sichtbar ist. So
    /// bleibt die Ansicht stehen, wenn man beim Zuhören selbst woanders hinschaut.
    fn follow_notes(&self, canvas: &RnCanvas) {
        let imp = self.imp();
        let on = imp
            .notes_follow_switch
            .borrow()
            .as_ref()
            .is_some_and(|s| s.is_active());
        if !on || self.recording_canvas().as_ref() == Some(canvas) {
            return;
        }
        let Some(status) = canvas.engine_mut().audio_player_status() else {
            return;
        };
        let Some((key, bounds)) = canvas
            .engine_ref()
            .audio_stroke_at(status.recording, status.position_ms)
        else {
            return;
        };
        if imp.followed_stroke.get() == Some(key) {
            return;
        }
        imp.followed_stroke.set(Some(key));
        let viewport = canvas.engine_ref().camera.viewport();
        if viewport.contains(&bounds) {
            return;
        }
        let extents = viewport.extents();
        let shadow = rnote_engine::Document::SHADOW_WIDTH;
        let x = if bounds.mins[0] >= viewport.mins[0] && bounds.maxs[0] <= viewport.maxs[0] {
            viewport.mins[0]
        } else {
            bounds.center()[0] - extents[0] * 0.5
        };
        let y = bounds.center()[1] - extents[1] * 0.35;
        let target = Vector2::new(x + shadow, y + shadow);
        let widget_flags = canvas.engine_mut().scroll_to_doc_pos(target);
        // Das eigene Scrollen soll nicht als Blättern zählen und den Ton zurückspringen lassen.
        if let Some(source) = imp.follow_timeout.take() {
            source.remove();
        }
        imp.last_page.set(self.current_page(canvas).map(|(i, _)| i));
        if let Some(appwindow) = self.appwindow() {
            appwindow.handle_widget_flags(widget_flags, canvas);
        }
        imp.last_page.set(self.current_page(canvas).map(|(i, _)| i));
        self.update_page_label(canvas);
    }

    /// Aktualisiert Knöpfe, Zeiten und Anzeige. Startet oder stoppt den Takt.
    fn refresh(&self) {
        let imp = self.imp();
        let active = self.active_canvas();

        // Aufnahme
        let rec_canvas = self.recording_canvas();
        let mut rec_status = rec_canvas
            .as_ref()
            .and_then(|c| c.engine_mut().audio_recording_status());
        if let Some(status) = &rec_status
            && let Some(err) = &status.error
        {
            self.show_alert(
                "Aufnahme abgebrochen",
                &format!("{err}\n\nDas bisher Aufgenommene ist gespeichert."),
            );
            imp.recording_canvas.set(None);
            if let (Some(appwindow), Some(canvas)) = (self.appwindow(), rec_canvas.as_ref()) {
                let flags = rnote_engine::WidgetFlags {
                    store_modified: true,
                    ..Default::default()
                };
                appwindow.handle_widget_flags(flags, canvas);
            }
            rec_status = None;
            self.refresh_recording_list();
        }
        if rec_status.is_none() && rec_canvas.is_some() {
            imp.recording_canvas.set(None);
        }
        let recording_here = rec_status.is_some() && rec_canvas == active;
        let recording_elsewhere = rec_status.is_some() && rec_canvas != active;
        if let Some(b) = imp.record_button.borrow().as_ref() {
            b.set_visible(rec_status.is_none() || recording_elsewhere);
            b.set_sensitive(!recording_elsewhere && active.is_some());
            b.set_label(if recording_elsewhere {
                "Aufnahme läuft in einem anderen Tab"
            } else {
                "Aufnahme starten"
            });
        }
        let rec_text = rec_status.as_ref().map(|s| {
            if s.paused {
                format!("Pausiert · {}", format_ms(s.position_ms))
            } else {
                format!("Aufnahme läuft · {}", format_ms(s.position_ms))
            }
        });
        let paused = rec_status.as_ref().is_some_and(|s| s.paused);
        for button in [imp.pause_button.borrow(), imp.header_pause.borrow()]
            .iter()
            .filter_map(|b| b.as_ref())
        {
            button.set_icon_name(if paused {
                "media-record-symbolic"
            } else {
                "media-playback-pause-symbolic"
            });
            button.set_tooltip_text(Some(if paused {
                "Aufnahme fortsetzen"
            } else {
                "Aufnahme pausieren"
            }));
        }
        // Stille erkennen: Pegel bleibt unten, obwohl aufgenommen wird.
        let level = rec_status.as_ref().map(|s| s.level).unwrap_or(0.0);
        let silent_now = rec_status.as_ref().is_some_and(|s| !s.paused) && level < SILENCE_LEVEL;
        if silent_now {
            if imp.silent_since.get().is_none() {
                imp.silent_since.set(Some(Instant::now()));
            }
        } else {
            imp.silent_since.set(None);
            if level >= SILENCE_LEVEL {
                imp.silence_warned.set(false);
            }
        }
        let no_sound = imp
            .silent_since
            .get()
            .is_some_and(|t| t.elapsed() >= SILENCE_WARN_AFTER);
        if no_sound && !imp.silence_warned.get() {
            imp.silence_warned.set(true);
            self.toast_error(NO_SOUND_TEXT);
        }
        let rec_text = if no_sound {
            rec_status
                .as_ref()
                .map(|s| format!("Kein Ton! · {}", format_ms(s.position_ms)))
        } else {
            rec_text
        };

        if let Some(l) = imp.record_label.borrow().as_ref() {
            l.set_visible(recording_here);
            l.set_text(rec_text.as_deref().unwrap_or(""));
        }
        // Pegel etwas anheben, damit auch leise Sprache sichtbar ausschlägt.
        let shown_level = (level.sqrt() * 1.2).min(1.0) as f64;
        for bar in [imp.level_bar.borrow(), imp.header_level.borrow()]
            .iter()
            .filter_map(|b| b.as_ref())
        {
            bar.set_visible(rec_status.is_some());
            bar.set_value(if rec_status.as_ref().is_some_and(|s| s.paused) {
                0.0
            } else {
                shown_level
            });
        }

        // Kopfleiste
        if let Some(b) = imp.header_record.borrow().as_ref() {
            b.set_visible(rec_status.is_none());
            b.set_sensitive(active.is_some());
        }
        if let Some(w) = imp.header_warning.borrow().as_ref() {
            w.set_visible(no_sound);
        }
        if let Some(l) = imp.header_label.borrow().as_ref() {
            l.set_visible(rec_status.is_some());
            l.set_text(
                &rec_status
                    .as_ref()
                    .map(|s| {
                        let t = format_ms(s.position_ms);
                        if s.paused { format!("Pause · {t}") } else { t }
                    })
                    .unwrap_or_default(),
            );
        }
        for b in [imp.header_pause.borrow(), imp.header_stop.borrow()]
            .iter()
            .filter_map(|b| b.as_ref())
        {
            b.set_visible(rec_status.is_some());
        }
        for b in [imp.pause_button.borrow(), imp.stop_button.borrow()]
            .iter()
            .filter_map(|b| b.as_ref())
        {
            b.set_visible(recording_here);
        }

        // Wiedergabe im aktiven Tab
        let player = active
            .as_ref()
            .and_then(|c| c.engine_mut().audio_player_status());
        let selected = self.selected_recording_id();
        let player = player.filter(|p| Some(p.recording) == selected);
        let (pos, dur, playing) = match player {
            Some(p) => (p.position_ms, p.duration_ms, p.playing),
            None => {
                let dur = active
                    .as_ref()
                    .and_then(|c| {
                        c.engine_ref()
                            .audio_recordings()
                            .iter()
                            .find(|r| Some(r.id) == selected)
                            .map(|r| r.duration_ms)
                    })
                    .unwrap_or(0);
                (0, dur, false)
            }
        };
        if let Some(scale) = imp.scale.borrow().as_ref() {
            let adj = scale.adjustment();
            adj.set_upper((dur.max(1)) as f64);
            adj.set_value(pos as f64);
        }
        if let Some(l) = imp.time_label.borrow().as_ref() {
            l.set_text(&format!("{} / {}", format_ms(pos), format_ms(dur)));
        }
        if let Some(b) = imp.play_button.borrow().as_ref() {
            b.set_icon_name(if playing {
                "media-playback-pause-symbolic"
            } else {
                "media-playback-start-symbolic"
            });
            b.set_tooltip_text(Some(if playing { "Anhalten" } else { "Abspielen" }));
        }

        // Anzeige auf der Zeichenfläche, solange abgespielt wird
        if let Some(osd) = imp.osd.borrow().as_ref() {
            osd.set_visible(playing);
        }
        if let Some(l) = imp.osd_label.borrow().as_ref() {
            l.set_text(&format!("▶ {} / {}", format_ms(pos), format_ms(dur)));
        }
        if playing && let Some(canvas) = active.as_ref() {
            self.follow_notes(canvas);
        }

        // Takt nur, solange etwas läuft.
        let needs_tick = rec_status.is_some() || playing;
        let ticking = imp.tick_source.borrow().is_some();
        if needs_tick && !ticking {
            let source = glib::timeout_add_local(
                TICK,
                clone!(
                    #[weak(rename_to=audio)]
                    self,
                    #[upgrade_or]
                    glib::ControlFlow::Break,
                    move || {
                        audio.imp().in_tick.set(true);
                        audio.refresh();
                        audio.imp().in_tick.set(false);
                        if audio.imp().tick_source.borrow().is_some() {
                            glib::ControlFlow::Continue
                        } else {
                            glib::ControlFlow::Break
                        }
                    }
                ),
            );
            imp.tick_source.replace(Some(source));
        } else if !needs_tick && ticking {
            let source = imp.tick_source.take();
            // Läuft gerade der Takt selbst, endet er mit Break, sonst wird er hier entfernt.
            if !imp.in_tick.get()
                && let Some(source) = source
            {
                source.remove();
            }
        }
    }
}
