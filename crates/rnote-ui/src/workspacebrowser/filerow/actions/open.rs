// Imports
use crate::RnAppWindow;
use crate::workspacebrowser::RnFileRow;
use gtk4::{gio, glib, glib::clone};

/// Create a new `open` action.
pub(crate) fn open(filerow: &RnFileRow, appwindow: &RnAppWindow) -> gio::SimpleAction {
    let action = gio::SimpleAction::new("open-file", None);
    action.connect_activate(clone!(
        #[weak]
        filerow,
        #[weak]
        appwindow,
        move |_, _| {
            let Some(current_file) = filerow.current_file() else {
                return;
            };
            glib::spawn_future_local(clone!(
                #[weak]
                appwindow,
                async move {
                    appwindow
                        .open_file_w_dialogs(current_file, None, true)
                        .await;
                }
            ));
        }
    ));
    action
}

/// Create a new `open-file-split` action, which opens the file to the right of the current document.
pub(crate) fn open_split(filerow: &RnFileRow, appwindow: &RnAppWindow) -> gio::SimpleAction {
    let action = gio::SimpleAction::new("open-file-split", None);
    action.connect_activate(clone!(
        #[weak]
        filerow,
        #[weak]
        appwindow,
        move |_, _| {
            let Some(current_file) = filerow.current_file() else {
                return;
            };
            glib::spawn_future_local(clone!(
                #[weak]
                appwindow,
                async move {
                    appwindow.open_file_in_split(current_file).await;
                }
            ));
        }
    ));
    action
}
