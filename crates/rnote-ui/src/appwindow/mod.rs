// Modules
mod actions;
mod appsettings;
mod imp;
#[cfg(target_os = "windows")]
mod win32frame;

// Imports
use crate::{
    FileType, RnApp, RnCanvas, RnCanvasWrapper, RnMainHeader, RnOverlays, RnSidebar, config,
    dialogs, env,
};
use adw::{prelude::*, subclass::prelude::*};
use core::cell::{Ref, RefMut};
use gettextrs::gettext;
use gtk4::{Application, IconTheme, Widget, gdk, gio, glib, glib::clone};
use p2d::math::Vector2;
use rnote_compose::Color;
use rnote_engine::document::DocumentConfig;
use rnote_engine::engine::{EngineConfig, EngineConfigShared};
use rnote_engine::ext::GdkRGBAExt;
use rnote_engine::pens::PenMode;
use rnote_engine::pens::PenStyle;
use rnote_engine::pens::pensconfig::brushconfig::BrushStyle;
use rnote_engine::pens::pensconfig::shaperconfig::ShaperStyle;
use rnote_engine::{WidgetFlags, engine::EngineTask};
use std::path::Path;
use std::time::Duration;
use tracing::{debug, error};

#[cfg(not(any(target_os = "windows", rnote_native_frame)))]
glib::wrapper! {
    pub(crate) struct RnAppWindow(ObjectSubclass<imp::RnAppWindow>)
        @extends Widget, gtk4::Window, adw::Window, gtk4::ApplicationWindow, adw::ApplicationWindow,
        @implements gio::ActionGroup, gio::ActionMap, gtk4::Accessible, gtk4::Buildable,
                    gtk4::ConstraintTarget, gtk4::Native, gtk4::Root, gtk4::ShortcutManager;
}

// On Windows the app window is a plain GTK window instead of a libadwaita window,
// because libadwaita windows always draw their own frame (client side decorations).
// That breaks Snap, Snap Layouts and split screen on Windows. See `setup_native_window_frame()`.
#[cfg(any(target_os = "windows", rnote_native_frame))]
glib::wrapper! {
    pub(crate) struct RnAppWindow(ObjectSubclass<imp::RnAppWindow>)
        @extends Widget, gtk4::Window, gtk4::ApplicationWindow,
        @implements gio::ActionGroup, gio::ActionMap, gtk4::Accessible, gtk4::Buildable,
                    gtk4::ConstraintTarget, gtk4::Native, gtk4::Root, gtk4::ShortcutManager;
}

impl RnAppWindow {
    const AUTOSAVE_INTERVAL_DEFAULT: u32 = 30;
    const PERIODIC_CONFIGSAVE_INTERVAL: u32 = 10;

    pub(crate) fn new(app: &Application) -> Self {
        glib::Object::builder().property("application", app).build()
    }

    pub(crate) fn engine_config(&self) -> &EngineConfigShared {
        &self.imp().engine_config
    }

    pub(crate) fn document_config_preset_ref(&self) -> Ref<'_, DocumentConfig> {
        self.imp().document_config_preset.borrow()
    }

    pub(crate) fn document_config_preset_mut(&self) -> RefMut<'_, DocumentConfig> {
        self.imp().document_config_preset.borrow_mut()
    }

    #[allow(unused)]
    pub(crate) fn pen_sounds(&self) -> bool {
        self.property::<bool>("pen-sounds")
    }

    #[allow(unused)]
    pub(crate) fn set_pen_sounds(&self, pen_sounds: bool) {
        self.set_property("pen-sounds", pen_sounds.to_value());
    }

    #[allow(unused)]
    pub(crate) fn snap_positions(&self) -> bool {
        self.property::<bool>("snap-positions")
    }

    #[allow(unused)]
    pub(crate) fn set_snap_positions(&self, snap_positions: bool) {
        self.set_property("snap-positions", snap_positions.to_value());
    }

    #[allow(unused)]
    pub(crate) fn pen_style(&self) -> PenStyle {
        PenStyle::from_variant(&self.property::<glib::Variant>("pen-style")).unwrap()
    }

    #[allow(unused)]
    pub(crate) fn set_pen_style(&self, pen_style: PenStyle) {
        self.set_property("pen-style", pen_style.to_variant().to_value());
    }

    /// Sets the pen style on the appwindow as a result of a user interaction
    /// (toolbar, sidebar, keyboard shortcut), respecting the pen mode locks.
    ///
    /// If the current pen mode is the eraser mode and the eraser tool is locked, the selection is redirected to the
    /// pen mode instead of being rejected. This prevents the tool mapped to the stylus eraser button from being
    /// overwritten accidentally, e.g. when the eraser button is still held (or the pen mode was not reset yet) while
    /// tapping a tool in the toolbar.
    pub(crate) fn set_pen_style_with_lock(&self, pen_style: PenStyle) {
        let Some(canvas) = self.active_tab_canvas() else {
            return;
        };
        // Nothing to do when the style is already active.
        // This also guards against programmatic UI updates (refresh_ui) re-triggering a style change.
        if canvas.engine_ref().current_pen_style_w_override() == pen_style {
            return;
        }
        let mut current_penmode = canvas.engine_ref().penholder.pen_mode_state().pen_mode();

        if current_penmode == PenMode::Eraser && self.lock_pen_state(PenMode::Eraser) {
            let widget_flags = canvas.engine_mut().change_pen_mode(PenMode::Pen);
            self.handle_widget_flags(widget_flags, &canvas);
            current_penmode = PenMode::Pen;

            if canvas.engine_ref().current_pen_style_w_override() == pen_style {
                self.refresh_ui();
                return;
            }
        }

        if self.lock_pen_state(current_penmode) {
            self.overlays().dispatch_toast_w_button_singleton(
                &gettext("Tool Locked"),
                &gettext("Unlock"),
                clone!(
                    #[weak(rename_to=appwindow)]
                    self,
                    #[weak]
                    canvas,
                    move |_reload_toast| {
                        let current_penmode =
                            canvas.engine_ref().penholder.pen_mode_state().pen_mode();
                        appwindow.set_lock_pen_state(current_penmode, false);
                        appwindow.refresh_ui();
                    }
                ),
                Some(Duration::from_secs(2)),
                &canvas.imp().locked_tool_toast_singleton,
            );
            self.refresh_ui();
        } else {
            self.set_pen_style(pen_style);
        }
    }

    #[allow(unused)]
    pub(crate) fn autosave(&self) -> bool {
        self.property::<bool>("autosave")
    }

    #[allow(unused)]
    pub(crate) fn set_autosave(&self, autosave: bool) {
        self.set_property("autosave", autosave.to_value());
    }

    #[allow(unused)]
    pub(crate) fn autosave_interval_secs(&self) -> u32 {
        self.property::<u32>("autosave-interval-secs")
    }

    #[allow(unused)]
    pub(crate) fn set_autosave_interval_secs(&self, autosave_interval_secs: u32) {
        self.set_property("autosave-interval-secs", autosave_interval_secs.to_value());
    }

    #[allow(unused)]
    pub(crate) fn righthanded(&self) -> bool {
        self.property::<bool>("righthanded")
    }

    #[allow(unused)]
    pub(crate) fn set_righthanded(&self, righthanded: bool) {
        self.set_property("righthanded", righthanded.to_value());
    }

    #[allow(unused)]
    pub(crate) fn block_pinch_zoom(&self) -> bool {
        self.property::<bool>("block-pinch-zoom")
    }

    #[allow(unused)]
    pub(crate) fn set_block_pinch_zoom(&self, block_pinch_zoom: bool) {
        self.set_property("block-pinch-zoom", block_pinch_zoom.to_value());
    }

    #[allow(unused)]
    pub(crate) fn respect_borders(&self) -> bool {
        self.property::<bool>("respect-borders")
    }

    #[allow(unused)]
    pub(crate) fn set_respect_borders(&self, respect_borders: bool) {
        self.set_property("respect-borders", respect_borders.to_value());
    }

    #[allow(unused)]
    pub(crate) fn touch_drawing(&self) -> bool {
        self.property::<bool>("touch-drawing")
    }

    #[allow(unused)]
    pub(crate) fn set_touch_drawing(&self, touch_drawing: bool) {
        self.set_property("touch-drawing", touch_drawing.to_value());
    }

    #[allow(unused)]
    pub(crate) fn focus_mode(&self) -> bool {
        self.property::<bool>("focus-mode")
    }

    #[allow(unused)]
    pub(crate) fn set_focus_mode(&self, focus_mode: bool) {
        self.set_property("focus-mode", focus_mode.to_value());
    }

    #[allow(unused)]
    pub(crate) fn devel_mode(&self) -> bool {
        self.property::<bool>("devel-mode")
    }

    #[allow(unused)]
    pub(crate) fn set_devel_mode(&self, devel_mode: bool) {
        self.set_property("devel-mode", devel_mode.to_value());
    }

    #[allow(unused)]
    pub(crate) fn visual_debug(&self) -> bool {
        self.property::<bool>("visual-debug")
    }

    #[allow(unused)]
    pub(crate) fn set_visual_debug(&self, visual_debug: bool) {
        self.set_property("visual-debug", visual_debug.to_value());
    }

    #[allow(unused)]
    pub(crate) fn save_in_progress(&self) -> bool {
        self.property::<bool>("save-in-progress")
    }

    #[allow(unused)]
    pub(crate) fn set_save_in_progress(&self, save_in_progress: bool) {
        self.set_property("save-in-progress", save_in_progress.to_value());
    }

    pub(crate) fn lock_pen_state(&self, pen_mode: PenMode) -> bool {
        match pen_mode {
            PenMode::Pen => self.property::<bool>("lock-pen"),
            PenMode::Eraser => self.property::<bool>("lock-eraser"),
        }
    }

    pub(crate) fn set_lock_pen_state(&self, pen_mode: PenMode, lock: bool) {
        match pen_mode {
            PenMode::Pen => self.set_property("lock-pen", lock.to_value()),
            PenMode::Eraser => self.set_property("lock-eraser", lock.to_value()),
        }
    }

    pub(crate) fn app(&self) -> RnApp {
        self.application().unwrap().downcast::<RnApp>().unwrap()
    }

    pub(crate) fn overview(&self) -> adw::TabOverview {
        self.imp().overview.get()
    }

    pub(crate) fn main_header(&self) -> RnMainHeader {
        self.imp().main_header.get()
    }

    pub(crate) fn split_view(&self) -> adw::OverlaySplitView {
        self.imp().split_view.get()
    }

    pub(crate) fn sidebar(&self) -> RnSidebar {
        self.imp().sidebar.get()
    }

    pub(crate) fn overlays(&self) -> RnOverlays {
        self.imp().overlays.get()
    }

    pub(crate) fn tabbar(&self) -> adw::TabBar {
        self.imp().tabbar.get()
    }

    /// Select the given page in the pane that holds it and give that pane the focus.
    pub(crate) fn select_tab_page(&self, page: &adw::TabPage) {
        let overlays = self.overlays();
        let tabview = overlays.tabview_of_page(page);
        tabview.set_selected_page(page);
        overlays.set_split_active(tabview == overlays.split_tabview(), self);
    }

    /// Must be called after application is associated with the window else the init will panic
    pub(crate) fn init(&self, add_initial_tab: bool) {
        let imp = self.imp();

        imp.overlays.get().init(self);
        imp.sidebar.get().init(self);
        imp.main_header.get().init(self);

        #[cfg(any(target_os = "windows", rnote_native_frame))]
        self.setup_native_window_frame();

        // actions and settings AFTER widget inits
        self.setup_icon_theme();
        self.setup_actions();
        self.setup_action_accels();

        if !self.app().settings_schema_found() {
            // Display an error toast if settings schema could not be found
            self.overlays().dispatch_toast_error(&gettext(
                "Settings schema is not installed. App settings could not be loaded and won't be saved.",
            ));
        } else {
            if let Err(e) = self.setup_settings_binds() {
                error!("Failed to setup settings binds, Err: {e:?}");
            }
            if let Err(e) = self.setup_periodic_save() {
                error!("Failed to setup periodic save, Err: {e:?}");
            }
            if let Err(e) = self.load_settings() {
                error!("Failed to load initial settings, Err: {e:?}");
            }
        }

        // An initial tab (canvas).
        if add_initial_tab {
            self.add_initial_tab();
        }

        // Anything that needs to be done right before showing the appwindow

        self.refresh_ui();

        // Notify about a crash in the previous session
        if let Some(crash_log) = crate::crashlog::take_previous_crash_log() {
            let crash_logs_dir = crash_log.parent().map(|p| p.to_path_buf());
            self.overlays().dispatch_toast_w_button(
                &gettext("Rnote closed unexpectedly last time. A crash log was saved."),
                &gettext("Open Folder"),
                move |_| {
                    if let Some(dir) = &crash_logs_dir
                        && let Err(e) = open::that(dir)
                    {
                        error!("Failed to open crash logs folder, Err: {e:?}");
                    }
                },
                None,
            );
        }
    }

    /// With the native window frame the window buttons are drawn by the system, so they must not be shown
    /// in the header bars a second time.
    #[cfg(any(target_os = "windows", rnote_native_frame))]
    fn setup_native_window_frame(&self) {
        for headerbar in [self.main_header().headerbar(), self.sidebar().headerbar()] {
            headerbar.set_show_start_title_buttons(false);
            headerbar.set_show_end_title_buttons(false);
        }
        self.add_css_class("native-frame");

        // Let Windows decide the size and position of the maximized window, see `win32frame`.
        #[cfg(target_os = "windows")]
        {
            let wrap = |appwindow: &Self| {
                if let Some(hwnd) = appwindow.hwnd() {
                    // SAFETY: valid window handle of this window, called from the main thread.
                    unsafe { win32frame::use_system_maximized_geometry(hwnd) };
                }
            };
            if self.is_realized() {
                wrap(self);
            }
            self.connect_realize(wrap);
        }

        // The window is maximized and restored by the system title bar. GTK's own title bar gestures would call
        // `gtk_window_maximize()` instead, which has to be avoided (see `maximize_native()`).
        if let Some(settings) = gtk4::Settings::default() {
            settings.set_gtk_titlebar_double_click(Some("none"));
            settings.set_gtk_titlebar_middle_click(Some("none"));
            settings.set_gtk_titlebar_right_click(Some("none"));
        }

        // Leaving fullscreen makes GTK restore the window. Maximize it again if it was maximized before.
        self.connect_fullscreened_notify(|appwindow| {
            let imp = appwindow.imp();
            if appwindow.is_fullscreen() {
                imp.maximized_before_fullscreen
                    .set(appwindow.is_maximized());
            } else if imp.maximized_before_fullscreen.take() {
                glib::idle_add_local_once(clone!(
                    #[weak]
                    appwindow,
                    move || appwindow.maximize_native()
                ));
            }
        });
    }

    /// The native window handle of the app window, if it is realized.
    #[cfg(target_os = "windows")]
    fn hwnd(&self) -> Option<*mut std::ffi::c_void> {
        use glib::translate::ToGlibPtr;

        unsafe extern "C" {
            fn gdk_win32_surface_get_handle(
                surface: *mut gdk::ffi::GdkSurface,
            ) -> *mut std::ffi::c_void;
        }

        let surface = self.surface()?;
        let surface_ptr: *mut gdk::ffi::GdkSurface = surface.to_glib_none().0;
        // SAFETY: the surface is a valid toplevel surface of this window and stays alive during the call.
        let hwnd = unsafe { gdk_win32_surface_get_handle(surface_ptr) };
        (!hwnd.is_null()).then_some(hwnd)
    }

    /// Maximize the window through the system instead of `gtk_window_maximize()`.
    ///
    /// GTK on Windows remembers a maximize request in the window's toplevel layout and from then on forces every
    /// size of the window to be at least the whole work area of the monitor, also after the window has been
    /// restored, snapped or arranged in split screen. Because the work area includes the system title bar,
    /// the content then is also taller than the visible area and the bottom toolbar is cut off.
    /// Maximizing through the system changes only the window state, so the layout stays intact.
    #[cfg(any(target_os = "windows", rnote_native_frame))]
    pub(crate) fn maximize_native(&self) {
        #[cfg(target_os = "windows")]
        {
            #[link(name = "user32")]
            unsafe extern "system" {
                fn ShowWindow(hwnd: *mut std::ffi::c_void, cmd_show: i32) -> i32;
            }
            const SW_MAXIMIZE: i32 = 3;

            if let Some(hwnd) = self.hwnd() {
                // SAFETY: valid window handle of this window, called from the main thread.
                unsafe {
                    ShowWindow(hwnd, SW_MAXIMIZE);
                }
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            // Only used for testing the Windows window variant on other platforms.
            self.maximize();
        }
    }

    fn setup_icon_theme(&self) {
        // add icon theme resource path because automatic lookup does not work in the devel build.
        let app_icon_theme =
            IconTheme::for_display(&<Self as gtk4::prelude::WidgetExt>::display(self));
        app_icon_theme.add_resource_path((String::from(config::APP_IDPATH) + "icons").as_str());
    }

    /// Called to close the window
    pub(crate) fn close_force(&self) {
        if self.app().settings_schema_found() {
            // Saving all state
            if let Err(e) = self.save_to_settings() {
                error!("Failed to save appwindow to settings, Err: {e:?}");
            }
        }

        // Closing the state tasks channel receiver for all tabs
        for tab in self
            .tabs_snapshot()
            .into_iter()
            .map(|p| p.child().downcast::<RnCanvasWrapper>().unwrap())
        {
            let canvas = tab.canvas();
            if let Err(err) = canvas.discard_draft() {
                error!(
                    "Discarding draft '{}' failed: {err}",
                    canvas.draft_file_name()
                )
            }
            // Eine laufende Vorlesungsaufnahme sauber abschließen.
            let _ = canvas.engine_mut().audio_recording_stop();
            let _ = canvas.engine_mut().set_active(false);
            canvas.engine_ref().engine_tasks_tx().send(EngineTask::Quit);
        }

        self.destroy();
    }

    // Returns true if the flags indicate that any loop that handles the flags should be quit. (usually an async event loop)
    pub(crate) fn handle_widget_flags(&self, widget_flags: WidgetFlags, canvas: &RnCanvas) {
        //debug!("handling widget flags: '{widget_flags:?}'");

        if widget_flags.redraw {
            canvas.queue_draw();
        }
        if widget_flags.resize {
            canvas.queue_resize();
        }
        if widget_flags.refresh_ui {
            self.refresh_ui();
        }
        if widget_flags.store_modified {
            canvas.set_unsaved_changes(true);
            canvas.set_empty(false);
        }
        if widget_flags.store_modified || widget_flags.resize {
            self.sidebar()
                .doc_preview()
                .doc_changed(canvas, widget_flags.store_modified);
            self.sidebar()
                .page_overview()
                .doc_changed(canvas, widget_flags.store_modified);
            self.sidebar()
                .search_panel()
                .doc_changed(canvas, widget_flags.store_modified);
        }
        if widget_flags.refresh_ui || widget_flags.store_modified {
            self.sidebar().lecture_audio().doc_changed(canvas);
        }
        if widget_flags.view_modified {
            canvas.queue_allocate();
        }
        if widget_flags.zoomed_temporarily {
            let total_zoom = canvas.engine_ref().camera.total_zoom();

            self.main_header()
                .canvasmenu()
                .refresh_zoom_reset_label(total_zoom);
            canvas.queue_resize();
        }
        if widget_flags.zoomed {
            let total_zoom = canvas.engine_ref().camera.total_zoom();
            let viewport = canvas.engine_ref().camera.viewport();

            canvas.canvas_layout_manager().update_old_viewport(viewport);
            self.main_header()
                .canvasmenu()
                .refresh_zoom_reset_label(total_zoom);
            canvas.queue_resize();
        }
        if widget_flags.deselect_color_setters {
            self.overlays().colorpicker().deselect_setters();
        }
        if let Some(hide_undo) = widget_flags.hide_undo {
            self.overlays()
                .penpicker()
                .undo_button()
                .set_sensitive(!hide_undo);
        }
        if let Some(hide_redo) = widget_flags.hide_redo {
            self.overlays()
                .penpicker()
                .redo_button()
                .set_sensitive(!hide_redo);
        }
        if let Some(enable_text_input) = widget_flags.enable_text_input {
            canvas.enable_text_input(enable_text_input);
        }
    }

    /// Get the active (selected) tab page.
    pub(crate) fn active_tab_page(&self) -> Option<adw::TabPage> {
        self.imp().overlays.active_tabview().selected_page()
    }

    pub(crate) fn transfer_page(
        &self,
        page: &adw::TabPage,
        other_view: &adw::TabView,
        position: i32,
    ) {
        self.imp()
            .overlays
            .tabview_of_page(page)
            .transfer_page(page, other_view, position);
    }

    pub(crate) fn n_tabs_open(&self) -> usize {
        self.imp().overlays.all_pages().len()
    }

    /// Returns a vector of all tabs of the current windows
    pub(crate) fn get_all_tabs(&self) -> Vec<RnCanvasWrapper> {
        self.imp()
            .overlays
            .all_pages()
            .into_iter()
            .map(|page| page.child().downcast::<crate::RnCanvasWrapper>().unwrap())
            .collect()
    }

    /// Get the active (selected) tab page child.
    pub(crate) fn active_tab_wrapper(&self) -> Option<RnCanvasWrapper> {
        self.active_tab_page()
            .map(|c| c.child().downcast::<RnCanvasWrapper>().unwrap())
    }

    /// Get the active (selected) tab page canvas.
    pub(crate) fn active_tab_canvas(&self) -> Option<RnCanvas> {
        self.active_tab_wrapper().map(|w| w.canvas())
    }

    /// adds the initial tab to the tabview
    fn add_initial_tab(&self) -> adw::TabPage {
        let wrapper = self.new_canvas_wrapper();
        self.append_wrapper_new_tab(&wrapper)
    }

    /// Creates a new canvas wrapper without attaching it as a tab.
    pub(crate) fn new_canvas_wrapper(&self) -> RnCanvasWrapper {
        let wrapper = RnCanvasWrapper::new();
        let widget_flags = wrapper
            .canvas()
            .engine_mut()
            .install_config(self.engine_config(), crate::env::pkg_data_dir().ok());
        wrapper.canvas().engine_mut().document.config = self.document_config_preset_ref().clone();
        self.handle_widget_flags(widget_flags, &wrapper.canvas());
        wrapper
    }

    /// Append the wrapper as a new tab and set it selected.
    pub(crate) fn append_wrapper_new_tab(&self, wrapper: &RnCanvasWrapper) -> adw::TabPage {
        // The tab page connections are handled in page_attached,
        // which is emitted when the page is added to the tabview.
        let tabview = self.overlays().active_tabview();
        let page = tabview.append(wrapper);
        tabview.set_selected_page(&page);
        page
    }

    pub(crate) fn tabs_snapshot(&self) -> Vec<adw::TabPage> {
        self.overlays().all_pages()
    }

    pub(crate) fn tabs_any_unsaved_changes(&self) -> bool {
        self.overlays()
            .all_pages()
            .iter()
            .map(|o| {
                o.child()
                    .downcast_ref::<RnCanvasWrapper>()
                    .unwrap()
                    .canvas()
            })
            .any(|c| c.unsaved_changes())
    }

    pub(crate) fn tabs_any_saves_in_progress(&self) -> bool {
        self.overlays()
            .all_pages()
            .iter()
            .map(|o| {
                o.child()
                    .downcast_ref::<RnCanvasWrapper>()
                    .unwrap()
                    .canvas()
            })
            .any(|c| c.save_in_progress())
    }

    pub(crate) fn tabs_query_file_opened(
        &self,
        input_file_path: impl AsRef<Path>,
    ) -> Option<adw::TabPage> {
        self.overlays()
            .all_pages()
            .into_iter()
            .filter_map(|tab_page| {
                Some((
                    tab_page.clone(),
                    tab_page
                        .child()
                        .downcast_ref::<RnCanvasWrapper>()
                        .unwrap()
                        .canvas()
                        .output_file()?
                        .path()?,
                ))
            })
            .find(|(_, output_file_path)| {
                crate::utils::paths_abs_eq(output_file_path, input_file_path.as_ref())
                    .unwrap_or(false)
            })
            .map(|(found, _)| found)
    }

    /// Set all unselected tabs inactive.
    ///
    /// This clears the rendering and deinits the current pen of the engine in the tabs.
    ///
    /// To set a tab active again and reinit all necessary state, use `canvas.engine_mut().set_active(true)`.
    pub(crate) fn tabs_set_unselected_inactive(&self) {
        for inactive_page in self
            .overlays()
            .all_pages()
            .into_iter()
            .filter(|p| !p.is_selected())
        {
            let canvas = inactive_page
                .child()
                .downcast::<RnCanvasWrapper>()
                .unwrap()
                .canvas();
            // no need to handle the widget flags, since the tabs become inactive
            let _ = canvas.engine_mut().set_active(false);
        }
    }

    /// Request to close the given tab.
    ///
    /// This must then be followed up by close_tab_finish() with confirm = true to close the tab,
    /// or confirm = false to revert.
    pub(crate) fn close_tab_request(&self, tab_page: &adw::TabPage) {
        self.overlays()
            .tabview_of_page(tab_page)
            .close_page(tab_page);
    }

    /// Complete a close_tab_request.
    ///
    /// Closes the given tab when confirm is true, else reverts so that close_tab_request() can be called again.
    pub(crate) fn close_tab_finish(&self, tab_page: &adw::TabPage, confirm: bool) {
        let canvas = tab_page
            .child()
            .downcast::<RnCanvasWrapper>()
            .unwrap()
            .canvas();
        if confirm && let Err(err) = canvas.discard_draft() {
            error!(
                "Discarding draft '{}' failed: {err}",
                canvas.draft_file_name()
            );
        }
        self.overlays()
            .tabview_of_page(tab_page)
            .close_page_finish(tab_page, confirm);
    }

    pub(crate) fn refresh_titles(&self, canvas: &RnCanvas) {
        // Titles
        let title = canvas.doc_title_display();
        let subtitle = canvas.doc_folderpath_display();

        self.set_title(Some(
            &(title.clone() + " - " + config::APP_NAME_CAPITALIZED),
        ));

        self.main_header()
            .main_title_unsaved_indicator()
            .set_visible(canvas.unsaved_changes());
        if canvas.unsaved_changes() {
            self.main_header()
                .main_title()
                .add_css_class("unsaved_changes");
        } else {
            self.main_header()
                .main_title()
                .remove_css_class("unsaved_changes");
        }

        self.main_header().main_title().set_title(&title);
        self.main_header().main_title().set_subtitle(&subtitle);
    }

    /// Open the file in the right pane, next to the document on the left.
    pub(crate) async fn open_file_in_split(&self, file: gio::File) {
        let overlays = self.overlays();
        if let Some(path) = file.path()
            && let Some(page) = self.tabs_query_file_opened(&path)
        {
            if overlays.tabview_of_page(&page) == overlays.split_tabview() {
                self.select_tab_page(&page);
            } else if overlays.tabview().n_pages() > 1 {
                overlays.split_toggle_page(&page, self);
            } else {
                self.select_tab_page(&page);
                overlays.dispatch_toast_text(
                    "Diese Datei ist schon offen. Wähle eine andere Datei für rechts.",
                    crate::overlays::TEXT_TOAST_TIMEOUT_DEFAULT,
                );
            }
            return;
        }
        // An empty document on the right, which the opened file then replaces.
        let placeholder = if overlays.split_shown() {
            None
        } else {
            let wrapper = self.new_canvas_wrapper();
            let split_tabview = overlays.split_tabview();
            let page = split_tabview.append(&wrapper);
            split_tabview.set_selected_page(&page);
            Some(page)
        };
        overlays.set_split_active(true, self);
        let opened = self.open_file_w_dialogs(file, None, true).await;
        if opened.is_none()
            && let Some(page) = placeholder
        {
            let canvas = page.child().downcast::<RnCanvasWrapper>().unwrap().canvas();
            if canvas.empty() && canvas.output_file().is_none() {
                self.close_tab_finish(&page, true);
            }
        }
    }

    /// Open several files. Multiple PDFs are offered to be appended to the current document.
    ///
    /// See `open_file_w_dialogs()` for a single file.
    pub(crate) async fn open_files_w_dialogs(&self, files: Vec<gio::File>) {
        if files.len() <= 1 {
            if let Some(file) = files.into_iter().next() {
                self.open_file_w_dialogs(file, None, true).await;
            }
            return;
        }
        // Several PDFs are appended together to the current document, the other files are opened one after another.
        let (pdfs, others): (Vec<gio::File>, Vec<gio::File>) = files
            .into_iter()
            .partition(|f| crate::FileType::lookup_file_type(f) == crate::FileType::PdfFile);
        for file in others {
            self.open_file_w_dialogs(file, None, true).await;
        }
        match pdfs.len() {
            0 => {}
            1 => {
                self.open_file_w_dialogs(pdfs.into_iter().next().unwrap(), None, true)
                    .await;
            }
            _ => crate::dialogs::import::dialog_append_pdfs(self, pdfs).await,
        }
    }

    /// Open the file, with import dialogs when appropriate.
    ///
    /// When the file is a rnote save file, `rnote_file_new_tab` determines if a new tab is opened,
    /// or if it loads and overwrites the content of the current active one.
    ///
    /// When import was successful, returns `Some(RnCanvasWrapper)` to which the file was imported to.
    /// If failed returns `None`.
    pub(crate) async fn open_file_w_dialogs(
        &self,
        input_file: gio::File,
        target_pos: Option<Vector2>,
        rnote_file_new_tab: bool,
    ) -> Option<RnCanvasWrapper> {
        self.overlays().progressbar_start_pulsing();
        match self
            .try_open_file(input_file, target_pos, rnote_file_new_tab)
            .await
        {
            Ok(Some(wrapper)) => {
                self.overlays().progressbar_finish();
                Some(wrapper)
            }
            Ok(None) => {
                self.overlays().progressbar_abort();
                None
            }
            Err(err) => {
                error!("Opening file with dialogs failed, Err: {err:?}");
                self.overlays()
                    .dispatch_toast_error(&gettext("Opening file failed"));
                self.overlays().progressbar_abort();
                None
            }
        }
    }

    /// Internal method for opening/importing content from a file with a supported content type.
    ///
    /// Returns Ok(Some) if file was imported, Ok(None) if not, Err if the import failed.
    async fn try_open_file(
        &self,
        input_file: gio::File,
        target_pos: Option<Vector2>,
        rnote_file_new_tab: bool,
    ) -> anyhow::Result<Option<RnCanvasWrapper>> {
        let file_imported = match FileType::lookup_file_type(&input_file) {
            FileType::RnoteFile => {
                let input_file_path = input_file.path().ok_or_else(|| {
                    anyhow::anyhow!("Could not open file '{input_file:?}', file path is None.")
                })?;

                // we grab focus
                self.present();
                // If the file is already opened in a tab, simply switch to it
                if let Some(page) = self.tabs_query_file_opened(input_file_path) {
                    self.select_tab_page(&page);
                    None
                } else {
                    let (rnote_file_new_tab, wrapper) =
                        match (rnote_file_new_tab, self.active_tab_wrapper()) {
                            (true, None) => (true, self.new_canvas_wrapper()),
                            // Create a new tab when the existing is already used
                            (true, Some(active_wrapper))
                                if !active_wrapper.canvas().empty()
                                    || active_wrapper.canvas().output_file().is_some() =>
                            {
                                (true, self.new_canvas_wrapper())
                            }
                            // Reuse the existing empty tab otherwise
                            (true, Some(active_wrapper)) => (false, active_wrapper),
                            (false, None) => (true, self.new_canvas_wrapper()),
                            (false, Some(active_wrapper)) => (false, active_wrapper),
                        };

                    let (bytes, _) = input_file.load_bytes_future().await?;
                    let widget_flags = wrapper
                        .canvas()
                        .load_in_rnote_bytes(bytes.to_vec(), input_file.path())
                        .await?;
                    if rnote_file_new_tab {
                        self.append_wrapper_new_tab(&wrapper);
                    }
                    self.handle_widget_flags(widget_flags, &wrapper.canvas());
                    Some(wrapper)
                }
            }
            FileType::VectorImageFile => {
                let wrapper = self
                    .active_tab_wrapper()
                    .ok_or_else(|| anyhow::anyhow!("No active tab to import into"))?;
                let (bytes, _) = input_file.load_bytes_future().await?;
                wrapper
                    .canvas()
                    .load_in_vectorimage_bytes(bytes.to_vec(), target_pos, self.respect_borders())
                    .await?;
                Some(wrapper)
            }
            FileType::BitmapImageFile => {
                let wrapper = self
                    .active_tab_wrapper()
                    .ok_or_else(|| anyhow::anyhow!("No active tab to import into"))?;
                let (bytes, _) = input_file.load_bytes_future().await?;
                wrapper
                    .canvas()
                    .load_in_bitmapimage_bytes(bytes.to_vec(), target_pos, self.respect_borders())
                    .await?;
                Some(wrapper)
            }
            FileType::XoppFile => {
                // a new tab for xopp file import
                let wrapper = self.new_canvas_wrapper();
                let file_imported = dialogs::import::dialog_import_xopp_w_prefs(
                    self,
                    &wrapper.canvas(),
                    input_file,
                )
                .await?;
                if file_imported {
                    self.append_wrapper_new_tab(&wrapper);
                    Some(wrapper)
                } else {
                    None
                }
            }
            FileType::PdfFile => {
                let wrapper = self
                    .active_tab_wrapper()
                    .ok_or_else(|| anyhow::anyhow!("No active tab to import into"))?;
                // A document without a file is named after the imported PDF, with the rename dialog open.
                let name_after_pdf = wrapper.canvas().output_file().is_none();
                let file_imported = dialogs::import::dialog_import_pdf_w_prefs(
                    self,
                    &wrapper.canvas(),
                    input_file.clone(),
                    target_pos,
                )
                .await?;
                if file_imported && name_after_pdf {
                    glib::spawn_future_local(clone!(
                        #[weak(rename_to = appwindow)]
                        self,
                        #[weak]
                        wrapper,
                        async move {
                            dialogs::namedoc::dialog_name_doc_after_pdf_import(
                                &appwindow,
                                &wrapper.canvas(),
                                &input_file,
                            )
                            .await;
                        }
                    ));
                }
                if file_imported { Some(wrapper) } else { None }
            }
            FileType::PlaintextFile => {
                let wrapper = self
                    .active_tab_wrapper()
                    .ok_or_else(|| anyhow::anyhow!("No active tab to import into"))?;
                let (bytes, _) = input_file.load_bytes_future().await?;
                wrapper
                    .canvas()
                    .load_in_text(String::from_utf8(bytes.to_vec())?, target_pos)?;
                Some(wrapper)
            }
            FileType::Folder => {
                if let Some(dir) = input_file.path() {
                    self.sidebar()
                        .workspacebrowser()
                        .workspacesbar()
                        .set_selected_workspace_dir(dir);
                }
                None
            }
            FileType::Unsupported => {
                return Err(anyhow::anyhow!("Tried to open unsupported file type"));
            }
        };

        Ok(file_imported)
    }

    /// Show the highlighter palette in the color picker while the highlighter is the active tool,
    /// otherwise the pen palette.
    pub(crate) fn sync_colorpicker_palette(&self) {
        let Some(canvas) = self.active_tab_canvas() else {
            return;
        };
        let highlighter = canvas.engine_ref().current_pen_style_w_override() == PenStyle::Brush
            && self.engine_config().read().pens_config.brush_config.style == BrushStyle::Marker;
        self.overlays()
            .colorpicker()
            .set_highlighter_palette_active(highlighter);
    }

    /// Show the colors of the current brush style in the color picker, e.g. after switching between the brush
    /// and the highlighter.
    pub(crate) fn sync_brush_colors(&self) {
        self.sync_colorpicker_palette();
        let Some(canvas) = self.active_tab_canvas() else {
            return;
        };
        if canvas.engine_ref().current_pen_style_w_override() != PenStyle::Brush {
            return;
        }
        let (stroke_color, fill_color) = {
            let engine_config = self.engine_config().read();
            let brush_config = &engine_config.pens_config.brush_config;
            match brush_config.style {
                BrushStyle::Marker => (
                    brush_config.marker_options.stroke_color,
                    brush_config.marker_options.fill_color,
                ),
                BrushStyle::Solid => (
                    brush_config.solid_options.stroke_color,
                    brush_config.solid_options.fill_color,
                ),
                BrushStyle::Textured => (brush_config.textured_options.stroke_color, None),
            }
        };
        let colorpicker = self.overlays().colorpicker();
        colorpicker.set_stroke_color(gdk::RGBA::from_compose_color(
            stroke_color.unwrap_or(Color::TRANSPARENT),
        ));
        if let Some(fill_color) = fill_color {
            colorpicker.set_fill_color(gdk::RGBA::from_compose_color(fill_color));
        }
    }

    /// Refresh the UI from the global state and from the current active tab page.
    pub(crate) fn refresh_ui(&self) {
        let canvas = self.active_tab_canvas();

        self.overlays().penssidebar().brush_page().refresh_ui(self);
        self.overlays().penssidebar().shaper_page().refresh_ui(self);
        self.overlays()
            .penssidebar()
            .typewriter_page()
            .refresh_ui(self);
        self.overlays().penssidebar().eraser_page().refresh_ui(self);
        self.overlays()
            .penssidebar()
            .selector_page()
            .refresh_ui(self);
        self.overlays().penssidebar().tools_page().refresh_ui(self);
        self.overlays().penssidebar().stamp_page().refresh_ui(self);
        self.sidebar().settings_panel().refresh_ui(self);

        if let Some(canvas) = canvas {
            self.refresh_titles(&canvas);

            // Avoids already borrowed
            let pen_style = canvas.engine_ref().current_pen_style_w_override();
            let pen_sounds = canvas.engine_ref().pen_sounds();
            let snap_positions = self.engine_config().read().snap_positions;
            let total_zoom = canvas.engine_ref().camera.total_zoom();
            let can_undo = canvas.engine_ref().can_undo();
            let can_redo = canvas.engine_ref().can_redo();
            let visual_debug = self.engine_config().read().visual_debug;

            self.overlays()
                .penpicker()
                .undo_button()
                .set_sensitive(can_undo);
            self.overlays()
                .penpicker()
                .redo_button()
                .set_sensitive(can_redo);
            self.main_header()
                .canvasmenu()
                .refresh_zoom_reset_label(total_zoom);
            self.set_pen_style(pen_style);
            self.set_pen_sounds(pen_sounds);
            self.set_snap_positions(snap_positions);
            self.set_visual_debug(visual_debug);

            self.sync_colorpicker_palette();

            // Current pen
            match pen_style {
                PenStyle::Brush => {
                    let brush_style = self.engine_config().read().pens_config.brush_config.style;
                    self.overlays()
                        .penpicker()
                        .set_brush_toggles_active(brush_style);
                    self.overlays()
                        .penssidebar()
                        .sidebar_stack()
                        .set_visible_child_name("brush_page");

                    let style = self.engine_config().read().pens_config.brush_config.style;
                    match style {
                        BrushStyle::Marker => {
                            let stroke_color = self
                                .engine_config()
                                .read()
                                .pens_config
                                .brush_config
                                .marker_options
                                .stroke_color
                                .unwrap_or(Color::TRANSPARENT);
                            let fill_color = self
                                .engine_config()
                                .read()
                                .pens_config
                                .brush_config
                                .marker_options
                                .fill_color
                                .unwrap_or(Color::TRANSPARENT);
                            self.overlays()
                                .colorpicker()
                                .set_stroke_color(gdk::RGBA::from_compose_color(stroke_color));
                            self.overlays()
                                .colorpicker()
                                .set_fill_color(gdk::RGBA::from_compose_color(fill_color));
                        }
                        BrushStyle::Solid => {
                            let stroke_color = self
                                .engine_config()
                                .read()
                                .pens_config
                                .brush_config
                                .solid_options
                                .stroke_color
                                .unwrap_or(Color::TRANSPARENT);
                            let fill_color = self
                                .engine_config()
                                .read()
                                .pens_config
                                .brush_config
                                .solid_options
                                .fill_color
                                .unwrap_or(Color::TRANSPARENT);
                            self.overlays()
                                .colorpicker()
                                .set_stroke_color(gdk::RGBA::from_compose_color(stroke_color));
                            self.overlays()
                                .colorpicker()
                                .set_fill_color(gdk::RGBA::from_compose_color(fill_color));
                        }
                        BrushStyle::Textured => {
                            let stroke_color = self
                                .engine_config()
                                .read()
                                .pens_config
                                .brush_config
                                .textured_options
                                .stroke_color
                                .unwrap_or(Color::TRANSPARENT);
                            self.overlays()
                                .colorpicker()
                                .set_stroke_color(gdk::RGBA::from_compose_color(stroke_color));
                        }
                    }
                }
                PenStyle::Shaper => {
                    self.overlays().penpicker().shaper_toggle().set_active(true);
                    self.overlays()
                        .penssidebar()
                        .sidebar_stack()
                        .set_visible_child_name("shaper_page");

                    let style = self.engine_config().read().pens_config.shaper_config.style;
                    match style {
                        ShaperStyle::Smooth => {
                            let stroke_color = self
                                .engine_config()
                                .read()
                                .pens_config
                                .shaper_config
                                .smooth_options
                                .stroke_color
                                .unwrap_or(Color::TRANSPARENT);
                            let fill_color = self
                                .engine_config()
                                .read()
                                .pens_config
                                .shaper_config
                                .smooth_options
                                .fill_color
                                .unwrap_or(Color::TRANSPARENT);
                            self.overlays()
                                .colorpicker()
                                .set_stroke_color(gdk::RGBA::from_compose_color(stroke_color));
                            self.overlays()
                                .colorpicker()
                                .set_fill_color(gdk::RGBA::from_compose_color(fill_color));
                        }
                        ShaperStyle::Rough => {
                            let stroke_color = self
                                .engine_config()
                                .read()
                                .pens_config
                                .shaper_config
                                .rough_options
                                .stroke_color
                                .unwrap_or(Color::TRANSPARENT);
                            let fill_color = self
                                .engine_config()
                                .read()
                                .pens_config
                                .shaper_config
                                .rough_options
                                .fill_color
                                .unwrap_or(Color::TRANSPARENT);
                            self.overlays()
                                .colorpicker()
                                .set_stroke_color(gdk::RGBA::from_compose_color(stroke_color));
                            self.overlays()
                                .colorpicker()
                                .set_fill_color(gdk::RGBA::from_compose_color(fill_color));
                        }
                    }
                }
                PenStyle::Typewriter => {
                    self.overlays()
                        .penpicker()
                        .typewriter_toggle()
                        .set_active(true);
                    self.overlays()
                        .penssidebar()
                        .sidebar_stack()
                        .set_visible_child_name("typewriter_page");

                    let text_color = self
                        .engine_config()
                        .read()
                        .pens_config
                        .typewriter_config
                        .text_style
                        .color;
                    self.overlays()
                        .colorpicker()
                        .set_stroke_color(gdk::RGBA::from_compose_color(text_color));
                }
                PenStyle::Eraser => {
                    self.overlays().penpicker().eraser_toggle().set_active(true);
                    self.overlays()
                        .penssidebar()
                        .sidebar_stack()
                        .set_visible_child_name("eraser_page");
                }
                PenStyle::Selector => {
                    self.overlays()
                        .penpicker()
                        .selector_toggle()
                        .set_active(true);
                    self.overlays()
                        .penssidebar()
                        .sidebar_stack()
                        .set_visible_child_name("selector_page");
                }
                PenStyle::Tools => {
                    self.overlays().penpicker().tools_toggle().set_active(true);
                    self.overlays()
                        .penssidebar()
                        .sidebar_stack()
                        .set_visible_child_name("tools_page");
                }
                PenStyle::Stamp => {
                    self.overlays().penpicker().stamp_toggle().set_active(true);
                    self.overlays()
                        .penssidebar()
                        .sidebar_stack()
                        .set_visible_child_name("stamp_page");
                }
            }
        }
    }

    pub(crate) fn load_global_config_from_settings(
        &self,
        settings: &gio::Settings,
    ) -> anyhow::Result<()> {
        {
            // load engine config
            let engine_config_str = settings.string("engine-config");

            if engine_config_str.is_empty() {
                // On first app startup the engine config is empty, so we don't log an error
                debug!("Did not load `engine-config` from settings, was empty");
            } else {
                let engine_config = serde_json::from_str::<EngineConfig>(&engine_config_str)?;
                self.engine_config().load_values(engine_config);
            }
        }

        {
            // load document config preset
            let document_config_preset_str = settings.string("document-config-preset");

            if document_config_preset_str.is_empty() {
                // On first app startup the document config preset is empty, so we don't log an error
                debug!("Did not load `document-config-preset` from settings, was empty");
            } else {
                let document_config_preset =
                    serde_json::from_str::<DocumentConfig>(&document_config_preset_str)?;
                self.imp()
                    .document_config_preset
                    .replace(document_config_preset);
            }
        }

        if let Some(canvas) = self.active_tab_canvas() {
            let widget_flags = canvas
                .engine_mut()
                .install_config(self.engine_config(), env::pkg_data_dir().ok());
            self.handle_widget_flags(widget_flags, &canvas);
        }
        Ok(())
    }

    pub(crate) fn save_global_config_to_settings(
        &self,
        settings: &gio::Settings,
    ) -> anyhow::Result<()> {
        let engine_config_str = serde_json::to_string(self.engine_config())?;
        settings.set_string("engine-config", engine_config_str.as_str())?;
        let document_config_preset_str =
            serde_json::to_string(&*self.document_config_preset_ref())?;
        settings.set_string(
            "document-config-preset",
            document_config_preset_str.as_str(),
        )?;
        Ok(())
    }

    /// exports and writes the engine config as json into the file.
    /// Only for debugging!
    pub(crate) async fn export_engine_config(&self, file: &gio::File) -> anyhow::Result<()> {
        let config_serialized = serde_json::to_string_pretty(self.engine_config())?;

        crate::utils::create_replace_file_future(config_serialized.into_bytes(), file).await?;

        if let Some(canvas) = self.active_tab_canvas() {
            canvas.set_last_export_dir(file.parent());
        }

        Ok(())
    }
}
