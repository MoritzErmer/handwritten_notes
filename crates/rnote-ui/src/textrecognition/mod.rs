//! Handschrift erkennen: Suche in der Handschrift und "In Text umwandeln" für eine Auswahl.

pub(crate) mod recognizer;
pub(crate) mod searchpanel;

// Re-exports
pub(crate) use searchpanel::RnSearchPanel;

// Imports
use crate::RnAppWindow;
use adw::prelude::*;
use futures::channel::oneshot;
use gettextrs::gettext;
use gtk4::glib;
use recognizer::{RecognitionError, RecognizedWord};
use rnote_engine::engine::textsearch::words_to_text;

/// Erkennt die ausgewählte Handschrift und bietet an, sie durch den Text zu ersetzen oder ihn zu kopieren.
pub(crate) fn recognize_selection(appwindow: &RnAppWindow) {
    let Some(canvas) = appwindow.active_tab_canvas() else {
        return;
    };
    let toast = |text: String| {
        appwindow
            .overlays()
            .dispatch_toast_text(&text, crate::overlays::TEXT_TOAST_TIMEOUT_DEFAULT);
    };
    if !recognizer::is_supported() {
        toast(gettext(
            "Handwriting recognition is only available on Windows",
        ));
        return;
    }
    let Some((strokes, _bounds)) = canvas.engine_ref().selection_handwriting() else {
        toast(gettext("Select the handwriting to recognize first"));
        return;
    };

    appwindow.overlays().progressbar_start_pulsing();
    let (tx, rx) = oneshot::channel::<Result<Vec<RecognizedWord>, RecognitionError>>();
    std::thread::spawn(move || {
        let _ = tx.send(recognizer::recognize(&strokes, None));
    });

    glib::spawn_future_local(glib::clone!(
        #[weak]
        appwindow,
        #[weak]
        canvas,
        async move {
            let result = rx.await;
            appwindow.overlays().progressbar_finish();
            let words = match result {
                Ok(Ok(words)) => words,
                Ok(Err(RecognitionError::NoRecognizer)) => {
                    appwindow.overlays().dispatch_toast_error(&gettext(
                        "No handwriting recognition is installed. In Windows go to Settings > Time & Language > Language & Region, open the options of your language and install \"Handwriting\". Then restart Rnote.",
                    ));
                    return;
                }
                Ok(Err(e)) => {
                    tracing::error!("Recognizing the selected handwriting failed, Err: {e:?}");
                    appwindow
                        .overlays()
                        .dispatch_toast_error(&gettext("Recognizing the handwriting failed"));
                    return;
                }
                Err(_) => return,
            };
            let (text, line_height) = words_to_text(&words);
            if text.trim().is_empty() {
                appwindow.overlays().dispatch_toast_text(
                    &gettext("No text was recognized in the selection"),
                    crate::overlays::TEXT_TOAST_TIMEOUT_DEFAULT,
                );
                return;
            }

            let text_view = gtk4::TextView::builder()
                .wrap_mode(gtk4::WrapMode::WordChar)
                .top_margin(8)
                .bottom_margin(8)
                .left_margin(8)
                .right_margin(8)
                .build();
            text_view.buffer().set_text(&text);
            text_view.add_css_class("card");
            let scroller = gtk4::ScrolledWindow::builder()
                .hscrollbar_policy(gtk4::PolicyType::Never)
                .min_content_height(120)
                .max_content_height(360)
                .propagate_natural_height(true)
                .child(&text_view)
                .build();

            let dialog = adw::AlertDialog::new(
                Some(&gettext("Recognized Text")),
                Some(&gettext(
                    "Check the text and correct it if needed. Replacing can be undone.",
                )),
            );
            dialog.set_extra_child(Some(&scroller));
            dialog.add_responses(&[
                ("cancel", &gettext("Cancel")),
                ("copy", &gettext("Copy")),
                ("replace", &gettext("Replace with Text")),
            ]);
            dialog.set_response_appearance("replace", adw::ResponseAppearance::Suggested);
            dialog.set_default_response(Some("replace"));
            dialog.set_close_response("cancel");

            let response = dialog.choose_future(Some(&appwindow)).await;
            let buffer = text_view.buffer();
            let text = buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), false)
                .to_string();
            match response.as_str() {
                "copy" => {
                    appwindow.clipboard().set_text(&text);
                    appwindow.overlays().dispatch_toast_text(
                        &gettext("Text copied"),
                        crate::overlays::TEXT_TOAST_TIMEOUT_DEFAULT,
                    );
                }
                "replace" => {
                    let widget_flags = canvas
                        .engine_mut()
                        .replace_selection_handwriting_with_text(text, line_height);
                    appwindow.handle_widget_flags(widget_flags, &canvas);
                }
                _ => {}
            }
        }
    ));
}
