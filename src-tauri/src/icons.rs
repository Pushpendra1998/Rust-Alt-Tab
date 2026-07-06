use std::ffi::c_void;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use core_foundation::base::{CFRetain, CFTypeRef};
use core_graphics::image::CGImage;
use foreign_types::ForeignType;
use objc::runtime::Object;
use objc::{class, msg_send, sel, sel_impl};

use crate::capture;

type Id = *mut Object;

#[repr(C)]
struct NSRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// App icon for a PID as a PNG data URL (128px), via
/// NSRunningApplication.icon. None if the process has no icon.
pub fn app_icon_data_url(pid: i32) -> Option<String> {
    let (_, _, png) = unsafe { icon_png(pid) }?;
    Some(format!("data:image/png;base64,{}", BASE64.encode(&png)))
}

unsafe fn icon_png(pid: i32) -> Option<(usize, usize, Vec<u8>)> {
    objc::rc::autoreleasepool(|| {
        let app: Id = msg_send![
            class!(NSRunningApplication),
            runningApplicationWithProcessIdentifier: pid
        ];
        if app.is_null() {
            return None;
        }
        let icon: Id = msg_send![app, icon];
        if icon.is_null() {
            return None;
        }
        let mut rect = NSRect { x: 0.0, y: 0.0, w: 128.0, h: 128.0 };
        let nil: Id = std::ptr::null_mut();
        // Returns an autoreleased (get-rule) CGImageRef — retain before
        // wrapping in the owning CGImage type.
        let cg_ref: *const c_void =
            msg_send![icon, CGImageForProposedRect: &mut rect context: nil hints: nil];
        if cg_ref.is_null() {
            return None;
        }
        CFRetain(cg_ref as CFTypeRef);
        let image = CGImage::from_ptr(cg_ref as *mut _);
        capture::cgimage_to_png(&image, 128)
    })
}
