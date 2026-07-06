use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::OnceLock;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde::Serialize;
use tauri::{AppHandle, Emitter, LogicalSize, Manager};

use crate::{capture, focus, icons, window_manager};

/// App icons rarely change — cache per PID for the process lifetime.
type IconCache = HashMap<i32, Option<String>>;

/// Read by the event tap callback to decide whether Escape / Cmd-release
/// belong to an active switcher session.
pub static SESSION_ACTIVE: AtomicBool = AtomicBool::new(false);

static CMD_TX: OnceLock<Sender<Cmd>> = OnceLock::new();

pub enum Cmd {
    /// Cmd+Tab (or Cmd+Shift+Tab) pressed: start a session or move selection.
    /// `same_app` (Cmd+`) restricts the session to the frontmost app's windows.
    Cycle { backwards: bool, same_app: bool },
    /// Cmd released: switch to the selected window.
    Commit,
    /// Escape pressed: close without switching.
    Cancel,
    /// Mouse hover in the overlay: move selection.
    Select(usize),
    /// Mouse click in the overlay: switch to that window immediately.
    CommitTo(usize),
}

/// Called from the event tap callback — must stay cheap, so it only pushes
/// onto a channel.
pub fn send(cmd: Cmd) {
    if let Some(tx) = CMD_TX.get() {
        let _ = tx.send(cmd);
    }
}

struct Session {
    windows: Vec<window_manager::WindowInfo>,
    selected: usize,
}

/// Moves `id` to the front of the MRU list.
fn mru_bump(mru: &mut Vec<u32>, id: u32) {
    mru.retain(|x| *x != id);
    mru.insert(0, id);
}

/// Reorders windows by our MRU history; windows never seen keep their
/// z-order after the known ones. Needed because macOS raises *all* of an
/// app's windows when it activates, so CG z-order clusters app windows
/// together instead of reflecting true per-window recency.
fn mru_order(
    windows: Vec<window_manager::WindowInfo>,
    mru: &[u32],
) -> Vec<window_manager::WindowInfo> {
    let mut rest = windows;
    let mut ordered = Vec::with_capacity(rest.len());
    for id in mru {
        if let Some(pos) = rest.iter().position(|w| w.window_id == *id) {
            ordered.push(rest.remove(pos));
        }
    }
    ordered.extend(rest);
    ordered
}

#[derive(Serialize, Clone)]
struct WindowPayload {
    id: u32,
    pid: i32,
    app_name: String,
    title: String,
    icon: Option<String>,
    on_screen: bool,
}

#[derive(Serialize, Clone)]
struct ShowPayload {
    windows: Vec<WindowPayload>,
    selected: usize,
}

#[derive(Serialize, Clone)]
struct ThumbPayload {
    id: u32,
    data_url: String,
}

/// Spawns the controller thread that owns switcher state and drives the
/// overlay window.
pub fn start(app: AppHandle) {
    let (tx, rx) = mpsc::channel::<Cmd>();
    CMD_TX.set(tx).unwrap_or_else(|_| panic!("controller started twice"));

    std::thread::Builder::new()
        .name("switcher-controller".into())
        .spawn(move || {
            let mut session: Option<Session> = None;
            let mut icon_cache: IconCache = HashMap::new();
            // Window ids, most recently used first. Updated on every commit
            // and from the frontmost window at session start (catches
            // switches made outside this app, e.g. clicking a window).
            let mut mru: Vec<u32> = Vec::new();
            for cmd in rx {
                match cmd {
                    Cmd::Cycle { backwards, same_app } => match session.as_mut() {
                        None => {
                            let mut windows = window_manager::list_windows();
                            // The truly focused window is first in z-order —
                            // record it so external switches count in MRU.
                            if let Some(front) = windows.first() {
                                mru_bump(&mut mru, front.window_id);
                            }
                            mru.retain(|id| windows.iter().any(|w| w.window_id == *id));
                            if same_app {
                                // NSWorkspace knows the focused app; fall back
                                // to the frontmost window's owner.
                                let Some(front_pid) = window_manager::frontmost_pid()
                                    .or_else(|| windows.first().map(|w| w.pid))
                                else {
                                    eprintln!("[switcher] Cmd+`: no frontmost app");
                                    continue;
                                };
                                windows.retain(|w| w.pid == front_pid);
                                eprintln!(
                                    "[switcher] Cmd+`: frontmost app {} (pid {}), {} window(s)",
                                    windows.first().map(|w| w.app_name.as_str()).unwrap_or("?"),
                                    front_pid,
                                    windows.len()
                                );
                                if windows.len() < 2 {
                                    // nothing to cycle to, like native Cmd+`
                                    continue;
                                }
                            }
                            if windows.is_empty() {
                                continue;
                            }
                            let windows = mru_order(windows, &mru);

                            // Start on the *next* window (index 1) like the
                            // native switcher — index 0 is already focused;
                            // Shift+Tab starts from the end.
                            let selected = if windows.len() > 1 {
                                if backwards { windows.len() - 1 } else { 1 }
                            } else {
                                0
                            };
                            SESSION_ACTIVE.store(true, Ordering::SeqCst);
                            show_overlay(&app, &windows, selected, &mut icon_cache);
                            spawn_thumb_capture(app.clone(), windows.clone());
                            session = Some(Session { windows, selected });
                        }
                        Some(s) => {
                            let len = s.windows.len();
                            s.selected = if backwards {
                                (s.selected + len - 1) % len
                            } else {
                                (s.selected + 1) % len
                            };
                            let _ = app.emit("switcher-select", s.selected);
                        }
                    },
                    Cmd::Commit => {
                        if let Some(s) = session.take() {
                            let selected = s.selected;
                            commit_session(&app, &mut mru, s, selected);
                        }
                    }
                    Cmd::CommitTo(index) => {
                        if session.as_ref().map_or(false, |s| index < s.windows.len()) {
                            let s = session.take().unwrap();
                            commit_session(&app, &mut mru, s, index);
                        }
                    }
                    Cmd::Select(index) => {
                        if let Some(s) = session.as_mut() {
                            if index < s.windows.len() && index != s.selected {
                                s.selected = index;
                                let _ = app.emit("switcher-select", index);
                            }
                        }
                    }
                    Cmd::Cancel => {
                        if session.take().is_some() {
                            SESSION_ACTIVE.store(false, Ordering::SeqCst);
                            hide_overlay(&app);
                        }
                    }
                }
            }
        })
        .expect("failed to spawn switcher controller");
}

fn commit_session(app: &AppHandle, mru: &mut Vec<u32>, session: Session, index: usize) {
    SESSION_ACTIVE.store(false, Ordering::SeqCst);
    hide_overlay(app);
    let w = &session.windows[index];
    mru_bump(mru, w.window_id);
    eprintln!(
        "[switcher] switching to {} — {}",
        w.app_name,
        w.title.as_deref().unwrap_or("(untitled)")
    );
    focus::focus_window(w.pid, w.window_id);
}

fn show_overlay(
    app: &AppHandle,
    windows: &[window_manager::WindowInfo],
    selected: usize,
    icon_cache: &mut IconCache,
) {
    let payload = ShowPayload {
        windows: windows
            .iter()
            .map(|w| WindowPayload {
                id: w.window_id,
                pid: w.pid,
                app_name: w.app_name.clone(),
                title: w.title.clone().unwrap_or_default(),
                icon: icon_cache
                    .entry(w.pid)
                    .or_insert_with(|| icons::app_icon_data_url(w.pid))
                    .clone(),
                on_screen: w.on_screen,
            })
            .collect(),
        selected,
    };

    let Some(win) = app.get_webview_window("switcher") else {
        eprintln!("[switcher] overlay window missing");
        return;
    };
    let width = (windows.len() as f64 * 184.0 + 44.0).clamp(300.0, 1500.0);
    let height = 300.0;
    let _ = app.emit("switcher-show", payload);
    // NSWindow operations must happen on the main thread.
    let app2 = app.clone();
    let res = app.run_on_main_thread(move || {
        if let Err(e) = win.set_size(LogicalSize::new(width, height)) {
            eprintln!("[switcher] set_size failed: {e}");
        }
        // Center manually from the monitor geometry — win.center() can use
        // the pre-resize frame and land off-center.
        match win.primary_monitor() {
            Ok(Some(monitor)) => {
                let scale = monitor.scale_factor();
                let msize = monitor.size().to_logical::<f64>(scale);
                let mpos = monitor.position().to_logical::<f64>(scale);
                let x = mpos.x + (msize.width - width) / 2.0;
                let y = mpos.y + (msize.height - height) / 2.0;
                let _ = win.set_position(tauri::LogicalPosition::new(x, y));
            }
            _ => {
                let _ = win.center();
            }
        }
        if let Err(e) = win.show() {
            eprintln!("[switcher] show failed: {e}");
        }
        // Focus so the webview receives mouse clicks on first click
        // (unfocused windows swallow the first click to activate).
        let _ = win.set_focus();
        let _ = app2; // keep handle alive in closure
    });
    if let Err(e) = res {
        eprintln!("[switcher] run_on_main_thread failed: {e}");
    }
}

fn hide_overlay(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("switcher") {
        let res = app.run_on_main_thread(move || {
            let _ = win.hide();
        });
        if let Err(e) = res {
            eprintln!("[switcher] run_on_main_thread (hide) failed: {e}");
        }
    }
}

/// Manual overlay test: RAT_TEST_OVERLAY=1 shows the panel with fake data
/// 2s after launch, hides it 5s later. Lets us verify webview rendering
/// without pressing Cmd+Tab.
pub fn debug_show_test(app: AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(2));
        let fake: Vec<window_manager::WindowInfo> = (0..3)
            .map(|i| window_manager::WindowInfo {
                window_id: i,
                pid: if i < 2 { 100 } else { 200 }, // two groups

                app_name: format!("Test App {i}"),
                title: Some(format!("Test window {i}")),
                bounds: window_manager::Bounds { x: 0.0, y: 0.0, width: 800.0, height: 600.0 },
                on_screen: i != 2, // last one renders as off-screen/minimized
            })
            .collect();
        eprintln!("[switcher] TEST: showing overlay with fake windows");
        show_overlay(&app, &fake, 1, &mut HashMap::new());
        std::thread::sleep(std::time::Duration::from_secs(5));
        eprintln!("[switcher] TEST: hiding overlay");
        hide_overlay(&app);
    });
}

/// Captures thumbnails off-thread and streams them to the webview one by
/// one, so the overlay appears instantly and images fill in (~30-40ms each).
fn spawn_thumb_capture(app: AppHandle, windows: Vec<window_manager::WindowInfo>) {
    std::thread::spawn(move || {
        for w in windows {
            if !SESSION_ACTIVE.load(Ordering::SeqCst) {
                break; // session ended, stop wasting capture time
            }
            if let Some((_, _, png)) = capture::capture_thumbnail_png(w.window_id) {
                let payload = ThumbPayload {
                    id: w.window_id,
                    data_url: format!("data:image/png;base64,{}", BASE64.encode(&png)),
                };
                let _ = app.emit("switcher-thumb", payload);
            }
        }
    });
}
