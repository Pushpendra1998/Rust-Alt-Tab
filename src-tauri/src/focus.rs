use std::ffi::c_void;

use core_foundation::array::CFArray;
use core_foundation::base::{CFRelease, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::string::{CFString, CFStringRef};

type AXUIElementRef = *const c_void;
type AXError = i32;

const K_AX_ERROR_SUCCESS: AXError = 0;

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    fn AXUIElementCopyAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> AXError;
    fn AXUIElementSetAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: CFTypeRef,
    ) -> AXError;
    fn AXUIElementPerformAction(element: AXUIElementRef, action: CFStringRef) -> AXError;
    // Private but stable API (used by AltTab, yabai, etc.) — the only way to
    // map an AXUIElement window to its CGWindowID.
    fn _AXUIElementGetWindow(element: AXUIElementRef, out_window_id: *mut u32) -> AXError;
}

/// Raises the specific window (matched by CGWindowID) and makes its app
/// frontmost. Requires Accessibility permission.
pub fn focus_window(pid: i32, window_id: u32) {
    unsafe {
        let app = AXUIElementCreateApplication(pid);
        if app.is_null() {
            eprintln!("[focus] AXUIElementCreateApplication failed for pid {pid}");
            return;
        }

        // Raise the matching window within the app.
        let windows_attr = CFString::new("AXWindows");
        let mut value: CFTypeRef = std::ptr::null();
        let err = AXUIElementCopyAttributeValue(
            app,
            windows_attr.as_concrete_TypeRef(),
            &mut value,
        );
        let mut raised = false;
        if err == K_AX_ERROR_SUCCESS && !value.is_null() {
            let windows: CFArray<*const c_void> =
                CFArray::wrap_under_create_rule(value as _);
            for item in windows.iter() {
                let element = *item as AXUIElementRef;
                let mut wid: u32 = 0;
                if _AXUIElementGetWindow(element, &mut wid) == K_AX_ERROR_SUCCESS
                    && wid == window_id
                {
                    // Un-minimize first — AXRaise alone won't restore a
                    // minimized window. No-op when not minimized.
                    let minimized = CFString::new("AXMinimized");
                    AXUIElementSetAttributeValue(
                        element,
                        minimized.as_concrete_TypeRef(),
                        CFBoolean::false_value().as_CFTypeRef(),
                    );
                    let raise = CFString::new("AXRaise");
                    let raise_err =
                        AXUIElementPerformAction(element, raise.as_concrete_TypeRef());
                    raised = raise_err == K_AX_ERROR_SUCCESS;
                    break;
                }
            }
        }
        if !raised {
            eprintln!(
                "[focus] could not AXRaise window {window_id} of pid {pid} \
                 (falling back to app activation only)"
            );
        }

        // Bring the app to the front.
        let frontmost = CFString::new("AXFrontmost");
        AXUIElementSetAttributeValue(
            app,
            frontmost.as_concrete_TypeRef(),
            CFBoolean::true_value().as_CFTypeRef(),
        );

        CFRelease(app as CFTypeRef);
    }
}
