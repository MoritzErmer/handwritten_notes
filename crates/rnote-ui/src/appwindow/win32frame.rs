//! Windows only: let the system decide the geometry of the maximized app window.
//!
//! GTK replaces the size and position that Windows proposes for a maximized window with its own values
//! (the work area of the monitor, see `_gdk_win32_surface_fill_min_max_info()` and the `maximizing` handling of
//! `WM_WINDOWPOSCHANGING` in GDK). That is meant for windows that draw their own frame. A window with the
//! native frame then ends up with a different size than Windows expects for a maximized window: the content can
//! be larger than the visible area (e.g. in tablet mode, where the bottom toolbar was cut off), and Windows and GTK
//! keep correcting each other's size, which made the window jitter.
//!
//! The window procedure of the app window is wrapped here. For these two messages the values that Windows
//! proposed are restored after GTK handled the message, everything else (e.g. the minimum size) stays as
//! GTK sets it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;

type Hwnd = *mut c_void;
type WndProc = unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize;

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct MinMaxInfo {
    pt_reserved: Point,
    pt_max_size: Point,
    pt_max_position: Point,
    pt_min_track_size: Point,
    pt_max_track_size: Point,
}

#[repr(C)]
struct WindowPos {
    hwnd: Hwnd,
    hwnd_insert_after: Hwnd,
    x: i32,
    y: i32,
    cx: i32,
    cy: i32,
    flags: u32,
}

const GWLP_WNDPROC: i32 = -4;
const WM_GETMINMAXINFO: u32 = 0x0024;
const WM_WINDOWPOSCHANGING: u32 = 0x0046;
const WM_NCDESTROY: u32 = 0x0082;

#[link(name = "user32")]
unsafe extern "system" {
    fn SetWindowLongPtrW(hwnd: Hwnd, index: i32, new_long: isize) -> isize;
    fn CallWindowProcW(prev: isize, hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
}

thread_local! {
    /// The original window procedures of the wrapped windows, by window handle.
    static ORIGINAL_WNDPROCS: RefCell<HashMap<usize, isize>> = RefCell::new(HashMap::new());
}

/// Wrap the window procedure of the given toplevel window. Does nothing if it is already wrapped.
///
/// # Safety
///
/// `hwnd` must be a valid window handle owned by the calling (GTK main) thread.
pub(crate) unsafe fn use_system_maximized_geometry(hwnd: Hwnd) {
    if hwnd.is_null() {
        return;
    }
    let already_wrapped =
        ORIGINAL_WNDPROCS.with(|procs| procs.borrow().contains_key(&(hwnd as usize)));
    if already_wrapped {
        return;
    }
    let new_proc: WndProc = wndproc;
    let original = unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, new_proc as usize as isize) };
    if original == 0 {
        return;
    }
    ORIGINAL_WNDPROCS.with(|procs| {
        procs.borrow_mut().insert(hwnd as usize, original);
    });
}

unsafe extern "system" fn wndproc(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize {
    let Some(original) =
        ORIGINAL_WNDPROCS.with(|procs| procs.borrow().get(&(hwnd as usize)).copied())
    else {
        return 0;
    };

    match msg {
        WM_GETMINMAXINFO if lparam != 0 => {
            let mmi = lparam as *mut MinMaxInfo;
            // Windows fills in its defaults before sending the message.
            let (max_size, max_position) = unsafe { ((*mmi).pt_max_size, (*mmi).pt_max_position) };
            let res = unsafe { CallWindowProcW(original, hwnd, msg, wparam, lparam) };
            unsafe {
                (*mmi).pt_max_size = max_size;
                (*mmi).pt_max_position = max_position;
            }
            res
        }
        WM_WINDOWPOSCHANGING if lparam != 0 => {
            let pos = lparam as *mut WindowPos;
            let (cx, cy) = unsafe { ((*pos).cx, (*pos).cy) };
            let res = unsafe { CallWindowProcW(original, hwnd, msg, wparam, lparam) };
            // GTK only changes the size here when it maximizes the window itself.
            unsafe {
                (*pos).cx = cx;
                (*pos).cy = cy;
            }
            res
        }
        WM_NCDESTROY => {
            ORIGINAL_WNDPROCS.with(|procs| {
                procs.borrow_mut().remove(&(hwnd as usize));
            });
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_WNDPROC, original);
                CallWindowProcW(original, hwnd, msg, wparam, lparam)
            }
        }
        _ => unsafe { CallWindowProcW(original, hwnd, msg, wparam, lparam) },
    }
}
