//! Neue Datei nach dem PDF-Import benennen.
//!
//! Wird eine PDF in ein Dokument importiert, das noch keine Datei hat, wird das Dokument als Datei mit dem Namen
//! der PDF gespeichert (im Ordner des Datei-Browsers, sonst neben der PDF). Davor öffnet sich ein Dialog mit dem
//! Namen der PDF, ganz markiert, sodass man gleich einen anderen Namen eintippen kann. Schließt man den Dialog,
//! bleibt der Name der PDF.

use crate::RnAppWindow;
use crate::canvas::RnCanvas;
use adw::prelude::*;
use gettextrs::gettext;
use gtk4::{gio, glib, glib::clone};
use std::path::{Path, PathBuf};
use tracing::{debug, error};

const RESPONSE_KEEP: &str = "keep";
const RESPONSE_RENAME: &str = "rename";

/// Ask for the name of the document that a PDF was just imported into and save it under that name.
/// The name of the PDF is suggested and used when the dialog is dismissed.
pub(crate) async fn dialog_name_doc_after_pdf_import(
    appwindow: &RnAppWindow,
    canvas: &RnCanvas,
    pdf_file: &gio::File,
) {
    // The document got a file in the meantime, nothing to name anymore.
    if canvas.output_file().is_some() {
        return;
    }
    let Some(pdf_path) = pdf_file.path() else {
        return;
    };
    let Some(pdf_name) = pdf_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
    else {
        return;
    };
    let Some(folder) = target_folder(appwindow, &pdf_path) else {
        return;
    };

    let entry = gtk4::Entry::builder()
        .text(&pdf_name)
        .activates_default(true)
        .hexpand(true)
        .build();
    crate::touchkeyboard::show_on_touch(&entry);

    let folder_name = folder
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| folder.display().to_string());
    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Name the Document"))
        .body(gettext("The document is saved in the folder “{}”.").replace("{}", &folder_name))
        .extra_child(&entry)
        .close_response(RESPONSE_KEEP)
        .default_response(RESPONSE_RENAME)
        .build();
    dialog.add_responses(&[
        (RESPONSE_KEEP, &gettext("Keep PDF Name")),
        (RESPONSE_RENAME, &gettext("Rename")),
    ]);
    dialog.set_response_appearance(RESPONSE_RENAME, adw::ResponseAppearance::Suggested);
    entry.connect_text_notify(clone!(
        #[weak]
        dialog,
        move |entry| {
            dialog.set_response_enabled(RESPONSE_RENAME, !sanitize_name(&entry.text()).is_empty());
        }
    ));
    // Focus the name and select it completely, so typing replaces it.
    glib::idle_add_local_once(clone!(
        #[weak]
        entry,
        move || {
            entry.grab_focus();
            entry.select_region(0, -1);
        }
    ));

    let response = dialog.choose_future(Some(appwindow)).await;
    let name = if response.as_str() == RESPONSE_RENAME {
        Some(sanitize_name(&entry.text())).filter(|n| !n.is_empty())
    } else {
        None
    }
    .unwrap_or_else(|| sanitize_name(&pdf_name));
    let name = if name.is_empty() {
        gettext("Document")
    } else {
        name
    };

    // Saved in the meantime, e.g. with Ctrl+S.
    if canvas.output_file().is_some() {
        return;
    }
    let file_path = unique_file_path(&folder, &name);
    let file = gio::File::for_path(&file_path);
    appwindow.overlays().progressbar_start_pulsing();
    match canvas.save_document_to_file(&file).await {
        Ok(_) => {
            appwindow.overlays().progressbar_finish();
            let saved_name = file_path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or(name);
            appwindow.overlays().dispatch_toast_text(
                &gettext("Saved as “{}”").replace("{}", &saved_name),
                crate::overlays::TEXT_TOAST_TIMEOUT_DEFAULT,
            );
        }
        Err(e) => {
            error!(
                "Saving the document after the PDF import to '{}' failed, Err: {e:?}",
                file_path.display()
            );
            canvas.set_output_file(None);
            appwindow.overlays().progressbar_abort();
            appwindow
                .overlays()
                .dispatch_toast_error(&gettext("Saving document failed"));
        }
    }
}

/// The folder of the file browser, otherwise the folder of the PDF.
fn target_folder(appwindow: &RnAppWindow, pdf_path: &Path) -> Option<PathBuf> {
    appwindow
        .sidebar()
        .workspacebrowser()
        .dir_list_dir()
        .filter(|dir| dir.is_dir())
        .or_else(|| pdf_path.parent().map(Path::to_path_buf))
        .or_else(|| {
            debug!("No folder found to save the document after the PDF import");
            None
        })
}

/// Remove what is not allowed in file names (on Windows), surrounding spaces and a typed ".rnote" ending.
fn sanitize_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
        .collect();
    let cleaned = cleaned.trim();
    let cleaned = cleaned
        .strip_suffix(".rnote")
        .or_else(|| cleaned.strip_suffix(".RNOTE"))
        .unwrap_or(cleaned);
    cleaned.trim().trim_end_matches(['.', ' ']).to_string()
}

/// `<folder>/<name>.rnote`, or `<name> (2).rnote` etc. if that file already exists.
fn unique_file_path(folder: &Path, name: &str) -> PathBuf {
    let first = folder.join(format!("{name}.rnote"));
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| folder.join(format!("{name} ({n}).rnote")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize() {
        assert_eq!(sanitize_name("  Skript Kapitel 3 "), "Skript Kapitel 3");
        assert_eq!(sanitize_name("a/b:c?.rnote"), "abc");
        assert_eq!(sanitize_name("Notiz..."), "Notiz");
        assert_eq!(sanitize_name("***"), "");
    }

    #[test]
    fn unique_path() {
        let dir = std::env::temp_dir().join(format!("rnote-namedoc-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(unique_file_path(&dir, "x"), dir.join("x.rnote"));
        std::fs::write(dir.join("x.rnote"), b"").unwrap();
        assert_eq!(unique_file_path(&dir, "x"), dir.join("x (2).rnote"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
