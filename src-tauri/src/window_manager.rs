use core_foundation::base::{CFType, TCFType};
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;
use core_graphics::geometry::CGRect;
use core_graphics::window::{
    copy_window_info, kCGNullWindowID, kCGWindowListExcludeDesktopElements,
    kCGWindowListOptionAll, kCGWindowListOptionOnScreenOnly, CGWindowListOption,
};
use objc::{class, msg_send, sel, sel_impl};

/// A normal on-screen application window, in front-to-back z-order.
#[derive(Debug, Clone)]
pub struct WindowInfo {
    /// CGWindowID — used later for thumbnail capture and AX raising.
    pub window_id: u32,
    pub pid: i32,
    pub app_name: String,
    /// None when the Screen Recording permission is missing (macOS hides
    /// window titles from CGWindowListCopyWindowInfo without it).
    pub title: Option<String>,
    pub bounds: Bounds,
    /// False for minimized windows and windows on other Spaces.
    pub on_screen: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct Bounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

type WindowDict = CFDictionary<CFString, CFType>;

fn get_i64(dict: &WindowDict, key: &str) -> Option<i64> {
    dict.find(CFString::new(key))
        .and_then(|v| v.downcast::<CFNumber>())
        .and_then(|n| n.to_i64())
}

fn get_f64(dict: &WindowDict, key: &str) -> Option<f64> {
    dict.find(CFString::new(key))
        .and_then(|v| v.downcast::<CFNumber>())
        .and_then(|n| n.to_f64())
}

fn get_string(dict: &WindowDict, key: &str) -> Option<String> {
    dict.find(CFString::new(key))
        .and_then(|v| v.downcast::<CFString>())
        .map(|s| s.to_string())
}

fn get_bounds(dict: &WindowDict) -> Option<Bounds> {
    let bounds_dict = dict
        .find(CFString::new("kCGWindowBounds"))
        .and_then(|v| v.downcast::<CFDictionary>())?;
    let rect = CGRect::from_dict_representation(&bounds_dict)?;
    Some(Bounds {
        x: rect.origin.x,
        y: rect.origin.y,
        width: rect.size.width,
        height: rect.size.height,
    })
}

fn query_windows(options: CGWindowListOption, on_screen: bool) -> Vec<WindowInfo> {
    let Some(raw) = copy_window_info(options, kCGNullWindowID) else {
        eprintln!("[window_manager] CGWindowListCopyWindowInfo returned NULL");
        return Vec::new();
    };
    let own_pid = std::process::id() as i64;

    let mut windows = Vec::new();
    for item in raw.iter() {
        let dict: WindowDict =
            unsafe { CFDictionary::wrap_under_get_rule(*item as CFDictionaryRef) };

        if get_i64(&dict, "kCGWindowLayer").unwrap_or(-1) != 0 {
            continue;
        }
        if get_f64(&dict, "kCGWindowAlpha").unwrap_or(1.0) <= 0.0 {
            continue;
        }
        if get_i64(&dict, "kCGWindowOwnerPID") == Some(own_pid) {
            continue; // our own (hidden) overlay window
        }
        let Some(bounds) = get_bounds(&dict) else { continue };
        if bounds.width < 40.0 || bounds.height < 40.0 {
            continue;
        }
        let Some(app_name) = get_string(&dict, "kCGWindowOwnerName") else { continue };
        let Some(window_id) = get_i64(&dict, "kCGWindowNumber") else { continue };
        let Some(pid) = get_i64(&dict, "kCGWindowOwnerPID") else { continue };

        windows.push(WindowInfo {
            window_id: window_id as u32,
            pid: pid as i32,
            app_name,
            title: get_string(&dict, "kCGWindowName"),
            bounds,
            on_screen,
        });
    }
    windows
}

/// Enumerates normal app windows: on-screen windows in true front-to-back
/// z-order first, then off-screen ones (minimized / other Spaces).
///
/// Two queries because only kCGWindowListOptionOnScreenOnly guarantees
/// z-ordering — kCGWindowListOptionAll does not, which previously broke
/// frontmost-app detection and MRU ordering. Off-screen windows must have
/// a title — untitled invisible layer-0 windows are almost always app
/// helper windows, not something to switch to.
pub fn list_windows() -> Vec<WindowInfo> {
    let mut windows = query_windows(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
        true,
    );
    let seen: std::collections::HashSet<u32> = windows.iter().map(|w| w.window_id).collect();

    let off_screen = query_windows(
        kCGWindowListOptionAll | kCGWindowListExcludeDesktopElements,
        false,
    );
    windows.extend(off_screen.into_iter().filter(|w| {
        !seen.contains(&w.window_id) && !w.title.as_deref().unwrap_or("").is_empty()
    }));
    windows
}

/// PID of the frontmost (focused) app via NSWorkspace — authoritative,
/// unlike inferring it from window z-order.
pub fn frontmost_pid() -> Option<i32> {
    unsafe {
        let workspace: *mut objc::runtime::Object =
            msg_send![class!(NSWorkspace), sharedWorkspace];
        let app: *mut objc::runtime::Object = msg_send![workspace, frontmostApplication];
        if app.is_null() {
            return None;
        }
        let pid: i32 = msg_send![app, processIdentifier];
        Some(pid)
    }
}

/// Debug dump of the current window list to the console.
#[allow(dead_code)]
pub fn log_windows() {
    let windows = list_windows();
    eprintln!("[window_manager] {} app windows (front to back):", windows.len());
    for w in &windows {
        eprintln!(
            "  id={:<7} pid={:<7} {:<28} {:>5.0}x{:<5.0} @({:>5.0},{:>4.0}) {}",
            w.window_id,
            w.pid,
            w.app_name,
            w.bounds.width,
            w.bounds.height,
            w.bounds.x,
            w.bounds.y,
            w.title.as_deref().unwrap_or("-")
        );
    }
    if !windows.is_empty() && windows.iter().all(|w| w.title.is_none()) {
        eprintln!(
            "[window_manager] no window titles visible — grant Screen Recording \
             permission (needed for milestone 4 thumbnails anyway)"
        );
    }
}
