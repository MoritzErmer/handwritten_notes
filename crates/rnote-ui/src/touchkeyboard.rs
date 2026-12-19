//! Bildschirmtastatur für Textfelder bei Touch- und Stifteingabe.
//!
//! GTK zeigt unter Windows die Touch-Tastatur nicht von selbst an, wenn man mit dem Finger in ein Textfeld
//! tippt (siehe <https://gitlab.gnome.org/GNOME/gtk/-/issues/4795>). Mit `show_on_touch()` öffnet ein Tippen mit
//! Finger oder Stift die Windows-Touch-Tastatur. Ein Mausklick öffnet sie nicht, damit sie bei angeschlossener
//! Tastatur nicht stört. Auf anderen Systemen tut die Funktion nichts.

use gtk4::{gdk, prelude::*};

/// Open the touch keyboard when the widget (e.g. a `gtk::Entry`) is tapped with the finger or the pen.
pub(crate) fn show_on_touch(widget: &impl IsA<gtk4::Widget>) {
    let gesture = gtk4::GestureClick::builder()
        .button(0)
        .propagation_phase(gtk4::PropagationPhase::Capture)
        .build();
    gesture.connect_released(|gesture, _, _, _| {
        let touch_or_pen = gesture
            .current_event_device()
            .map(|device| {
                matches!(
                    device.source(),
                    gdk::InputSource::Touchscreen | gdk::InputSource::Pen
                )
            })
            .unwrap_or(false);
        if touch_or_pen {
            show();
        }
    });
    widget.add_controller(gesture);
}

/// Show the touch keyboard of the system, if it is not shown already.
pub(crate) fn show() {
    #[cfg(target_os = "windows")]
    windows::show();
}

#[cfg(target_os = "windows")]
mod windows {
    //! Windows: die Touch-Tastatur über die COM-Schnittstelle `ITipInvocation` des Tastatur-Hosts (TabTip.exe)
    //! umschalten. Ob sie schon offen ist, sagt `IFrameworkInputPane::Location`. Läuft TabTip.exe noch nicht,
    //! wird es gestartet (über ShellExecute, da es uiAccess verlangt) und danach erneut umgeschaltet.

    use std::ffi::c_void;
    use std::time::Duration;
    use tracing::{debug, warn};

    type Hwnd = *mut c_void;
    type HResult = i32;

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    #[repr(C)]
    #[derive(Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    struct ITipInvocationVtbl {
        query_interface: usize,
        add_ref: usize,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        toggle: unsafe extern "system" fn(*mut c_void, Hwnd) -> HResult,
    }

    #[repr(C)]
    struct IFrameworkInputPaneVtbl {
        query_interface: usize,
        add_ref: usize,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        advise: usize,
        advise_with_hwnd: usize,
        unadvise: usize,
        location: unsafe extern "system" fn(*mut c_void, *mut Rect) -> HResult,
    }

    /// CLSID_UIHostNoLaunch
    const CLSID_UI_HOST_NO_LAUNCH: Guid = Guid {
        data1: 0x4ce5_76fa,
        data2: 0x83dc,
        data3: 0x4f88,
        data4: [0x95, 0x1c, 0x9d, 0x07, 0x82, 0xb4, 0xe3, 0x76],
    };
    /// IID_ITipInvocation
    const IID_ITIP_INVOCATION: Guid = Guid {
        data1: 0x37c9_94e7,
        data2: 0x432b,
        data3: 0x4834,
        data4: [0xa2, 0xf7, 0xdc, 0xe1, 0xf1, 0x3b, 0x83, 0x4b],
    };
    /// CLSID_FrameworkInputPane
    const CLSID_FRAMEWORK_INPUT_PANE: Guid = Guid {
        data1: 0xd512_0aa3,
        data2: 0x46ba,
        data3: 0x44c5,
        data4: [0x82, 0x2d, 0xca, 0x80, 0x92, 0xc1, 0xfc, 0x72],
    };
    /// IID_IFrameworkInputPane
    const IID_IFRAMEWORK_INPUT_PANE: Guid = Guid {
        data1: 0x5752_238b,
        data2: 0x24f0,
        data3: 0x495a,
        data4: [0x82, 0xf1, 0x2f, 0xd5, 0x93, 0x05, 0x67, 0x96],
    };

    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const CLSCTX_INPROC_SERVER: u32 = 0x1;
    const CLSCTX_LOCAL_SERVER: u32 = 0x4;
    const SW_SHOWNORMAL: i32 = 1;

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> HResult;
        fn CoCreateInstance(
            clsid: *const Guid,
            outer: *mut c_void,
            cls_context: u32,
            iid: *const Guid,
            out: *mut *mut c_void,
        ) -> HResult;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetDesktopWindow() -> Hwnd;
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: Hwnd,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show_cmd: i32,
        ) -> isize;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn ensure_com() {
        // GTK has usually initialized COM on the main thread already, then this only adds a reference (S_FALSE)
        // or reports a different apartment mode. Both are fine for the calls below.
        unsafe {
            CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED);
        }
    }

    /// Whether the touch keyboard is currently shown. `None` if it can't be determined.
    fn keyboard_visible() -> Option<bool> {
        let mut pane: *mut c_void = std::ptr::null_mut();
        let hr = unsafe {
            CoCreateInstance(
                &CLSID_FRAMEWORK_INPUT_PANE,
                std::ptr::null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_IFRAMEWORK_INPUT_PANE,
                &mut pane,
            )
        };
        if hr < 0 || pane.is_null() {
            debug!("FrameworkInputPane not available, HRESULT {hr:#x}");
            return None;
        }
        unsafe {
            let vtbl = &**(pane as *mut *const IFrameworkInputPaneVtbl);
            let mut rect = Rect::default();
            let hr = (vtbl.location)(pane, &mut rect);
            (vtbl.release)(pane);
            if hr < 0 {
                return None;
            }
            Some(rect.right > rect.left && rect.bottom > rect.top)
        }
    }

    /// Toggle the touch keyboard. Returns false if the keyboard host is not running.
    fn toggle() -> bool {
        let mut tip: *mut c_void = std::ptr::null_mut();
        let hr = unsafe {
            CoCreateInstance(
                &CLSID_UI_HOST_NO_LAUNCH,
                std::ptr::null_mut(),
                CLSCTX_INPROC_SERVER | CLSCTX_LOCAL_SERVER,
                &IID_ITIP_INVOCATION,
                &mut tip,
            )
        };
        if hr < 0 || tip.is_null() {
            debug!("Touch keyboard host not reachable, HRESULT {hr:#x}");
            return false;
        }
        unsafe {
            let vtbl = &**(tip as *mut *const ITipInvocationVtbl);
            let hr = (vtbl.toggle)(tip, GetDesktopWindow());
            (vtbl.release)(tip);
            if hr < 0 {
                warn!("Toggling the touch keyboard failed, HRESULT {hr:#x}");
            }
        }
        true
    }

    fn launch_tabtip() {
        let common = std::env::var("CommonProgramW6432")
            .or_else(|_| std::env::var("CommonProgramFiles"))
            .unwrap_or_else(|_| String::from(r"C:\Program Files\Common Files"));
        let path = format!(r"{common}\microsoft shared\ink\TabTip.exe");
        let operation = wide("open");
        let file = wide(&path);
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                operation.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if result <= 32 {
            warn!("Starting the touch keyboard '{path}' failed, code {result}");
        }
    }

    pub(super) fn show() {
        ensure_com();
        if keyboard_visible() == Some(true) {
            return;
        }
        if toggle() {
            return;
        }
        // The keyboard host is not running yet: start it, then show the keyboard once it is reachable.
        launch_tabtip();
        gtk4::glib::timeout_add_local_once(Duration::from_millis(400), || {
            if keyboard_visible() != Some(true) {
                toggle();
            }
        });
    }
}
