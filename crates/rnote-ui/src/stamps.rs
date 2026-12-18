//! Eigene Stempel: die Sammlung der aus Handschrift gespeicherten Stempel und die Suche nach ihren Fundstellen.
//!
//! Die Sammlung liegt als `stamps.json` im Datenordner der App, damit sie in allen Notizen zur Verfügung steht.
//! Die Fundstellen werden in den offenen Tabs und in allen Notizen des Ordners der Dateiansicht gesucht.

// Imports
use crate::{RnAppWindow, RnCanvas, config};
use futures::channel::oneshot;
use gettextrs::gettext;
use gtk4::{gdk, gio, glib, prelude::*};
use p2d::math::Vector2;
use rnote_engine::Image;
use rnote_engine::engine::{EngineSnapshot, StrokeContent};
use rnote_engine::pens::stamplibrary::{CustomStamp, StampLibrary, StampUsage};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use tracing::error;

/// Breite der kleinen Bilder der Fundstellen in Pixeln.
pub(crate) const USAGE_THUMB_WIDTH: i32 = 240;
/// So tief wird im Ordner der Dateiansicht nach Notizen gesucht.
const SCAN_MAX_DEPTH: usize = 6;
/// Höchstens so viele Notizen werden durchsucht.
const SCAN_MAX_FILES: usize = 500;

/// Die Fundstellen einer Datei, mit dem kleinen Bild der Umgebung.
type FileUsages = Vec<(StampUsage, Option<Image>)>;

thread_local! {
    static LIBRARY: RefCell<Option<StampLibrary>> = const { RefCell::new(None) };
    /// Bereits durchsuchte Dateien, nach Pfad und Änderungszeit, damit erneutes Suchen schnell geht.
    static SCAN_CACHE: RefCell<HashMap<PathBuf, (SystemTime, FileUsages)>> =
        RefCell::new(HashMap::new());
}

fn data_dir() -> PathBuf {
    glib::user_data_dir().join(config::APP_NAME)
}

fn library_file() -> PathBuf {
    data_dir().join("stamps.json")
}

fn folders_file() -> PathBuf {
    data_dir().join("stamp_folders.json")
}

fn read_json<T: serde::de::DeserializeOwned + Default>(path: &Path) -> T {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            error!("Reading '{}' failed, Err: {e:?}", path.display());
            T::default()
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => T::default(),
        Err(e) => {
            error!("Reading '{}' failed, Err: {e:?}", path.display());
            T::default()
        }
    }
}

fn write_json<T: serde::Serialize + ?Sized>(path: &Path, value: &T) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(value)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn load_library_from_disk() -> StampLibrary {
    StampLibrary::new(read_json(&library_file()), read_json(&folders_file()))
}

fn save_library_to_disk(lib: &StampLibrary) -> anyhow::Result<()> {
    write_json(&library_file(), &lib.stamps)?;
    write_json(&folders_file(), &lib.folders)?;
    Ok(())
}

/// Die ganze Sammlung: alle Stempel und Ordner.
pub(crate) fn stamp_library() -> StampLibrary {
    LIBRARY.with_borrow_mut(|lib| lib.get_or_insert_with(load_library_from_disk).clone())
}

/// Alle gespeicherten Stempel, in der Reihenfolge, in der sie gespeichert wurden.
pub(crate) fn library() -> Vec<CustomStamp> {
    stamp_library().stamps
}

/// Ändert die Sammlung und speichert sie.
pub(crate) fn modify_library<R>(f: impl FnOnce(&mut StampLibrary) -> R) -> R {
    LIBRARY.with_borrow_mut(|lib| {
        let lib = lib.get_or_insert_with(load_library_from_disk);
        let res = f(lib);
        if let Err(e) = save_library_to_disk(lib) {
            error!("Saving the stamps failed, Err: {e:?}");
        }
        res
    })
}

pub(crate) fn add_stamp(stamp: CustomStamp) {
    modify_library(|lib| lib.add_stamp(stamp));
}

/// Ein Name für einen neuen Stempel, der noch nicht vergeben ist.
pub(crate) fn next_stamp_name() -> String {
    let stamps = library();
    let mut n = stamps.len() + 1;
    loop {
        let name = gettext("Stamp {}").replace("{}", &n.to_string());
        if !stamps.iter().any(|s| s.name == name) {
            return name;
        }
        n += 1;
    }
}

/// Speichert die Auswahl im aktiven Dokument als neuen Stempel und wählt ihn für das Stempel-Werkzeug.
pub(crate) fn save_selection_as_stamp(appwindow: &RnAppWindow) {
    let Some(canvas) = appwindow.active_tab_canvas() else {
        return;
    };
    if canvas.engine_ref().nothing_selected() {
        appwindow.overlays().dispatch_toast_text(
            &gettext("Select the handwriting for the stamp first"),
            crate::overlays::TEXT_TOAST_TIMEOUT_DEFAULT,
        );
        return;
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    let name = next_stamp_name();
    let stamp_page = appwindow.overlays().penssidebar().stamp_page();
    let result = canvas.engine_ref().selection_to_stamp(id, name);
    match result {
        Ok(Some(mut stamp)) => {
            // in den Ordner, der gerade in „Meine Stempel“ offen ist
            stamp.folder = stamp_page.current_folder().unwrap_or_default();
            add_stamp(stamp.clone());
            appwindow
                .engine_config()
                .write()
                .pens_config
                .stamp_config
                .stamp = Some(stamp.clone());
            stamp_page.refresh_library(appwindow);
            stamp_page.refresh_ui(appwindow);
            appwindow.overlays().dispatch_toast_text(
                &gettext("Saved as “{}”. Place it with the stamp tool.").replace("{}", &stamp.name),
                crate::overlays::TEXT_TOAST_TIMEOUT_DEFAULT,
            );
        }
        Ok(None) => {
            appwindow.overlays().dispatch_toast_text(
                &gettext("The selection is empty"),
                crate::overlays::TEXT_TOAST_TIMEOUT_DEFAULT,
            );
        }
        Err(e) => {
            error!("Saving the selection as stamp failed, Err: {e:?}");
            appwindow
                .overlays()
                .dispatch_toast_error(&gettext("Saving the stamp failed"));
        }
    }
}

/// Ersetzt das Aussehen eines Stempels durch die Auswahl im aktiven Dokument. Name, Ordner und die Verknüpfung zu den
/// schon gesetzten Stempeln bleiben erhalten.
pub(crate) fn replace_stamp_with_selection(appwindow: &RnAppWindow, id: &str) {
    let Some(canvas) = appwindow.active_tab_canvas() else {
        return;
    };
    if canvas.engine_ref().nothing_selected() {
        appwindow.overlays().dispatch_toast_text(
            &gettext("Select the new handwriting for the stamp first"),
            crate::overlays::TEXT_TOAST_TIMEOUT_DEFAULT,
        );
        return;
    }
    match canvas
        .engine_ref()
        .selection_to_stamp(id.to_string(), String::new())
    {
        Ok(Some(content)) => {
            modify_library(|lib| lib.replace_stamp_content(id, &content));
            sync_chosen_stamp(appwindow);
            appwindow.overlays().dispatch_toast_text(
                &gettext("Stamp replaced. Stamps already placed keep their old look."),
                crate::overlays::TEXT_TOAST_TIMEOUT_DEFAULT,
            );
        }
        Ok(None) => {
            appwindow.overlays().dispatch_toast_text(
                &gettext("The selection is empty"),
                crate::overlays::TEXT_TOAST_TIMEOUT_DEFAULT,
            );
        }
        Err(e) => {
            error!("Replacing the stamp with the selection failed, Err: {e:?}");
            appwindow
                .overlays()
                .dispatch_toast_error(&gettext("Replacing the stamp failed"));
        }
    }
}

/// Gleicht den gewählten Stempel des Werkzeugs mit der Sammlung ab: nach Umbenennen oder Ersetzen gilt die neue Fassung,
/// nach dem Löschen wird der zuletzt gespeicherte Stempel gewählt.
pub(crate) fn sync_chosen_stamp(appwindow: &RnAppWindow) {
    let lib = stamp_library();
    {
        let mut config = appwindow.engine_config().write();
        let stamp_config = &mut config.pens_config.stamp_config;
        if let Some(chosen) = stamp_config.stamp.as_ref() {
            stamp_config.stamp = lib
                .stamp(&chosen.id)
                .cloned()
                .or_else(|| lib.stamps.last().cloned());
        }
    }
    let stamp_page = appwindow.overlays().penssidebar().stamp_page();
    stamp_page.refresh_library(appwindow);
    stamp_page.refresh_ui(appwindow);
}

/// Zeichnet die Umgebung einer Fundstelle klein. Läuft in einem Hintergrund-Thread.
fn render_usage_thumbnail(content: &StrokeContent, px_width: f64) -> Option<Image> {
    let result = || -> anyhow::Result<Option<Image>> {
        let Some(bounds) = content.bounds() else {
            return Ok(None);
        };
        let extents = bounds.extents();
        if extents[0] <= 0.0 || extents[1] <= 0.0 {
            return Ok(None);
        }
        let scale = px_width / extents[0];
        let width_px = (extents[0] * scale).ceil().max(1.0) as i32;
        let height_px = (extents[1] * scale).ceil().clamp(1.0, 1024.0) as i32;
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width_px, height_px)?;
        {
            let cx = cairo::Context::new(&surface)?;
            cx.scale(scale, scale);
            cx.translate(-bounds.mins[0], -bounds.mins[1]);
            content.draw_to_cairo(&cx, true, false, false, 0.0, scale)?;
        }
        Ok(Some(Image::try_from_cairo_surface(surface, bounds)?))
    };
    result().unwrap_or_else(|e| {
        error!("Rendering a stamp usage thumbnail failed, Err: {e:?}");
        None
    })
}

/// Wo eine Fundstelle liegt.
#[derive(Debug, Clone)]
pub(crate) enum UsageSource {
    /// Eine Notiz auf der Festplatte (die auch offen sein kann).
    File(PathBuf),
    /// Ein offenes, noch nicht gespeichertes Dokument.
    Unsaved(glib::WeakRef<RnCanvas>),
}

/// Eine Fundstelle eines Stempels.
#[derive(Debug, Clone)]
pub(crate) struct UsageHit {
    pub(crate) source: UsageSource,
    pub(crate) title: String,
    pub(crate) usage: StampUsage,
    pub(crate) texture: Option<gdk::Texture>,
}

fn to_texture(image: Option<Image>) -> Option<gdk::Texture> {
    image.and_then(|image| match image.to_memtexture() {
        Ok(texture) => Some(texture.upcast::<gdk::Texture>()),
        Err(e) => {
            error!("Creating stamp usage texture failed, Err: {e:?}");
            None
        }
    })
}

fn file_title(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

/// Alle Notizen (.rnote) im Ordner und seinen Unterordnern.
fn collect_rnote_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = vec![];
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                if !hidden && depth < SCAN_MAX_DEPTH {
                    stack.push((path, depth + 1));
                }
            } else if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("rnote"))
            {
                files.push(path);
                if files.len() >= SCAN_MAX_FILES {
                    return files;
                }
            }
        }
    }
    files
}

fn scan_file_blocking(path: &Path, px_width: f64) -> FileUsages {
    let result = || -> anyhow::Result<FileUsages> {
        let bytes = std::fs::read(path)?;
        let snapshot = EngineSnapshot::load_from_rnote_bytes_blocking(&bytes)?;
        Ok(snapshot
            .stamp_usages_with_content()
            .into_iter()
            .map(|(usage, content)| {
                let image = render_usage_thumbnail(&content, px_width);
                (usage, image)
            })
            .collect())
    };
    result().unwrap_or_else(|e| {
        error!(
            "Searching stamps in '{}' failed, Err: {e:?}",
            path.display()
        );
        vec![]
    })
}

/// Der Ordner, in dem nach Fundstellen gesucht wird: der Ordner der Dateiansicht.
pub(crate) fn search_dir(appwindow: &RnAppWindow) -> Option<PathBuf> {
    appwindow.sidebar().workspacebrowser().dir_list_dir()
}

/// Sucht alle Fundstellen von Stempeln: in den offenen Tabs (mit ungespeicherten Änderungen) und in allen
/// Notizen des Ordners der Dateiansicht.
pub(crate) async fn find_usages(appwindow: &RnAppWindow, scale_factor: i32) -> Vec<UsageHit> {
    let px_width = (USAGE_THUMB_WIDTH * scale_factor) as f64;
    let mut hits = vec![];
    let mut open_files: Vec<PathBuf> = vec![];

    // Offene Dokumente: aus dem Speicher, damit auch Ungespeichertes gefunden wird
    for wrapper in appwindow.get_all_tabs() {
        let canvas = wrapper.canvas();
        let path = canvas.output_file().and_then(|f| f.path());
        let found: Vec<(StampUsage, StrokeContent)> = {
            let engine = canvas.engine_ref();
            engine
                .stamp_usages()
                .into_iter()
                .map(|usage| {
                    let content = engine.stamp_usage_content(&usage);
                    (usage, content)
                })
                .collect()
        };
        let (source, title) = match &path {
            Some(path) => {
                open_files.push(path.clone());
                (UsageSource::File(path.clone()), file_title(path))
            }
            None => (
                UsageSource::Unsaved(canvas.downgrade()),
                canvas.doc_title_display(),
            ),
        };
        if found.is_empty() {
            continue;
        }
        let (tx, rx) = oneshot::channel();
        rayon::spawn(move || {
            let rendered: FileUsages = found
                .into_iter()
                .map(|(usage, content)| {
                    let image = render_usage_thumbnail(&content, px_width);
                    (usage, image)
                })
                .collect();
            let _ = tx.send(rendered);
        });
        if let Ok(rendered) = rx.await {
            for (usage, image) in rendered {
                hits.push(UsageHit {
                    source: source.clone(),
                    title: title.clone(),
                    usage,
                    texture: to_texture(image),
                });
            }
        }
    }

    // Notizen im Ordner der Dateiansicht
    let Some(dir) = search_dir(appwindow) else {
        return hits;
    };
    let (tx, rx) = oneshot::channel();
    rayon::spawn(move || {
        let _ = tx.send(collect_rnote_files(&dir));
    });
    let files = rx.await.unwrap_or_default();

    for path in files {
        if open_files.contains(&path) {
            continue;
        }
        let modified = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let cached = SCAN_CACHE.with_borrow(|cache| {
            cache
                .get(&path)
                .filter(|(time, _)| *time == modified)
                .map(|(_, found)| found.clone())
        });
        let found = match cached {
            Some(found) => found,
            None => {
                let (tx, rx) = oneshot::channel();
                let scan_path = path.clone();
                rayon::spawn(move || {
                    let _ = tx.send(scan_file_blocking(&scan_path, px_width));
                });
                let found = rx.await.unwrap_or_default();
                SCAN_CACHE.with_borrow_mut(|cache| {
                    cache.insert(path.clone(), (modified, found.clone()));
                });
                found
            }
        };
        let title = file_title(&path);
        for (usage, image) in found {
            hits.push(UsageHit {
                source: UsageSource::File(path.clone()),
                title: title.clone(),
                usage,
                texture: to_texture(image),
            });
        }
    }
    hits
}

/// Öffnet die Notiz der Fundstelle (oder wechselt zu ihrem Tab) und springt zum Stempel.
pub(crate) async fn go_to_usage(appwindow: &RnAppWindow, hit: &UsageHit) {
    let canvas = match &hit.source {
        UsageSource::Unsaved(weak) => {
            let Some(canvas) = weak.upgrade() else {
                return;
            };
            if let Some(page) = appwindow.overlays().all_pages().into_iter().find(|page| {
                page.child()
                    .downcast::<crate::RnCanvasWrapper>()
                    .is_ok_and(|w| w.canvas() == canvas)
            }) {
                appwindow.select_tab_page(&page);
            }
            canvas
        }
        UsageSource::File(path) => {
            if let Some(page) = appwindow.tabs_query_file_opened(path) {
                appwindow.select_tab_page(&page);
                let Some(canvas) = appwindow.active_tab_canvas() else {
                    return;
                };
                canvas
            } else {
                let Some(wrapper) = appwindow
                    .open_file_w_dialogs(gio::File::for_path(path), None, true)
                    .await
                else {
                    return;
                };
                wrapper.canvas()
            }
        }
    };
    // Erst scrollen, wenn der Tab sichtbar und seine Größe bekannt ist
    let bounds = hit.usage.bounds;
    glib::idle_add_local_once(glib::clone!(
        #[weak]
        appwindow,
        #[weak]
        canvas,
        move || {
            let margin = Vector2::new(40.0, 80.0);
            let widget_flags = canvas.engine_mut().scroll_to_doc_pos(bounds.mins - margin);
            appwindow.handle_widget_flags(widget_flags, &canvas);
        }
    ));
}
