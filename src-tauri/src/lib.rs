//! Native shell for the Wiktionary Daily widget.
//!
//! The page owns all the data (words, history, saved words, settings). This file owns the
//! menus and the window. They talk in two directions:
//!   page -> here: the `sync_state` command, sent whenever something the menus show changes;
//!   here -> page: a "menu" event whose payload is an action such as "new-word" or "size:large".

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use serde::Deserialize;
use tauri::{
    menu::{
        AboutMetadata, CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem,
        Submenu,
    },
    tray::TrayIconBuilder,
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, Position, Size, Wry,
};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_window_state::StateFlags;

const BASE_WIDTH: f64 = 500.0;
const BASE_HEIGHT: f64 = 275.0;
const INTERVALS: [(u64, &str); 7] = [
    (30_000, "30 Seconds"),
    (60_000, "1 Minute"),
    (120_000, "2 Minutes"),
    (300_000, "5 Minutes"),
    (900_000, "15 Minutes"),
    (3_600_000, "1 Hour"),
    (0, "Never"),
];
const SIZES: [(&str, &str, f64); 3] = [
    ("small", "Small", 0.8),
    ("medium", "Medium", 1.0),
    ("large", "Large", 1.25),
];

/// Everything the menus need to update after the page tells us something changed.
struct Ui {
    autostart: Vec<CheckMenuItem<Wry>>,
    toggle_widget: Vec<MenuItem<Wry>>,
    pause: MenuItem<Wry>,
    intervals: Vec<(u64, CheckMenuItem<Wry>)>,
    sizes: Vec<(&'static str, CheckMenuItem<Wry>)>,
    keep_top: CheckMenuItem<Wry>,
    lock: CheckMenuItem<Wry>,
    save: CheckMenuItem<Wry>,
    prev: MenuItem<Wry>,
    next: MenuItem<Wry>,
    recent: Submenu<Wry>,
    saved: Submenu<Wry>,
    paused: AtomicBool,
    /// (size name, keep on top) last applied to the window.
    applied: Mutex<Option<(String, bool)>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncState {
    has_word: bool,
    saved: bool,
    can_back: bool,
    can_next: bool,
    recent: Vec<String>,
    saved_list: Vec<String>,
    paused: bool,
    interval: u64,
    size: String,
    keep_top: bool,
    lock: bool,
}

// ---------------------------------------------------------------------------------------
// Building the menus
// ---------------------------------------------------------------------------------------

fn item(app: &AppHandle, id: &str, text: &str, accel: Option<&str>) -> tauri::Result<MenuItem<Wry>> {
    MenuItem::with_id(app, id, text, true, accel)
}

fn check(
    app: &AppHandle,
    id: &str,
    text: &str,
    checked: bool,
    accel: Option<&str>,
) -> tauri::Result<CheckMenuItem<Wry>> {
    CheckMenuItem::with_id(app, id, text, true, checked, accel)
}

fn sep(app: &AppHandle) -> tauri::Result<PredefinedMenuItem<Wry>> {
    PredefinedMenuItem::separator(app)
}

/// Menu text where "&" would otherwise be read as a keyboard-shortcut marker (Windows).
fn label(word: &str) -> String {
    let mut s: String = word.chars().take(40).collect();
    if word.chars().count() > 40 {
        s.push('…');
    }
    s.replace('&', "&&")
}

/// Replace the contents of a submenu with one item per name: "<prefix>:<index>".
fn fill(app: &AppHandle, submenu: &Submenu<Wry>, prefix: &str, names: &[String], empty: &str) {
    if let Ok(existing) = submenu.items() {
        for old in existing {
            let _ = submenu.remove(&old);
        }
    }
    if names.is_empty() {
        if let Ok(none) = MenuItem::with_id(app, format!("{prefix}-none"), empty, false, None::<&str>) {
            let _ = submenu.append(&none);
        }
        return;
    }
    for (i, name) in names.iter().enumerate() {
        if let Ok(it) = MenuItem::with_id(app, format!("{prefix}:{i}"), label(name), true, None::<&str>) {
            let _ = submenu.append(&it);
        }
    }
}

fn build_ui(app: &AppHandle) -> tauri::Result<(Menu<Wry>, Ui)> {
    let mac = cfg!(target_os = "macos");
    let autostart_on = app.autolaunch().is_enabled().unwrap_or(false);

    // ---- Word ----
    let new_word = item(app, "new-word", "New Word", Some("CmdOrCtrl+R"))?;
    let prev = item(app, "prev-word", "Previous Word", Some("CmdOrCtrl+["))?;
    prev.set_enabled(false)?;
    let next = item(app, "next-word", "Next Word", Some("CmdOrCtrl+]"))?;
    next.set_enabled(false)?;
    let see = item(app, "see-word", "See Word on Wiktionary", Some("CmdOrCtrl+O"))?;
    let pause = item(app, "pause", "Pause Word Changes", None)?;

    let mut intervals = Vec::new();
    for (ms, text) in INTERVALS {
        intervals.push((ms, check(app, &format!("interval:{ms}"), text, ms == 120_000, None)?));
    }
    let interval_refs: Vec<&dyn IsMenuItem<Wry>> =
        intervals.iter().map(|(_, i)| i as &dyn IsMenuItem<Wry>).collect();
    let every = Submenu::with_items(app, "Change Word Every", true, &interval_refs)?;

    let recent = Submenu::new(app, "Recent Words", true)?;
    fill(app, &recent, "recent", &[], "No other words yet");

    let save = check(app, "save-toggle", "Save Word", false, Some("CmdOrCtrl+S"))?;
    save.set_enabled(false)?;
    let saved = Submenu::new(app, "Saved Words", true)?;
    fill(app, &saved, "saved", &[], "No saved words yet");
    let clear_saved = item(app, "clear-saved", "Clear Saved Words…", None)?;
    let copy_saved = item(app, "copy-saved", "Copy Saved Words", None)?;

    let word_menu = Submenu::with_items(
        app,
        "Word",
        true,
        &[
            &new_word, &prev, &next, &see,
            &sep(app)?,
            &pause, &every,
            &sep(app)?,
            &recent,
            &sep(app)?,
            &save, &saved, &clear_saved, &copy_saved,
        ],
    )?;

    // ---- Copy (not called "Edit": macOS adds Dictation / Emoji / AutoFill to that name) ----
    let copy_menu = Submenu::with_items(
        app,
        "Copy",
        true,
        &[
            &item(app, "copy-word", "Copy Word", Some("CmdOrCtrl+C"))?,
            &item(app, "copy-word-def", "Copy Word and Definitions", Some("CmdOrCtrl+Alt+C"))?,
            &item(app, "copy-link", "Copy Wiktionary Link", Some("CmdOrCtrl+Shift+C"))?,
        ],
    )?;

    // ---- View ----
    let mut sizes = Vec::new();
    for (name, text, _) in SIZES {
        sizes.push((name, check(app, &format!("size:{name}"), text, name == "medium", None)?));
    }
    let size_refs: Vec<&dyn IsMenuItem<Wry>> =
        sizes.iter().map(|(_, i)| i as &dyn IsMenuItem<Wry>).collect();
    let size_menu = Submenu::with_items(app, "Size", true, &size_refs)?;
    let keep_top = check(app, "keep-top", "Keep on Top", false, None)?;
    let lock = check(app, "lock", "Lock Position", false, None)?;
    let view_menu = Submenu::with_items(
        app,
        "View",
        true,
        &[
            &size_menu,
            &sep(app)?,
            &keep_top, &lock,
            &sep(app)?,
            &item(app, "reset-pos", "Reset Position", None)?,
        ],
    )?;

    // ---- Help ----
    let help_menu = Submenu::with_items(
        app,
        "Help",
        true,
        &[
            &item(app, "help:report", "Report a Problem…", None)?,
            &sep(app)?,
            &item(app, "help:wiktionary", "Wiktionary", None)?,
            &item(app, "help:wotd", "Wiktionary Word of the Day", None)?,
            &item(app, "help:license", "License (CC BY-SA 4.0)", None)?,
        ],
    )?;

    let toggle = item(app, "toggle-widget", "Hide Widget", if mac { Some("CmdOrCtrl+W") } else { None })?;
    let autostart = check(app, "autostart", "Launch at Login", autostart_on, None)?;

    let menu = if mac {
        // Wiktionary Daily (app menu) | Word | Copy | View | Window | Help
        let about = PredefinedMenuItem::about(
            app,
            Some("About Wiktionary Daily"),
            Some(AboutMetadata {
                name: Some("Wiktionary Daily".into()),
                version: Some(app.package_info().version.to_string()),
                copyright: Some("Text from Wiktionary, CC BY-SA 4.0".into()),
                website: Some("https://en.wiktionary.org/".into()),
                website_label: Some("Wiktionary".into()),
                ..Default::default()
            }),
        )?;
        let app_menu = Submenu::with_items(
            app,
            "Wiktionary Daily",
            true,
            &[
                &about,
                &sep(app)?,
                &autostart,
                &sep(app)?,
                &PredefinedMenuItem::hide(app, Some("Hide Wiktionary Daily"))?,
                &PredefinedMenuItem::quit(app, Some("Quit Wiktionary Daily"))?,
            ],
        )?;
        let window_menu = Submenu::with_items(app, "Window", true, &[&toggle])?;
        #[cfg(target_os = "macos")]
        help_menu.set_as_help_menu_for_nsapp()?;
        Menu::with_items(app, &[&app_menu, &word_menu, &copy_menu, &view_menu, &window_menu, &help_menu])?
    } else {
        // No menu bar on Windows (the window has no title bar), so this whole menu lives
        // on the tray icon.
        let quit = item(app, "quit", "Quit Wiktionary Daily", None)?;
        Menu::with_items(
            app,
            &[
                &word_menu, &copy_menu, &view_menu,
                &sep(app)?,
                &toggle, &autostart,
                &sep(app)?,
                &help_menu,
                &sep(app)?,
                &quit,
            ],
        )?
    };

    let ui = Ui {
        autostart: vec![autostart],
        toggle_widget: vec![toggle],
        pause,
        intervals,
        sizes,
        keep_top,
        lock,
        save,
        prev,
        next,
        recent,
        saved,
        paused: AtomicBool::new(false),
        applied: Mutex::new(None),
    };
    Ok((menu, ui))
}

// ---------------------------------------------------------------------------------------
// Window helpers
// ---------------------------------------------------------------------------------------

fn scale_of(size: &str) -> f64 {
    SIZES.iter().find(|(n, _, _)| *n == size).map(|(_, _, s)| *s).unwrap_or(1.0)
}

fn apply_window(app: &AppHandle, ui: &Ui, size: &str, keep_top: bool) {
    let mut applied = ui.applied.lock().unwrap();
    let wanted = (size.to_string(), keep_top);
    if applied.as_ref() == Some(&wanted) {
        return;
    }
    if let Some(win) = app.get_webview_window("main") {
        let s = scale_of(size);
        let _ = win.set_size(Size::Logical(LogicalSize::new(BASE_WIDTH * s, BASE_HEIGHT * s)));
        if keep_top {
            let _ = win.set_always_on_bottom(false);
            let _ = win.set_always_on_top(true);
        } else {
            let _ = win.set_always_on_top(false);
            let _ = win.set_always_on_bottom(true);
        }
    }
    *applied = Some(wanted);
}

fn reset_position(app: &AppHandle) {
    let Some(win) = app.get_webview_window("main") else { return };
    let Ok(Some(monitor)) = win.current_monitor() else { return };
    let Ok(size) = win.outer_size() else { return };
    let margin = (28.0 * monitor.scale_factor()) as i32;
    let area = monitor.work_area();
    let x = area.position.x + area.size.width as i32 - size.width as i32 - margin;
    let y = area.position.y + margin;
    let _ = win.set_position(Position::Physical(PhysicalPosition::new(x, y)));
}

fn toggle_widget(app: &AppHandle, ui: &Ui) {
    let Some(win) = app.get_webview_window("main") else { return };
    let was_visible = win.is_visible().unwrap_or(true);
    if was_visible {
        let _ = win.hide();
    } else {
        let _ = win.show();
    }
    let text = if was_visible { "Show Widget" } else { "Hide Widget" };
    for it in &ui.toggle_widget {
        let _ = it.set_text(text);
    }
}

// ---------------------------------------------------------------------------------------
// Events and commands
// ---------------------------------------------------------------------------------------

fn on_menu(app: &AppHandle, event: MenuEvent) {
    let id: &str = event.id().as_ref();
    let ui = app.state::<Ui>();
    match id {
        "quit" => app.exit(0),
        "autostart" => {
            let launcher = app.autolaunch();
            let was_on = launcher.is_enabled().unwrap_or(false);
            let _ = if was_on { launcher.disable() } else { launcher.enable() };
            let now_on = launcher.is_enabled().unwrap_or(false);
            for it in &ui.autostart {
                let _ = it.set_checked(now_on);
            }
        }
        "toggle-widget" => toggle_widget(app, &ui),
        "reset-pos" => reset_position(app),
        "pause" => {
            let now_paused = !ui.paused.fetch_xor(true, Ordering::SeqCst);
            let _ = ui.pause.set_text(if now_paused { "Resume Word Changes" } else { "Pause Word Changes" });
            let _ = app.emit("menu", if now_paused { "pause:on" } else { "pause:off" });
        }
        "keep-top" => {
            let on = ui.keep_top.is_checked().unwrap_or(false);
            let size = ui.applied.lock().unwrap().as_ref().map(|a| a.0.clone()).unwrap_or_else(|| "medium".into());
            apply_window(app, &ui, &size, on);
            let _ = app.emit("menu", if on { "keep-top:on" } else { "keep-top:off" });
        }
        "lock" => {
            let on = ui.lock.is_checked().unwrap_or(false);
            let _ = app.emit("menu", if on { "lock:on" } else { "lock:off" });
        }
        _ if id.starts_with("size:") => {
            let name = &id["size:".len()..];
            for (n, it) in &ui.sizes {
                let _ = it.set_checked(*n == name);
            }
            let keep = ui.keep_top.is_checked().unwrap_or(false);
            apply_window(app, &ui, name, keep);
            let _ = app.emit("menu", id);
        }
        _ if id.starts_with("interval:") => {
            for (ms, it) in &ui.intervals {
                let _ = it.set_checked(format!("interval:{ms}") == id);
            }
            let _ = app.emit("menu", id);
        }
        // Everything else (new-word, see-word, copy-*, save-toggle, recent:N, help:* ...)
        // is the page's job.
        _ => {
            let _ = app.emit("menu", id);
        }
    }
}

#[tauri::command]
fn sync_state(app: AppHandle, ui: tauri::State<'_, Ui>, state: SyncState) {
    let _ = ui.save.set_checked(state.saved);
    let _ = ui.save.set_enabled(state.has_word);
    let _ = ui.prev.set_enabled(state.can_back);
    let _ = ui.next.set_enabled(state.can_next);

    ui.paused.store(state.paused, Ordering::SeqCst);
    let _ = ui.pause.set_text(if state.paused { "Resume Word Changes" } else { "Pause Word Changes" });
    for (ms, it) in &ui.intervals {
        let _ = it.set_checked(*ms == state.interval);
    }
    for (name, it) in &ui.sizes {
        let _ = it.set_checked(*name == state.size);
    }
    let _ = ui.keep_top.set_checked(state.keep_top);
    let _ = ui.lock.set_checked(state.lock);

    fill(&app, &ui.recent, "recent", &state.recent, "No other words yet");
    fill(&app, &ui.saved, "saved", &state.saved_list, "No saved words yet");
    apply_window(&app, &ui, &state.size, state.keep_top);
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        // Remembers where you put the widget. Not its size: the Size menu controls that.
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(StateFlags::POSITION)
                .build(),
        )
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, None))
        .invoke_handler(tauri::generate_handler![sync_state])
        // One handler for every menu (menu bar and tray alike).
        .on_menu_event(on_menu)
        .setup(|app| {
            // Launch at login is on by default the first time the app runs.
            let marker = app.path().app_config_dir()?.join(".first-run-done");
            if !marker.exists() {
                let _ = app.autolaunch().enable();
                if let Some(dir) = marker.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(&marker, "");
            }

            let handle = app.handle().clone();
            let (menu, mut ui) = build_ui(&handle)?;

            // Menu-bar / tray icon. The window has no title bar or taskbar entry, so this is
            // always available.
            let tray_menu = if cfg!(target_os = "macos") {
                // Short version; the full menu is in the menu bar.
                let autostart = CheckMenuItem::with_id(
                    &handle, "autostart", "Launch at Login", true,
                    handle.autolaunch().is_enabled().unwrap_or(false), None::<&str>,
                )?;
                let toggle = item(&handle, "toggle-widget", "Hide Widget", None)?;
                let short = Menu::with_items(
                    &handle,
                    &[
                        &item(&handle, "new-word", "New Word", None)?,
                        &item(&handle, "see-word", "See Word on Wiktionary", None)?,
                        &sep(&handle)?,
                        &toggle,
                        &autostart,
                        &sep(&handle)?,
                        &item(&handle, "quit", "Quit Wiktionary Daily", None)?,
                    ],
                )?;
                ui.autostart.push(autostart);
                ui.toggle_widget.push(toggle);
                short
            } else {
                menu.clone()
            };

            #[cfg(target_os = "macos")]
            {
                let _ = app.set_menu(menu.clone());
            }
            #[cfg(not(target_os = "macos"))]
            let _ = &menu;

            app.manage(ui);

            let mut tray = TrayIconBuilder::new().tooltip("Wiktionary Daily").menu(&tray_menu);
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Wiktionary Daily");
}
