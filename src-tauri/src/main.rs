#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod capture;
mod event_tap;
mod focus;
mod icons;
mod launch_agent;
mod permissions;
mod switcher_state;
mod window_manager;

use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{RunEvent, WebviewUrl, WebviewWindowBuilder};

/// Decodes the embedded template tray icon (black glyph + alpha; macOS
/// recolors it for light/dark menu bars).
fn tray_icon_image() -> Option<tauri::image::Image<'static>> {
    let bytes: &[u8] = include_bytes!("../icons/tray.png");
    let decoder = png::Decoder::new(bytes);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    Some(tauri::image::Image::new_owned(buf, info.width, info.height))
}

/// Lets the webview report load status / JS errors to the terminal —
/// otherwise frontend failures are invisible.
#[tauri::command]
fn ui_log(msg: String) {
    eprintln!("[ui] {msg}");
}

/// Mouse hover in the overlay moves the selection.
#[tauri::command]
fn ui_select(index: usize) {
    switcher_state::send(switcher_state::Cmd::Select(index));
}

/// Mouse click in the overlay commits the switch.
#[tauri::command]
fn ui_commit(index: usize) {
    switcher_state::send(switcher_state::Cmd::CommitTo(index));
}

fn main() {
    let app = tauri::Builder::default()
        // Must be the first plugin: a second launch (build-dir copy, double
        // LaunchAgent, etc.) exits immediately instead of fighting the
        // running instance over the event tap and TCC identity.
        .plugin(tauri_plugin_single_instance::init(|_app, _args, _cwd| {
            eprintln!("[main] blocked launch of a second instance");
        }))
        .invoke_handler(tauri::generate_handler![ui_log, ui_select, ui_commit])
        .setup(|app| {
            // Menu-bar-only utility: no dock icon, no app switcher entry.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            if permissions::ensure_accessibility() {
                eprintln!("[main] Accessibility permission: granted");
            } else {
                eprintln!(
                    "[main] Accessibility permission: NOT granted — system prompt shown. \
                     Grant it in System Settings > Privacy & Security > Accessibility, \
                     then the event tap will start automatically."
                );
            }

            let screen_recording = permissions::ensure_screen_recording();
            if screen_recording {
                eprintln!("[main] Screen Recording permission: granted");
            } else {
                eprintln!(
                    "[main] Screen Recording permission: NOT granted — window titles \
                     and thumbnails unavailable. Opening System Settings; enable \
                     rust-alt-tab under Screen & System Audio Recording, then \
                     relaunch the app."
                );
                permissions::open_screen_recording_settings();
            }

            let status = MenuItem::with_id(
                app,
                "status",
                "rust-alt-tab — running",
                false, // disabled: informational only
                None::<&str>,
            )?;
            let autostart = CheckMenuItem::with_id(
                app,
                "autostart",
                "Start at Login",
                true,
                launch_agent::is_enabled(),
                None::<&str>,
            )?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(
                app,
                &[
                    &status,
                    &PredefinedMenuItem::separator(app)?,
                    &autostart,
                    &PredefinedMenuItem::separator(app)?,
                    &quit,
                ],
            )?;
            if !screen_recording {
                let grant = MenuItem::with_id(
                    app,
                    "grant-screenrec",
                    "Grant Screen Recording…",
                    true,
                    None::<&str>,
                )?;
                menu.insert(&grant, 1)?;
            }

            let autostart_handle = autostart.clone();
            let mut tray = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("rust-alt-tab — running")
                .on_menu_event(move |app, event| match event.id().as_ref() {
                    "quit" => app.exit(0),
                    "grant-screenrec" => permissions::open_screen_recording_settings(),
                    "autostart" => {
                        let enable = !launch_agent::is_enabled();
                        let result = if enable {
                            launch_agent::enable()
                        } else {
                            launch_agent::disable()
                        };
                        match result {
                            Ok(()) => {
                                let _ = autostart_handle.set_checked(enable);
                            }
                            Err(e) => {
                                eprintln!("[launch_agent] toggle failed: {e}");
                                let _ = autostart_handle.set_checked(launch_agent::is_enabled());
                            }
                        }
                    }
                    _ => {}
                });
            tray = match tray_icon_image() {
                Some(icon) => tray.icon(icon).icon_as_template(true),
                None => match app.default_window_icon() {
                    Some(icon) => tray.icon(icon.clone()),
                    None => tray,
                },
            };
            tray.build(app)?;

            // Overlay window: transparent, borderless, floating, hidden until
            // a switcher session starts. Sized/centered per session.
            let overlay = WebviewWindowBuilder::new(
                app,
                "switcher",
                WebviewUrl::App("index.html".into()),
            )
            .transparent(true)
            .decorations(false)
            .always_on_top(true)
            .visible(false)
            .resizable(false)
            .skip_taskbar(true)
            .focused(false)
            .inner_size(1160.0, 300.0)
            .center()
            .build()?;

            // Raw NSWindow config so the overlay appears over full-screen
            // apps and on every Space (tauri's always_on_top level is below
            // the full-screen backing level).
            #[cfg(target_os = "macos")]
            unsafe {
                use objc::{msg_send, sel, sel_impl};
                let ns_window = overlay.ns_window()? as *mut objc::runtime::Object;
                // NSPopUpMenuWindowLevel — above full-screen app windows.
                let _: () = msg_send![ns_window, setLevel: 101i64];
                // canJoinAllSpaces (1<<0) | stationary (1<<4) | fullScreenAuxiliary (1<<8)
                let behavior: u64 = (1 << 0) | (1 << 4) | (1 << 8);
                let _: () = msg_send![ns_window, setCollectionBehavior: behavior];
            }

            switcher_state::start(app.handle().clone());
            event_tap::spawn();

            if std::env::var("RAT_TEST_OVERLAY").is_ok() {
                switcher_state::debug_show_test(app.handle().clone());
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application");

    app.run(|_app_handle, event| {
        // No windows exist yet; keep the process alive as a background utility.
        if let RunEvent::ExitRequested { code, api, .. } = event {
            if code.is_none() {
                api.prevent_exit();
            }
        }
    });
}
