use std::fs;
use std::path::Path;
use std::time::Instant;

use core_graphics::base::kCGImageAlphaPremultipliedLast;
use core_graphics::color_space::CGColorSpace;
use core_graphics::context::CGContext;
use core_graphics::geometry::{CGPoint, CGRect, CGSize};
use core_graphics::image::CGImage;
use core_graphics::window::{
    create_image, kCGWindowImageBoundsIgnoreFraming, kCGWindowImageNominalResolution,
    kCGWindowListOptionIncludingWindow,
};

use crate::window_manager;

/// Max thumbnail width in pixels; height scales proportionally.
const THUMB_MAX_WIDTH: usize = 480;

/// Captures a single window's pixels via CGWindowListCreateImage.
/// Requires Screen Recording permission; returns None without it.
/// (Deprecated API — good enough to start; swap to ScreenCaptureKit later
/// for live/repeated capture efficiency.)
pub fn capture_window(window_id: u32) -> Option<CGImage> {
    // CGRectNull (inf origin, zero size) => capture the window's own bounds.
    let null_rect = CGRect::new(
        &CGPoint::new(f64::INFINITY, f64::INFINITY),
        &CGSize::new(0.0, 0.0),
    );
    create_image(
        null_rect,
        kCGWindowListOptionIncludingWindow,
        window_id,
        kCGWindowImageBoundsIgnoreFraming | kCGWindowImageNominalResolution,
    )
}

/// Captures a window, downscales to THUMB_MAX_WIDTH, returns
/// (width, height, png_bytes). None on failure (bad window id or
/// permission missing).
pub fn capture_thumbnail_png(window_id: u32) -> Option<(usize, usize, Vec<u8>)> {
    let image = capture_window(window_id)?;
    cgimage_to_png(&image, THUMB_MAX_WIDTH)
}

/// Renders any CGImage into an RGBA bitmap scaled to fit `max_width`
/// (CGContext handles format conversion + high-quality interpolation),
/// then encodes PNG. Shared by window thumbnails and app icons.
pub fn cgimage_to_png(image: &CGImage, max_width: usize) -> Option<(usize, usize, Vec<u8>)> {
    let src_w = image.width() as usize;
    let src_h = image.height() as usize;
    if src_w == 0 || src_h == 0 {
        return None;
    }
    let (w, h) = if src_w > max_width {
        (max_width, ((src_h * max_width + src_w / 2) / src_w).max(1))
    } else {
        (src_w, src_h)
    };

    let mut buf = vec![0u8; w * h * 4];
    {
        let color_space = CGColorSpace::create_device_rgb();
        let ctx = CGContext::create_bitmap_context(
            Some(buf.as_mut_ptr() as *mut _),
            w,
            h,
            8,
            w * 4,
            &color_space,
            kCGImageAlphaPremultipliedLast, // RGBA byte order
        );
        ctx.draw_image(
            CGRect::new(&CGPoint::new(0.0, 0.0), &CGSize::new(w as f64, h as f64)),
            image,
        );
    }

    let mut png_data = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_data, w as u32, h as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&buf).ok()?;
    }
    Some((w, h, png_data))
}

/// Milestone 4 smoke test: capture every listed window to
/// /tmp/rust-alt-tab-thumbs/ and log timings. Run off the tap thread.
#[allow(dead_code)]
pub fn capture_all_to_disk() {
    let out_dir = Path::new("/tmp/rust-alt-tab-thumbs");
    let _ = fs::create_dir_all(out_dir);

    let windows = window_manager::list_windows();
    let start = Instant::now();
    let mut ok = 0;
    for w in &windows {
        match capture_thumbnail_png(w.window_id) {
            Some((tw, th, png)) => {
                let safe: String = w
                    .app_name
                    .chars()
                    .map(|c| if c.is_alphanumeric() { c } else { '_' })
                    .collect();
                let path = out_dir.join(format!("{}-{}.png", safe, w.window_id));
                match fs::write(&path, &png) {
                    Ok(()) => {
                        ok += 1;
                        eprintln!(
                            "[capture] {} {}x{} -> {}",
                            w.app_name,
                            tw,
                            th,
                            path.display()
                        );
                    }
                    Err(e) => eprintln!("[capture] write failed for {}: {}", w.app_name, e),
                }
            }
            None => eprintln!(
                "[capture] FAILED for {} (id={}) — Screen Recording permission missing?",
                w.app_name, w.window_id
            ),
        }
    }
    eprintln!(
        "[capture] {}/{} windows captured in {:.0?}",
        ok,
        windows.len(),
        start.elapsed()
    );
}
