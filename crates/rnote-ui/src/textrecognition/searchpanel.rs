//! Seitenleiste "Suchen": durchsucht die Handschrift und den getippten Text des offenen Dokuments.
//!
//! Solange die Seite sichtbar ist, wird die Handschrift jeder Seite im Hintergrund erkannt (unter Windows mit der
//! Handschrifterkennung von Windows). Das Ergebnis bleibt je Seite gespeichert und wird nur neu erkannt, wenn sich
//! auf der Seite etwas ändert. Treffer erscheinen als Liste und werden auf der Zeichenfläche markiert; Tippen auf
//! einen Treffer springt dorthin.

// Imports
use super::recognizer::{self, RecognitionError, RecognizedWord};
use crate::{RnAppWindow, RnCanvas};
use futures::StreamExt;
use futures::channel::mpsc;
use gettextrs::gettext;
use gtk4::{
    Align, Button, Label, ListBox, Orientation, PolicyType, ScrolledWindow, SearchEntry,
    SelectionMode, Widget, glib, glib::clone, prelude::*, subclass::prelude::*,
};
use rnote_engine::engine::textsearch::{SearchHit, SearchPage, search};
use rnote_engine::engine::{HandwritingRegion, TypedText};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::Duration;
use tracing::{error, warn};

/// Wartezeit nach einer Änderung im Dokument, bevor neu erkannt wird.
const REFRESH_DELAY: Duration = Duration::from_millis(800);
/// Wartezeit nach dem Tippen im Suchfeld.
const SEARCH_DELAY: Duration = Duration::from_millis(150);
/// So viele Treffer werden höchstens als Zeilen gezeigt.
const MAX_ROWS: usize = 300;

/// Was die Erkennung im Hintergrund meldet.
enum RecognitionEvent {
    /// Eine Seite ist fertig.
    Page {
        fingerprint: u64,
        words: Vec<RecognizedWord>,
    },
    /// Die Erkennung ist nicht möglich (z. B. keine Handschrifterkennung installiert).
    Unavailable(String),
    Done,
}

fn escape(text: &str) -> String {
    glib::markup_escape_text(text).to_string()
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct RnSearchPanel {
        pub(crate) appwindow: glib::WeakRef<RnAppWindow>,
        pub(crate) vbox: RefCell<Option<gtk4::Box>>,
        pub(crate) entry: RefCell<Option<SearchEntry>>,
        pub(crate) status: RefCell<Option<Label>>,
        pub(crate) list: RefCell<Option<ListBox>>,
        pub(crate) prev_button: RefCell<Option<Button>>,
        pub(crate) next_button: RefCell<Option<Button>>,

        /// Erkannte Wörter je Seite, nach dem Fingerabdruck der Handschrift auf der Seite.
        pub(crate) cache: RefCell<HashMap<u64, Vec<RecognizedWord>>>,
        /// Die Handschrift-Seiten und der getippte Text beim letzten Auffrischen.
        pub(crate) regions: RefCell<Vec<(usize, u64)>>,
        pub(crate) typed: RefCell<Vec<TypedText>>,
        pub(crate) hits: RefCell<Vec<SearchHit>>,
        pub(crate) current: Cell<Option<usize>>,
        /// Die Zeichenfläche, auf der gerade Treffer markiert sind.
        pub(crate) highlighted_canvas: glib::WeakRef<RnCanvas>,

        pub(crate) recognizing: Cell<bool>,
        pub(crate) pending: Cell<(usize, usize)>,
        pub(crate) dirty: Cell<bool>,
        pub(crate) unavailable: RefCell<Option<String>>,
        pub(crate) refresh_timeout: RefCell<Option<glib::SourceId>>,
        pub(crate) search_timeout: RefCell<Option<glib::SourceId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnSearchPanel {
        const NAME: &'static str = "RnSearchPanel";
        type Type = super::RnSearchPanel;
        type ParentType = Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk4::BinLayout>();
            klass.set_css_name("searchpanel");
        }
    }

    impl ObjectImpl for RnSearchPanel {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();

            let entry = SearchEntry::builder()
                .placeholder_text(gettext("Search handwriting and text"))
                .hexpand(true)
                .build();
            entry.connect_search_changed(clone!(
                #[weak(rename_to=panel)]
                obj,
                move |_| panel.schedule_search()
            ));
            entry.connect_activate(clone!(
                #[weak(rename_to=panel)]
                obj,
                move |_| panel.go_relative(1)
            ));
            entry.connect_next_match(clone!(
                #[weak(rename_to=panel)]
                obj,
                move |_| panel.go_relative(1)
            ));
            entry.connect_previous_match(clone!(
                #[weak(rename_to=panel)]
                obj,
                move |_| panel.go_relative(-1)
            ));
            entry.connect_stop_search(clone!(
                #[weak(rename_to=panel)]
                obj,
                move |entry| {
                    entry.set_text("");
                    panel.clear_highlights();
                }
            ));

            let prev_button = Button::from_icon_name("dir-up-symbolic");
            prev_button.set_tooltip_text(Some(&gettext("Previous Match")));
            prev_button.add_css_class("flat");
            prev_button.connect_clicked(clone!(
                #[weak(rename_to=panel)]
                obj,
                move |_| panel.go_relative(-1)
            ));
            let next_button = Button::from_icon_name("dir-down-symbolic");
            next_button.set_tooltip_text(Some(&gettext("Next Match")));
            next_button.add_css_class("flat");
            next_button.connect_clicked(clone!(
                #[weak(rename_to=panel)]
                obj,
                move |_| panel.go_relative(1)
            ));

            let entry_row = gtk4::Box::new(Orientation::Horizontal, 2);
            entry_row.set_margin_start(8);
            entry_row.set_margin_end(8);
            entry_row.set_margin_top(8);
            entry_row.append(&entry);
            entry_row.append(&prev_button);
            entry_row.append(&next_button);

            let status = Label::new(None);
            status.set_wrap(true);
            status.set_xalign(0.0);
            status.add_css_class("dim-label");
            status.add_css_class("caption");
            status.set_margin_start(12);
            status.set_margin_end(12);
            status.set_margin_top(6);
            status.set_margin_bottom(4);

            let list = ListBox::new();
            list.set_selection_mode(SelectionMode::Single);
            list.set_activate_on_single_click(true);
            list.add_css_class("navigation-sidebar");
            list.add_css_class("search-results");
            list.connect_row_activated(clone!(
                #[weak(rename_to=panel)]
                obj,
                move |_, row| panel.go_to(row.index().max(0) as usize)
            ));

            let scroller = ScrolledWindow::builder()
                .hscrollbar_policy(PolicyType::Never)
                .vscrollbar_policy(PolicyType::Automatic)
                .hexpand(true)
                .vexpand(true)
                .child(&list)
                .build();

            let vbox = gtk4::Box::new(Orientation::Vertical, 0);
            vbox.append(&entry_row);
            vbox.append(&status);
            vbox.append(&scroller);
            vbox.set_parent(&*obj);

            obj.connect_map(|panel| panel.schedule_refresh(Duration::ZERO));
            obj.connect_unmap(|panel| panel.clear_highlights());

            self.vbox.replace(Some(vbox));
            self.entry.replace(Some(entry));
            self.status.replace(Some(status));
            self.list.replace(Some(list));
            self.prev_button.replace(Some(prev_button));
            self.next_button.replace(Some(next_button));
        }

        fn dispose(&self) {
            if let Some(id) = self.refresh_timeout.take() {
                id.remove();
            }
            if let Some(id) = self.search_timeout.take() {
                id.remove();
            }
            if let Some(vbox) = self.vbox.take() {
                vbox.unparent();
            }
        }
    }

    impl WidgetImpl for RnSearchPanel {}
}

glib::wrapper! {
    pub(crate) struct RnSearchPanel(ObjectSubclass<imp::RnSearchPanel>)
        @extends Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for RnSearchPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl RnSearchPanel {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn init(&self, appwindow: &RnAppWindow) {
        self.imp().appwindow.set(Some(appwindow));
        appwindow.overlays().connect_active_canvas_changed(clone!(
            #[weak(rename_to=panel)]
            self,
            move |_| {
                panel.clear_highlights();
                panel.schedule_refresh(Duration::ZERO);
            }
        ));
    }

    /// Das Suchfeld bekommt den Fokus, der Text darin wird markiert.
    pub(crate) fn focus_entry(&self) {
        if let Some(entry) = self.imp().entry.borrow().clone() {
            entry.grab_focus();
            entry.select_region(0, -1);
        }
    }

    fn active_canvas(&self) -> Option<RnCanvas> {
        self.imp().appwindow.upgrade()?.active_tab_canvas()
    }

    fn query(&self) -> String {
        self.imp()
            .entry
            .borrow()
            .as_ref()
            .map(|e| e.text().to_string())
            .unwrap_or_default()
    }

    /// Aufgerufen, wenn sich das Dokument geändert haben könnte.
    pub(crate) fn doc_changed(&self, canvas: &RnCanvas, content_changed: bool) {
        if content_changed && self.active_canvas().as_ref() == Some(canvas) {
            self.schedule_refresh(REFRESH_DELAY);
        }
    }

    fn schedule_refresh(&self, delay: Duration) {
        let imp = self.imp();
        imp.dirty.set(true);
        if !self.is_mapped() {
            return;
        }
        if let Some(id) = imp.refresh_timeout.take() {
            id.remove();
        }
        let id = glib::timeout_add_local_once(
            delay,
            clone!(
                #[weak(rename_to=panel)]
                self,
                move || {
                    panel.imp().refresh_timeout.take();
                    panel.refresh();
                }
            ),
        );
        imp.refresh_timeout.replace(Some(id));
    }

    fn schedule_search(&self) {
        let imp = self.imp();
        if let Some(id) = imp.search_timeout.take() {
            id.remove();
        }
        let id = glib::timeout_add_local_once(
            SEARCH_DELAY,
            clone!(
                #[weak(rename_to=panel)]
                self,
                move || {
                    panel.imp().search_timeout.take();
                    panel.imp().current.set(None);
                    panel.run_search();
                }
            ),
        );
        imp.search_timeout.replace(Some(id));
    }

    /// Liest Handschrift und Text des Dokuments neu und erkennt die Seiten, die sich geändert haben.
    fn refresh(&self) {
        let imp = self.imp();
        if !self.is_mapped() {
            return;
        }
        imp.dirty.set(false);
        let Some(canvas) = self.active_canvas() else {
            imp.regions.borrow_mut().clear();
            imp.typed.borrow_mut().clear();
            self.run_search();
            return;
        };
        let regions: Vec<HandwritingRegion> = canvas.engine_ref().handwriting_regions();
        let typed = canvas.engine_ref().typed_texts();
        imp.regions.replace(
            regions
                .iter()
                .map(|region| (region.page, region.fingerprint))
                .collect(),
        );
        imp.typed.replace(typed);
        self.run_search();

        if imp.recognizing.get() {
            // Läuft schon, danach wird noch einmal aufgefrischt.
            imp.dirty.set(true);
            return;
        }
        if !recognizer::is_supported() || imp.unavailable.borrow().is_some() {
            return;
        }
        let missing: Vec<HandwritingRegion> = {
            let cache = imp.cache.borrow();
            regions
                .into_iter()
                .filter(|region| !cache.contains_key(&region.fingerprint))
                .collect()
        };
        if missing.is_empty() {
            return;
        }
        self.recognize(missing);
    }

    fn recognize(&self, regions: Vec<HandwritingRegion>) {
        let imp = self.imp();
        imp.recognizing.set(true);
        imp.pending.set((0, regions.len()));
        self.update_status();

        let (tx, mut rx) = mpsc::unbounded::<RecognitionEvent>();
        std::thread::spawn(move || {
            for region in regions {
                let event = match recognizer::recognize(&region.strokes, None) {
                    Ok(words) => RecognitionEvent::Page {
                        fingerprint: region.fingerprint,
                        words,
                    },
                    Err(e @ (RecognitionError::NoRecognizer | RecognitionError::Unsupported)) => {
                        let _ = tx.unbounded_send(RecognitionEvent::Unavailable(e.to_string()));
                        return;
                    }
                    Err(e) => {
                        error!("Recognizing the handwriting of a page failed, Err: {e:?}");
                        // Leer merken, damit die Seite nicht immer wieder versucht wird.
                        RecognitionEvent::Page {
                            fingerprint: region.fingerprint,
                            words: vec![],
                        }
                    }
                };
                if tx.unbounded_send(event).is_err() {
                    return;
                }
            }
            let _ = tx.unbounded_send(RecognitionEvent::Done);
        });

        glib::spawn_future_local(clone!(
            #[weak(rename_to=panel)]
            self,
            async move {
                while let Some(event) = rx.next().await {
                    let imp = panel.imp();
                    match event {
                        RecognitionEvent::Page { fingerprint, words } => {
                            imp.cache.borrow_mut().insert(fingerprint, words);
                            let (done, total) = imp.pending.get();
                            imp.pending.set((done + 1, total));
                            panel.run_search();
                        }
                        RecognitionEvent::Unavailable(reason) => {
                            warn!("Handwriting recognition is not available: {reason}");
                            imp.unavailable.replace(Some(reason));
                            break;
                        }
                        RecognitionEvent::Done => break,
                    }
                }
                let imp = panel.imp();
                imp.recognizing.set(false);
                panel.update_status();
                if imp.dirty.get() {
                    panel.schedule_refresh(Duration::ZERO);
                }
            }
        ));
    }

    /// Sucht in dem, was zuletzt gelesen und erkannt wurde, und zeigt die Treffer.
    fn run_search(&self) {
        let imp = self.imp();
        let query = self.query();
        let hits = {
            let cache = imp.cache.borrow();
            let regions = imp.regions.borrow();
            let typed = imp.typed.borrow();
            let mut pages: Vec<SearchPage<'_>> = vec![];
            let page_entry = |pages: &mut Vec<SearchPage<'_>>, page: usize| -> usize {
                match pages.iter().position(|p| p.page == page) {
                    Some(i) => i,
                    None => {
                        pages.push(SearchPage {
                            page,
                            ..Default::default()
                        });
                        pages.len() - 1
                    }
                }
            };
            for (page, fingerprint) in regions.iter() {
                if let Some(words) = cache.get(fingerprint) {
                    let i = page_entry(&mut pages, *page);
                    pages[i].words = words.as_slice();
                }
            }
            for text in typed.iter() {
                let i = page_entry(&mut pages, text.page);
                pages[i].texts.push((text.text.as_str(), text.bounds));
            }
            pages.sort_by_key(|p| p.page);
            search(&pages, &query)
        };

        // Den aktuellen Treffer behalten, wenn er noch da ist.
        let current = imp.current.get().and_then(|i| {
            let old = imp.hits.borrow().get(i).cloned()?;
            hits.iter()
                .position(|h| h.page == old.page && h.bounds == old.bounds)
        });
        imp.current.set(current);
        imp.hits.replace(hits);
        self.rebuild_list();
        self.update_highlights();
        self.update_status();
    }

    fn rebuild_list(&self) {
        let imp = self.imp();
        let Some(list) = imp.list.borrow().clone() else {
            return;
        };
        list.remove_all();
        let hits = imp.hits.borrow();
        for hit in hits.iter().take(MAX_ROWS) {
            let row = gtk4::Box::new(Orientation::Vertical, 2);
            row.set_margin_top(4);
            row.set_margin_bottom(4);
            let heading = gtk4::Box::new(Orientation::Horizontal, 6);
            let icon = gtk4::Image::from_icon_name(if hit.handwritten {
                "pen-brush-symbolic"
            } else {
                "pen-typewriter-symbolic"
            });
            icon.set_tooltip_text(Some(&if hit.handwritten {
                gettext("Handwriting")
            } else {
                gettext("Typed Text")
            }));
            let page = Label::new(Some(&format!("{} {}", gettext("Page"), hit.page + 1)));
            page.add_css_class("caption-heading");
            page.set_xalign(0.0);
            heading.append(&icon);
            heading.append(&page);

            let snippet = Label::new(None);
            snippet.set_markup(&format!(
                "{}{}<b>{}</b>{}{}",
                escape(&hit.before),
                if hit.before.is_empty() { "" } else { " " },
                escape(&hit.matched),
                if hit.after.is_empty() { "" } else { " " },
                escape(&hit.after),
            ));
            snippet.set_wrap(true);
            snippet.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            snippet.set_xalign(0.0);
            snippet.set_halign(Align::Start);

            row.append(&heading);
            row.append(&snippet);
            list.append(&row);
        }
        if let Some(current) = imp.current.get()
            && let Some(row) = list.row_at_index(current as i32)
        {
            list.select_row(Some(&row));
        }
    }

    fn update_status(&self) {
        let imp = self.imp();
        let Some(status) = imp.status.borrow().clone() else {
            return;
        };
        let query = self.query();
        let n_hits = imp.hits.borrow().len();
        let mut parts: Vec<String> = vec![];

        if !query.trim().is_empty() {
            parts.push(match n_hits {
                0 => gettext("No matches"),
                1 => gettext("One match"),
                n => gettext("{} matches").replace("{}", &n.to_string()),
            });
            if n_hits > MAX_ROWS {
                parts.push(gettext("Showing the first {}").replace("{}", &MAX_ROWS.to_string()));
            }
        }
        if imp.recognizing.get() {
            let (done, total) = imp.pending.get();
            parts.push(
                gettext("Reading handwriting… page {} of {}")
                    .replacen("{}", &(done + 1).min(total).to_string(), 1)
                    .replacen("{}", &total.to_string(), 1),
            );
        } else if !recognizer::is_supported() {
            parts.push(gettext(
                "Handwriting recognition is only available on Windows. Only typed text is searched.",
            ));
        } else if imp.unavailable.borrow().is_some() {
            parts.push(gettext(
                "No handwriting recognition is installed. In Windows go to Settings > Time & Language > Language & Region, open the options of your language and install \"Handwriting\". Then restart Rnote.",
            ));
        } else if query.trim().is_empty() {
            parts.push(gettext(
                "Searches the handwriting and the typed text of the open document.",
            ));
        }
        status.set_text(&parts.join(" · "));

        let has_hits = n_hits > 0;
        if let Some(b) = imp.prev_button.borrow().as_ref() {
            b.set_sensitive(has_hits);
        }
        if let Some(b) = imp.next_button.borrow().as_ref() {
            b.set_sensitive(has_hits);
        }
    }

    fn update_highlights(&self) {
        let imp = self.imp();
        let Some(appwindow) = imp.appwindow.upgrade() else {
            return;
        };
        let Some(canvas) = self.active_canvas() else {
            return;
        };
        if let Some(old) = imp.highlighted_canvas.upgrade()
            && old != canvas
        {
            let widget_flags = old.engine_mut().set_search_highlights(vec![], None);
            appwindow.handle_widget_flags(widget_flags, &old);
        }
        let hits: Vec<_> = imp.hits.borrow().iter().map(|h| h.bounds).collect();
        let widget_flags = canvas
            .engine_mut()
            .set_search_highlights(hits, imp.current.get());
        appwindow.handle_widget_flags(widget_flags, &canvas);
        imp.highlighted_canvas.set(Some(&canvas));
    }

    fn clear_highlights(&self) {
        let imp = self.imp();
        let Some(appwindow) = imp.appwindow.upgrade() else {
            return;
        };
        if let Some(canvas) = imp.highlighted_canvas.upgrade() {
            let widget_flags = canvas.engine_mut().set_search_highlights(vec![], None);
            appwindow.handle_widget_flags(widget_flags, &canvas);
        }
        imp.highlighted_canvas.set(None);
    }

    fn go_relative(&self, delta: isize) {
        let imp = self.imp();
        let n = imp.hits.borrow().len();
        if n == 0 {
            return;
        }
        let next = match imp.current.get() {
            None if delta >= 0 => 0,
            None => n - 1,
            Some(i) => (i as isize + delta).rem_euclid(n as isize) as usize,
        };
        self.go_to(next);
    }

    /// Springt zum Treffer und markiert ihn.
    fn go_to(&self, index: usize) {
        let imp = self.imp();
        let Some(hit) = imp.hits.borrow().get(index).cloned() else {
            return;
        };
        imp.current.set(Some(index));
        if let Some(list) = imp.list.borrow().as_ref()
            && let Some(row) = list.row_at_index(index as i32)
        {
            list.select_row(Some(&row));
        }
        let (Some(appwindow), Some(canvas)) = (imp.appwindow.upgrade(), self.active_canvas())
        else {
            return;
        };
        self.update_highlights();
        let widget_flags = canvas.engine_mut().scroll_to_show(hit.bounds);
        appwindow.handle_widget_flags(widget_flags, &canvas);
    }
}
