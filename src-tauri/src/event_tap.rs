use std::ffi::c_void;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::time::Duration;

use core_foundation::base::TCFType;
use core_foundation::runloop::{kCFRunLoopCommonModes, CFRunLoop};
use core_graphics::event::{
    CGEventFlags, CGEventTap, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement,
    CGEventType, EventField,
};

use crate::permissions;
use crate::switcher_state::{self, Cmd, SESSION_ACTIVE};

const KEYCODE_TAB: i64 = 48;
const KEYCODE_BACKTICK: i64 = 50; // ANSI keyboards
const KEYCODE_BACKTICK_ISO: i64 = 10; // ISO keyboards (key left of 1 / above Tab)
const KEYCODE_ESCAPE: i64 = 53;
const KEYCODE_LEFT: i64 = 123;
const KEYCODE_RIGHT: i64 = 124;

// The tap's mach port, stored so the callback can re-enable the tap if the
// OS disables it (e.g. after a callback timeout).
static TAP_PORT: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventTapEnable(tap: *mut c_void, enable: bool);
}

fn reenable_tap() {
    let port = TAP_PORT.load(Ordering::SeqCst);
    if !port.is_null() {
        unsafe { CGEventTapEnable(port, true) };
    }
}

/// Spawns a background thread that installs a CGEventTap intercepting
/// Cmd+Tab and Cmd+` before the system switcher sees them.
///
/// The tap is an *active* (filtering) tap: matched events are neutralized by
/// rewriting them to `Null`, which prevents the default macOS app switcher
/// from appearing. Creating an active tap on key events requires
/// Accessibility permission; we poll until it is granted.
pub fn spawn() {
    std::thread::Builder::new()
        .name("event-tap".into())
        .spawn(run)
        .expect("failed to spawn event tap thread");
}

fn run() {
    while !permissions::is_accessibility_trusted() {
        eprintln!("[event_tap] waiting for Accessibility permission...");
        std::thread::sleep(Duration::from_secs(3));
    }

    let tap = CGEventTap::new(
        CGEventTapLocation::Session,
        CGEventTapPlacement::HeadInsertEventTap,
        CGEventTapOptions::Default,
        vec![
            CGEventType::KeyDown,
            CGEventType::KeyUp,
            CGEventType::FlagsChanged,
        ],
        |_proxy, event_type, event| {
            match event_type {
                CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput => {
                    eprintln!("[event_tap] tap disabled by OS ({:?}), re-enabling", event_type);
                    reenable_tap();
                }
                CGEventType::KeyDown | CGEventType::KeyUp => {
                    let keycode =
                        event.get_integer_value_field(EventField::KEYBOARD_EVENT_KEYCODE);
                    let flags = event.get_flags();
                    let cmd_held = flags.contains(CGEventFlags::CGEventFlagCommand);

                    let is_backtick =
                        keycode == KEYCODE_BACKTICK || keycode == KEYCODE_BACKTICK_ISO;
                    if cmd_held && (keycode == KEYCODE_TAB || is_backtick) {
                        if let CGEventType::KeyDown = event_type {
                            let backwards = flags.contains(CGEventFlags::CGEventFlagShift);
                            if is_backtick {
                                eprintln!("[event_tap] Cmd+` pressed (keycode {keycode})");
                            }
                            switcher_state::send(Cmd::Cycle {
                                backwards,
                                // Cmd+` = cycle within the frontmost app only.
                                same_app: is_backtick,
                            });
                        }
                        // Rewriting the event to Null consumes it: the system
                        // switcher never sees the keystroke. (The core-graphics
                        // wrapper always returns the event object to the OS, so
                        // this is how suppression is done.)
                        event.set_type(CGEventType::Null);
                    } else if keycode == KEYCODE_ESCAPE
                        && SESSION_ACTIVE.load(std::sync::atomic::Ordering::SeqCst)
                    {
                        if let CGEventType::KeyDown = event_type {
                            switcher_state::send(Cmd::Cancel);
                        }
                        event.set_type(CGEventType::Null);
                    } else if (keycode == KEYCODE_LEFT || keycode == KEYCODE_RIGHT)
                        && SESSION_ACTIVE.load(std::sync::atomic::Ordering::SeqCst)
                    {
                        // Arrow navigation while the switcher is open.
                        if let CGEventType::KeyDown = event_type {
                            switcher_state::send(Cmd::Cycle {
                                backwards: keycode == KEYCODE_LEFT,
                                same_app: false, // ignored: session already started
                            });
                        }
                        event.set_type(CGEventType::Null);
                    }
                }
                CGEventType::FlagsChanged => {
                    // Cmd released while a session is active => commit the switch.
                    if SESSION_ACTIVE.load(std::sync::atomic::Ordering::SeqCst)
                        && !event
                            .get_flags()
                            .contains(CGEventFlags::CGEventFlagCommand)
                    {
                        switcher_state::send(Cmd::Commit);
                    }
                }
                _ => {}
            }
            None
        },
    )
    .expect(
        "failed to create CGEventTap — Accessibility permission missing or revoked?",
    );

    TAP_PORT.store(
        tap.mach_port.as_concrete_TypeRef() as *mut c_void,
        Ordering::SeqCst,
    );

    let source = tap
        .mach_port
        .create_runloop_source(0)
        .expect("failed to create run loop source for event tap");
    let run_loop = CFRunLoop::get_current();
    unsafe {
        run_loop.add_source(&source, kCFRunLoopCommonModes);
    }
    tap.enable();

    eprintln!("[event_tap] installed — Cmd+Tab and Cmd+` are now intercepted");
    CFRunLoop::run_current();
}
