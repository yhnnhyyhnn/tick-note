mod storage;

use rusqlite::params;
use serde::Serialize;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};

#[derive(Serialize)]
struct NoteRecord {
    id: String,
    title: String,
    content: String,
    note_type: String,
    color_theme: String,
    opacity: f64,
    font_size: i64,
    created_at: i64,
    updated_at: i64,
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

#[tauri::command]
fn create_note_window(
    app: AppHandle,
    db: State<'_, storage::DbState>,
    note_id: Option<String>,
) -> Result<String, String> {
    let id = note_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let label = format!("note-{}", id.replace('-', ""));
    if let Some(existing) = app.get_webview_window(&label) {
        existing.show().map_err(|e| e.to_string())?;
        existing.set_focus().map_err(|e| e.to_string())?;
        return Ok(label);
    }

    let now = now_unix();
    {
        let connection = db.0.lock().map_err(|e| e.to_string())?;
        connection.execute(
            "INSERT OR IGNORE INTO notes (id, title, content, note_type, color_theme, opacity, font_size, created_at, updated_at) VALUES (?1, '', '', 'freeform', 'cream', 0.94, 14, ?2, ?2)",
            params![id, now],
        ).map_err(|e| e.to_string())?;
        connection.execute(
            "INSERT OR IGNORE INTO note_windows (id, note_id, updated_at) VALUES (?1, ?2, ?3)",
            params![uuid::Uuid::new_v4().to_string(), id, now],
        ).map_err(|e| e.to_string())?;
    }

    WebviewWindowBuilder::new(
        &app,
        &label,
        WebviewUrl::App(format!("index.html?surface=note&id={id}").into()),
    )
    .title("Tick Note")
    .inner_size(360.0, 300.0)
    .min_inner_size(260.0, 180.0)
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .resizable(true)
    .visible(true)
    .build()
    .map_err(|e| e.to_string())?;

    Ok(label)
}

#[tauri::command]
fn save_note(
    db: State<'_, storage::DbState>,
    id: String,
    title: String,
    content: String,
) -> Result<(), String> {
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    let changed = connection.execute(
        "UPDATE notes SET title = ?1, content = ?2, updated_at = ?3 WHERE id = ?4 AND deleted_at IS NULL",
        params![title, content, now_unix(), id],
    ).map_err(|e| e.to_string())?;
    if changed == 0 {
        return Err("Note not found".to_string());
    }
    Ok(())
}

#[tauri::command]
fn list_notes(db: State<'_, storage::DbState>) -> Result<Vec<NoteRecord>, String> {
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    let mut statement = connection.prepare(
        "SELECT id, title, content, note_type, color_theme, opacity, font_size, created_at, updated_at FROM notes WHERE deleted_at IS NULL AND archived_at IS NULL ORDER BY updated_at DESC"
    ).map_err(|e| e.to_string())?;
    let rows = statement.query_map([], |row| {
        Ok(NoteRecord {
            id: row.get(0)?,
            title: row.get(1)?,
            content: row.get(2)?,
            note_type: row.get(3)?,
            color_theme: row.get(4)?,
            opacity: row.get(5)?,
            font_size: row.get(6)?,
            created_at: row.get(7)?,
            updated_at: row.get(8)?,
        })
    }).map_err(|e| e.to_string())?;

    let mut notes = Vec::new();
    for row in rows {
        notes.push(row.map_err(|e| e.to_string())?);
    }
    Ok(notes)
}

#[tauri::command]
fn set_current_window_pin(window: tauri::WebviewWindow, pinned: bool) -> Result<(), String> {
    window.set_always_on_top(pinned).map_err(|e| e.to_string())
}

#[tauri::command]
fn hide_current_window(window: tauri::WebviewWindow) -> Result<(), String> {
    window.hide().map_err(|e| e.to_string())
}

#[tauri::command]
fn show_management_center(app: AppHandle) -> Result<(), String> {
    let window = app.get_webview_window("manager").ok_or("Management window is not available")?;
    window.show().map_err(|e| e.to_string())?;
    window.unminimize().map_err(|e| e.to_string())?;
    window.set_focus().map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let app_data_dir = app.path().app_data_dir().expect("Unable to resolve app data directory");
            std::fs::create_dir_all(&app_data_dir).expect("Unable to create app data directory");
            let connection = storage::open(&app_data_dir.join("tick-note.sqlite"))
                .expect("Unable to initialize Tick Note database");
            app.manage(storage::DbState(std::sync::Mutex::new(connection)));

            let open_item = MenuItem::with_id(app, "open", "打开管理中心", true, None::<&str>)?;
            let new_item = MenuItem::with_id(app, "new-note", "新建便签", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "退出 Tick Note", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open_item, &new_item, &quit_item])?;

            TrayIconBuilder::new()
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open" => { let _ = show_management_center(app.clone()); }
                    "new-note" => {
                        let state = app.state::<storage::DbState>();
                        let _ = create_note_window(app.clone(), state, None);
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event {
                        let _ = show_management_center(tray.app_handle().clone());
                    }
                })
                .build(app)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            create_note_window,
            save_note,
            list_notes,
            set_current_window_pin,
            hide_current_window,
            show_management_center
        ])
        .on_window_event(|window, event| {
            if window.label() == "manager" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running Tick Note");
}
