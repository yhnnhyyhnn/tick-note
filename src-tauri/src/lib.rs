mod storage;

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};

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
    category_id: Option<String>,
    category_name: Option<String>,
    category_color: Option<String>,
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

#[derive(Clone, Debug)]
struct NoteMonitorWorkArea {
    id: Option<String>,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    scale_factor: f64,
    is_primary: bool,
}

fn note_monitor_work_areas(app: &AppHandle) -> Vec<NoteMonitorWorkArea> {
    let primary = app.primary_monitor().ok().flatten();
    let primary_name = primary.as_ref().and_then(|monitor| monitor.name().cloned());
    let primary_position = primary.as_ref().map(|monitor| {
        (monitor.position().x, monitor.position().y)
    });
    app.available_monitors().unwrap_or_default().into_iter().map(|monitor| {
        let area = monitor.work_area();
        let is_primary = match (&primary_name, primary_position) {
            (Some(name), _) => monitor.name() == Some(name),
            (_, Some((x, y))) => monitor.position().x == x && monitor.position().y == y,
            _ => false,
        };
        NoteMonitorWorkArea {
            id: monitor.name().cloned(),
            x: area.position.x as f64,
            y: area.position.y as f64,
            width: area.size.width as f64,
            height: area.size.height as f64,
            scale_factor: valid_monitor_scale(monitor.scale_factor()),
            is_primary,
        }
    }).collect()
}

fn valid_monitor_scale(scale_factor: f64) -> f64 {
    if scale_factor.is_finite() && scale_factor > 0.0 { scale_factor } else { 1.0 }
}

fn rectangle_intersection_area(
    x: f64, y: f64, width: f64, height: f64, monitor: &NoteMonitorWorkArea,
) -> f64 {
    let left = x.max(monitor.x);
    let top = y.max(monitor.y);
    let right = (x + width).min(monitor.x + monitor.width);
    let bottom = (y + height).min(monitor.y + monitor.height);
    (right - left).max(0.0) * (bottom - top).max(0.0)
}

fn clamp_window_axis(origin: f64, extent: f64, area_origin: f64, area_extent: f64) -> f64 {
    if !origin.is_finite() || !extent.is_finite() || !area_origin.is_finite()
        || !area_extent.is_finite() || area_extent <= 0.0 || extent <= 0.0 {
        return area_origin;
    }
    let visible = 80.0_f64.min(area_extent);
    if extent <= area_extent {
        origin.clamp(area_origin, area_origin + area_extent - extent)
    } else {
        origin.clamp(area_origin - extent + visible, area_origin + area_extent - visible)
    }
}

fn centered_window_origin(area_origin: f64, area_extent: f64, window_extent: f64) -> f64 {
    area_origin + ((area_extent - window_extent).max(0.0) / 2.0)
}

fn resolve_saved_note_window_position(
    x: Option<f64>,
    y: Option<f64>,
    width: f64,
    height: f64,
    saved_monitor_id: Option<&str>,
    saved_scale_factor: f64,
    monitors: &[NoteMonitorWorkArea],
) -> Option<(f64, f64)> {
    let (x, y) = (x?, y?);
    if !x.is_finite() || !y.is_finite() || monitors.is_empty() {
        return None;
    }
    let width = if width.is_finite() && width > 0.0 { width } else { 360.0 };
    let height = if height.is_finite() && height > 0.0 { height } else { 300.0 };
    let primary = monitors.iter().find(|monitor| monitor.is_primary).unwrap_or(&monitors[0]);

    let (monitor, physical_x, physical_y) = if let Some(saved_id) = saved_monitor_id {
        if let Some(monitor) = monitors.iter().find(|monitor| monitor.id.as_deref() == Some(saved_id)) {
            let scale = valid_monitor_scale(saved_scale_factor);
            (monitor, x * scale, y * scale)
        } else {
            let scale = primary.scale_factor;
            (
                primary,
                centered_window_origin(primary.x, primary.width, width * scale),
                centered_window_origin(primary.y, primary.height, height * scale),
            )
        }
    } else {
        // Older databases did not persist a monitor identity. Try each connected
        // monitor's scale factor and keep the candidate with the largest visible area.
        let legacy_scale = if saved_scale_factor.is_finite() && saved_scale_factor > 1.0 {
            Some(saved_scale_factor)
        } else {
            None
        };
        let candidate = monitors.iter().map(|monitor| {
            let scale = legacy_scale.unwrap_or(monitor.scale_factor);
            let px = x * scale;
            let py = y * scale;
            let area = rectangle_intersection_area(
                px, py, width * scale, height * scale, monitor,
            );
            (monitor, px, py, area)
        }).max_by(|left, right| left.3.total_cmp(&right.3));
        match candidate {
            Some((monitor, px, py, area)) if area > 0.0 => (monitor, px, py),
            _ => {
                let scale = primary.scale_factor;
                (
                    primary,
                    centered_window_origin(primary.x, primary.width, width * scale),
                    centered_window_origin(primary.y, primary.height, height * scale),
                )
            }
        }
    };

    let scale = monitor.scale_factor;
    let physical_width = width * scale;
    let physical_height = height * scale;
    let clamped_x = clamp_window_axis(physical_x, physical_width, monitor.x, monitor.width);
    let clamped_y = clamp_window_axis(physical_y, physical_height, monitor.y, monitor.height);
    Some((clamped_x, clamped_y))
}

fn recover_existing_note_window_position(window: &tauri::WebviewWindow, app: &AppHandle) {
    let monitors = note_monitor_work_areas(app);
    if monitors.is_empty() {
        return;
    }
    let Ok(position) = window.outer_position() else { return; };
    let Ok(size) = window.outer_size() else { return; };
    let x = position.x as f64;
    let y = position.y as f64;
    let width = size.width as f64;
    let height = size.height as f64;

    let candidate = monitors.iter().map(|monitor| {
        (monitor, rectangle_intersection_area(x, y, width, height, monitor))
    }).max_by(|left, right| left.1.total_cmp(&right.1));
    let monitor = match candidate {
        Some((monitor, area)) if area > 0.0 => monitor,
        _ => monitors.iter().find(|monitor| monitor.is_primary).unwrap_or(&monitors[0]),
    };
    let restored_x = clamp_window_axis(x, width, monitor.x, monitor.width);
    let restored_y = clamp_window_axis(y, height, monitor.y, monitor.height);
    if let Err(error) = window.set_position(tauri::PhysicalPosition::new(
        restored_x.round() as i32,
        restored_y.round() as i32,
    )) {
        log_app_diagnostic(
            app,
            "note-window-geometry",
            &format!("Could not recover position for {}: {error}", window.label()),
        );
    }
}

fn persist_note_window_visible_state(
    db: &storage::DbState,
    note_id: &str,
) -> Result<(), String> {
    let connection = db.0.lock().map_err(|error| format!("Failed to lock database to persist note visibility: {error}"))?;
    persist_note_window_visible(&connection, note_id)
}

fn rollback_note_window_show(
    window: &tauri::WebviewWindow,
    primary_error: String,
) -> String {
    match window.hide() {
        Ok(()) => primary_error,
        Err(hide_error) => match window.destroy() {
            Ok(()) => format!(
                "{primary_error}; additionally failed to hide the native note window ({hide_error}), so it was destroyed"
            ),
            Err(destroy_error) => format!(
                "{primary_error}; failed to hide the native note window ({hide_error}) and destroy it ({destroy_error})"
            ),
        },
    }
}

fn prepare_note_window_record(
    connection: &mut rusqlite::Connection,
    id: &str,
    now: i64,
) -> Result<(Option<f64>, Option<f64>, f64, f64, bool, Option<String>, f64), String> {
    let tx = connection.transaction().map_err(|error| error.to_string())?;
    tx.execute(
        "INSERT OR IGNORE INTO notes (id, title, content, note_type, color_theme, opacity, font_size, created_at, updated_at) VALUES (?1, '', '', 'freeform', 'cream', 0.94, 14, ?2, ?2)",
        params![id, now],
    ).map_err(|error| error.to_string())?;
    let active: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM notes WHERE id = ?1 AND deleted_at IS NULL AND archived_at IS NULL)",
        params![id],
        |row| row.get(0),
    ).map_err(|error| error.to_string())?;
    if !active {
        return Err("便签已归档或已移入回收站".to_string());
    }
    tx.execute(
        "INSERT OR IGNORE INTO note_windows (id, note_id, is_hidden, updated_at) VALUES (?1, ?2, 1, ?3)",
        params![uuid::Uuid::new_v4().to_string(), id, now],
    ).map_err(|error| error.to_string())?;
    let changed = tx.execute(
        "UPDATE note_windows SET is_hidden = 1, updated_at = ?1 WHERE note_id = ?2",
        params![now, id],
    ).map_err(|error| error.to_string())?;
    if changed != 1 {
        return Err(format!("便签窗口状态不存在，无法安全打开便签 {id}"));
    }
    let state = tx.query_row(
        "SELECT x, y, width, height, always_on_top, monitor_id, scale_factor FROM note_windows WHERE note_id = ?1",
        params![id],
        |row| Ok((
            row.get::<_, Option<f64>>(0)?,
            row.get::<_, Option<f64>>(1)?,
            row.get::<_, f64>(2)?,
            row.get::<_, f64>(3)?,
            row.get::<_, bool>(4)?,
            row.get::<_, Option<String>>(5)?,
            row.get::<_, f64>(6)?,
        )),
    ).map_err(|error| error.to_string())?;
    tx.commit().map_err(|error| error.to_string())?;
    Ok(state)
}

#[tauri::command]
async fn create_note_window(
    app: AppHandle,
    note_id: Option<String>,
) -> Result<String, String> {
    // WebviewWindowBuilder::build can deadlock WebView2 when called from a
    // synchronous Tauri command on Windows. Async commands run on Tauri's
    // async executor, keeping the UI thread free while the native WebView is
    // created.
    let db = app.state::<storage::DbState>();
    let id = note_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let label = format!("note-{id}");
    // Inspect an existing native window before changing its persisted visibility.
    // prepare_note_window_record marks the row hidden while a refresh is in flight;
    // if the native visibility query failed after that write, SQLite could claim
    // the note was hidden while its existing desktop window remained visible.
    let existing = app.get_webview_window(&label);
    let existing_was_visible = match existing.as_ref() {
        Some(window) => Some(window.is_visible().map_err(|error| {
            format!("Could not determine visibility before refreshing note {id}: {error}")
        })?),
        None => None,
    };

    let now = now_unix();
    let (x, y, width, height, always_on_top, monitor_id, saved_scale_factor) = {
        let mut connection = db.0.lock().map_err(|e| e.to_string())?;
        prepare_note_window_record(&mut connection, &id, now)?
    };

    if let Some(existing) = existing {
        // A note can be reopened from the manager while it is still visible.
        // Hide it first as well, otherwise the asynchronous refresh would race
        // with an already-visible stale surface.
        let was_visible = existing_was_visible.unwrap_or(false);
        if was_visible {
            if let Err(hide_error) = existing.hide() {
                let restore = persist_note_window_visible_state(&db, &id);
                return Err(match restore {
                    Ok(()) => format!("Could not hide note {id} before refreshing it: {hide_error}"),
                    Err(restore_error) => format!(
                        "Could not hide note {id} before refreshing it: {hide_error}; could not restore its visible preference: {restore_error}"
                    ),
                });
            }
        }
        // Event delivery is asynchronous. The Vue surface refreshes every field
        // from SQLite and calls show_current_note_window only after that refresh
        // succeeds, so stale in-memory content is never exposed during the race.
        if let Err(error) = existing.emit("refresh-note-window", ()) {
            return Err(format!("Could not request note refresh before showing {id}: {error}"));
        }
        return Ok(label);
    }

    let builder = WebviewWindowBuilder::new(
        &app,
        &label,
        WebviewUrl::App(format!("index.html?surface=note&id={id}").into()),
    )
    .title("Tick Note")
    .inner_size(width, height)
    .min_inner_size(260.0, 180.0)
    .decorations(false)
    .transparent(true)
    .always_on_top(always_on_top)
    .skip_taskbar(true)
    .resizable(true)
    .visible(true);
    let monitors = note_monitor_work_areas(&app);
    let restored_position = resolve_saved_note_window_position(
        x, y, width, height, monitor_id.as_deref(), saved_scale_factor, &monitors,
    );
    let window = builder.build().map_err(|e| e.to_string())?;
    if let Some((x, y)) = restored_position {
        if let Err(error) = window.set_position(tauri::PhysicalPosition::new(
            x.round() as i32,
            y.round() as i32,
        )) {
            log_app_diagnostic(
                &app,
                "note-window-geometry",
                &format!("Could not apply saved position for note {id}: {error}"),
            );
        }
    }
    // Show the native window immediately so WebView2 can initialize and run
    // the Vue onMounted refresh. The full-window synchronization cover keeps
    // stale/empty content inaccessible until SQLite refresh succeeds; the
    // frontend then acknowledges readiness through show_current_note_window.
    Ok(label)
}

fn save_note_record(
    connection: &rusqlite::Connection,
    id: &str,
    title: &str,
    content: &str,
    now: i64,
) -> Result<(), String> {
    let changed = connection.execute(
        "UPDATE notes SET title = ?1, content = ?2, updated_at = ?3 WHERE id = ?4 AND deleted_at IS NULL AND archived_at IS NULL",
        params![title, content, now, id],
    ).map_err(|error| format!("Could not save note {id}: {error}"))?;
    if changed == 0 {
        return Err("Note not found or inactive".to_string());
    }
    Ok(())
}

fn update_note_appearance_record(
    connection: &rusqlite::Connection,
    id: &str,
    color_theme: &str,
    opacity: f64,
    font_size: i64,
    now: i64,
) -> Result<(), String> {
    let changed = connection.execute(
        "UPDATE notes SET color_theme = ?1, opacity = ?2, font_size = ?3, updated_at = ?4 WHERE id = ?5 AND deleted_at IS NULL AND archived_at IS NULL",
        params![color_theme, opacity, font_size, now, id],
    ).map_err(|error| format!("Could not update appearance for note {id}: {error}"))?;
    if changed == 0 {
        return Err("Note not found or inactive".to_string());
    }
    Ok(())
}

#[tauri::command]
fn update_note_appearance(
    db: State<'_, storage::DbState>,
    id: String,
    color_theme: String,
    opacity: f64,
    font_size: i64,
) -> Result<(), String> {
    let allowed_themes = ["cream", "mint", "blue", "lilac", "coral", "dark"];
    if !allowed_themes.contains(&color_theme.as_str()) { return Err("Unsupported note theme".to_string()); }
    if !(0.25..=1.0).contains(&opacity) { return Err("Opacity must be between 0.25 and 1.0".to_string()); }
    if !(10..=28).contains(&font_size) { return Err("Font size must be between 10 and 28".to_string()); }
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    update_note_appearance_record(&connection, &id, &color_theme, opacity, font_size, now_unix())
}

#[tauri::command]
fn save_note(
    db: State<'_, storage::DbState>,
    id: String,
    title: String,
    content: String,
) -> Result<(), String> {
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    save_note_record(&connection, &id, &title, &content, now_unix())
}

#[tauri::command]
fn list_notes(db: State<'_, storage::DbState>) -> Result<Vec<NoteRecord>, String> {
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    let mut statement = connection.prepare(
        "SELECT n.id, n.title, n.content, n.note_type, n.color_theme, n.opacity, n.font_size, n.created_at, n.updated_at, n.category_id, c.name, c.color FROM notes n LEFT JOIN categories c ON c.id = n.category_id WHERE n.deleted_at IS NULL AND n.archived_at IS NULL ORDER BY n.updated_at DESC"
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
            category_id: row.get(9)?,
            category_name: row.get(10)?,
            category_color: row.get(11)?,
        })
    }).map_err(|e| e.to_string())?;

    let mut notes = Vec::new();
    for row in rows {
        notes.push(row.map_err(|e| e.to_string())?);
    }
    Ok(notes)
}



#[tauri::command]
fn soft_delete_note(
    app: AppHandle,
    db: State<'_, storage::DbState>,
    id: String,
) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(&format!("note-{id}")) {
        if window.is_visible().map_err(|e| e.to_string())? {
            return Err("请先在便签窗口隐藏便签。隐藏前会自动保存最新内容，再移入回收站。".to_string());
        }
    }
    let now = now_unix();
    let mut connection = db.0.lock().map_err(|e| e.to_string())?;
    let tx = connection.transaction().map_err(|e| e.to_string())?;
    let changed = tx.execute(
        "UPDATE notes SET deleted_at = ?1, updated_at = ?1 WHERE id = ?2 AND deleted_at IS NULL",
        params![now, id],
    ).map_err(|e| e.to_string())?;
    if changed == 0 { return Err("便签不存在或已在回收站".to_string()); }
    tx.execute(
        "UPDATE note_windows SET is_hidden = 1, updated_at = ?1 WHERE note_id = ?2",
        params![now, id],
    ).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

#[tauri::command]
fn list_deleted_notes(db: State<'_, storage::DbState>) -> Result<Vec<NoteRecord>, String> {
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    let mut statement = connection.prepare(
        "SELECT n.id, n.title, n.content, n.note_type, n.color_theme, n.opacity, n.font_size, n.created_at, n.updated_at, n.category_id, c.name, c.color FROM notes n LEFT JOIN categories c ON c.id = n.category_id WHERE n.deleted_at IS NOT NULL ORDER BY n.deleted_at DESC"
    ).map_err(|e| e.to_string())?;
    let rows = statement.query_map([], |row| Ok(NoteRecord {
        id: row.get(0)?, title: row.get(1)?, content: row.get(2)?,
        note_type: row.get(3)?, color_theme: row.get(4)?, opacity: row.get(5)?,
        font_size: row.get(6)?, created_at: row.get(7)?, updated_at: row.get(8)?,
        category_id: row.get(9)?, category_name: row.get(10)?, category_color: row.get(11)?,
    })).map_err(|e| e.to_string())?;
    let mut notes = Vec::new();
    for row in rows { notes.push(row.map_err(|e| e.to_string())?); }
    Ok(notes)
}

fn restore_note_record(
    connection: &mut rusqlite::Connection,
    id: &str,
    now: i64,
) -> Result<(), String> {
    let tx = connection.transaction().map_err(|error| error.to_string())?;
    let changed = tx.execute(
        "UPDATE notes SET deleted_at = NULL, updated_at = ?1 WHERE id = ?2 AND deleted_at IS NOT NULL",
        params![now, id],
    ).map_err(|error| error.to_string())?;
    if changed == 0 {
        return Err("回收站中未找到该便签".to_string());
    }
    let window_changed = tx.execute(
        "UPDATE note_windows SET is_hidden = 1, updated_at = ?1 WHERE note_id = ?2",
        params![now, id],
    ).map_err(|error| error.to_string())?;
    if window_changed != 1 {
        return Err(format!("便签窗口状态不存在，无法恢复便签 {id}"));
    }
    tx.commit().map_err(|error| error.to_string())
}

#[tauri::command]
fn restore_note(db: State<'_, storage::DbState>, id: String) -> Result<(), String> {
    let now = now_unix();
    let mut connection = db.0.lock().map_err(|e| e.to_string())?;
    restore_note_record(&mut connection, &id, now)
}

#[tauri::command]
fn permanently_delete_note(
    app: AppHandle,
    db: State<'_, storage::DbState>,
    id: String,
) -> Result<(), String> {
    let label = format!("note-{id}");
    if let Some(window) = app.get_webview_window(&label) {
        if window.is_visible().map_err(|e| e.to_string())? {
            return Err("便签窗口仍处于显示状态，请先隐藏便签再永久删除。".to_string());
        }
        window.destroy().map_err(|e| e.to_string())?;
    }
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    let changed = connection.execute(
        "DELETE FROM notes WHERE id = ?1 AND deleted_at IS NOT NULL",
        params![id],
    ).map_err(|e| e.to_string())?;
    if changed == 0 { return Err("回收站中未找到该便签".to_string()); }
    Ok(())
}

#[derive(Serialize)]
struct NoteWindowState {
    always_on_top: bool,
    display_mode: String,
}

#[tauri::command]
fn get_note_window_state(
    db: State<'_, storage::DbState>,
    id: String,
) -> Result<NoteWindowState, String> {
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    connection.query_row(
        "SELECT always_on_top, display_mode FROM note_windows WHERE note_id = ?1",
        params![id],
        |row| Ok(NoteWindowState {
            always_on_top: row.get(0)?,
            display_mode: row.get(1)?,
        }),
    ).map_err(|e| e.to_string())
}

#[tauri::command]
fn set_note_display_mode(
    db: State<'_, storage::DbState>,
    id: String,
    display_mode: String,
) -> Result<(), String> {
    if !["normal", "compact"].contains(&display_mode.as_str()) {
        return Err("Unsupported note display mode".to_string());
    }
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    let changed = connection.execute(
        "UPDATE note_windows SET display_mode = ?1, updated_at = ?2 WHERE note_id = ?3",
        params![display_mode, now_unix(), id],
    ).map_err(|e| e.to_string())?;
    if changed == 0 { return Err("Note window not found".to_string()); }
    Ok(())
}

const GET_TASK_QUERY: &str = "SELECT id, title, description, status, priority, category_id, due_at, completed_at, created_at, updated_at FROM tasks WHERE id = ?1 AND deleted_at IS NULL AND archived_at IS NULL";
const LIST_NOTE_TASKS_QUERY: &str = "SELECT t.id, t.title, t.description, t.status, t.priority, t.category_id, t.due_at, t.completed_at, t.created_at, t.updated_at FROM tasks t JOIN note_tasks nt ON nt.task_id = t.id JOIN notes n ON n.id = nt.note_id WHERE nt.note_id = ?1 AND n.deleted_at IS NULL AND n.archived_at IS NULL AND t.deleted_at IS NULL AND t.archived_at IS NULL ORDER BY nt.sort_order, t.created_at";
const LIST_REMINDERS_QUERY: &str = "SELECT r.id, r.task_id, t.title, r.next_fire_at, r.trigger_at, r.lead_minutes, r.recurrence_rule, r.is_enabled,
    (SELECT e.delivery_status FROM reminder_executions e WHERE e.reminder_id = r.id ORDER BY e.scheduled_at DESC LIMIT 1),
    (SELECT s.attempt_count FROM reminder_executions e JOIN reminder_delivery_state s ON s.execution_id = e.id WHERE e.reminder_id = r.id ORDER BY e.scheduled_at DESC LIMIT 1),
    (SELECT s.last_error FROM reminder_executions e JOIN reminder_delivery_state s ON s.execution_id = e.id WHERE e.reminder_id = r.id ORDER BY e.scheduled_at DESC LIMIT 1)
 FROM reminders r JOIN tasks t ON t.id = r.task_id WHERE t.deleted_at IS NULL AND t.archived_at IS NULL ORDER BY r.next_fire_at";

#[derive(Serialize)]
struct TaskRecord {
    id: String,
    title: String,
    description: String,
    status: String,
    priority: i64,
    category_id: Option<String>,
    due_at: Option<i64>,
    completed_at: Option<i64>,
    created_at: i64,
    updated_at: i64,
}

fn ensure_active_note_for_task(
    connection: &rusqlite::Connection,
    note_id: &str,
) -> Result<(), String> {
    let is_active: bool = connection.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM notes
            WHERE id = ?1 AND deleted_at IS NULL AND archived_at IS NULL
        )",
        params![note_id],
        |row| row.get(0),
    ).map_err(|error| format!("Could not validate note {note_id} for task creation: {error}"))?;
    if !is_active {
        return Err(format!(
            "Cannot create a task for note {note_id}: the note does not exist, is archived, or is in the recycle bin"
        ));
    }
    Ok(())
}

#[tauri::command]
fn create_task(
    db: State<'_, storage::DbState>,
    title: String,
    description: Option<String>,
    due_at: Option<i64>,
    priority: Option<i64>,
    note_id: Option<String>,
    category_id: Option<String>,
) -> Result<String, String> {
    let clean_title = title.trim();
    if clean_title.is_empty() { return Err("Task title cannot be empty".to_string()); }
    if clean_title.chars().count() > 240 { return Err("Task title is too long".to_string()); }
    let id = uuid::Uuid::new_v4().to_string();
    let now = now_unix();
    let mut connection = db.0.lock().map_err(|e| e.to_string())?;
    let tx = connection.transaction().map_err(|e| e.to_string())?;
    if let Some(note_id) = note_id.as_deref() {
        ensure_active_note_for_task(&tx, note_id)?;
    }
    tx.execute(
        "INSERT INTO tasks (id, title, description, status, priority, category_id, due_at, created_at, updated_at) VALUES (?1, ?2, ?3, 'todo', ?4, ?5, ?6, ?7, ?7)",
        params![id, clean_title, description.unwrap_or_default(), priority.unwrap_or(2).clamp(1, 4), category_id, due_at, now],
    ).map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO task_events (id, task_id, event_type, occurred_at, payload_json) VALUES (?1, ?2, 'created', ?3, '{}')",
        params![uuid::Uuid::new_v4().to_string(), id, now],
    ).map_err(|e| e.to_string())?;
    if let Some(note_id) = note_id {
        tx.execute(
            "INSERT OR IGNORE INTO note_tasks (note_id, task_id, sort_order) VALUES (?1, ?2, 0)",
            params![note_id, id],
        ).map_err(|e| e.to_string())?;
        tx.execute("UPDATE notes SET note_type = 'checklist', updated_at = ?1 WHERE id = ?2", params![now, note_id])
            .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(id)
}


fn create_task_with_reminder_record(
    connection: &mut rusqlite::Connection, title: &str, due_at: Option<i64>,
    priority: i64, category_id: Option<&str>, lead_minutes: i64,
    recurrence_rule: Option<&str>, now: i64,
) -> Result<String, String> {
    let clean_title = title.trim();
    if clean_title.is_empty() { return Err("Task title cannot be empty".to_string()); }
    if clean_title.chars().count() > 240 { return Err("Task title is too long".to_string()); }
    if let Some(rule) = recurrence_rule {
        if !["daily", "weekly", "monthly"].contains(&rule) {
            return Err("Unsupported recurrence rule".to_string());
        }
    }
    let id = uuid::Uuid::new_v4().to_string();
    let tx = connection.transaction().map_err(|error| error.to_string())?;
    tx.execute(
        "INSERT INTO tasks (id, title, description, status, priority, category_id, due_at, created_at, updated_at)
         VALUES (?1, ?2, '', 'todo', ?3, ?4, ?5, ?6, ?6)",
        params![id, clean_title, priority.clamp(1, 4), category_id, due_at, now],
    ).map_err(|error| error.to_string())?;
    tx.execute(
        "INSERT INTO task_events (id, task_id, event_type, occurred_at, payload_json)
         VALUES (?1, ?2, 'created', ?3, '{}')",
        params![uuid::Uuid::new_v4().to_string(), id, now],
    ).map_err(|error| error.to_string())?;
    if let Some(due_at) = due_at {
        let lead = lead_minutes.clamp(0, 10080);
        let next_fire_at = due_at.saturating_sub(lead.saturating_mul(60));
        tx.execute(
            "INSERT INTO reminders (id, task_id, kind, trigger_at, lead_minutes, recurrence_rule, timezone, is_enabled, next_fire_at, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'local', 1, ?7, ?8, ?8)",
            params![uuid::Uuid::new_v4().to_string(), id,
                if lead > 0 { "before_due" } else { "due_time" },
                due_at, lead, recurrence_rule, next_fire_at, now],
        ).map_err(|error| error.to_string())?;
    }
    tx.commit().map_err(|error| error.to_string())?;
    Ok(id)
}

#[tauri::command]
fn create_task_with_reminder(
    db: State<'_, storage::DbState>, title: String, due_at: Option<i64>,
    priority: Option<i64>, category_id: Option<String>, lead_minutes: Option<i64>,
    recurrence_rule: Option<String>,
) -> Result<String, String> {
    let mut connection = db.0.lock().map_err(|error| error.to_string())?;
    create_task_with_reminder_record(
        &mut connection, &title, due_at, priority.unwrap_or(2), category_id.as_deref(),
        lead_minutes.unwrap_or(0), recurrence_rule.as_deref(), now_unix(),
    )
}

#[tauri::command]
fn get_task(db: State<'_, storage::DbState>, id: String) -> Result<TaskRecord, String> {
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    connection.query_row(
        GET_TASK_QUERY,
        params![id],
        |row| Ok(TaskRecord {
            id: row.get(0)?, title: row.get(1)?, description: row.get(2)?,
            status: row.get(3)?, priority: row.get(4)?, category_id: row.get(5)?,
            due_at: row.get(6)?, completed_at: row.get(7)?, created_at: row.get(8)?, updated_at: row.get(9)?,
        }),
    ).map_err(|e| e.to_string())
}

fn update_task_details_record(
    connection: &rusqlite::Connection,
    id: &str,
    title: &str,
    description: &str,
    status: &str,
    priority: i64,
    category_id: Option<&str>,
    due_at: Option<i64>,
    now: i64,
) -> Result<(), String> {
    let changed = connection.execute(
        "UPDATE tasks SET title = ?1, description = ?2, status = ?3, priority = ?4, category_id = ?5, due_at = ?6, completed_at = CASE WHEN ?3 = 'completed' THEN COALESCE(completed_at, ?7) ELSE NULL END, updated_at = ?7 WHERE id = ?8 AND deleted_at IS NULL AND archived_at IS NULL",
        params![title, description, status, priority.clamp(1, 4), category_id, due_at, now, id],
    ).map_err(|error| format!("Could not update task {id}: {error}"))?;
    if changed == 0 {
        return Err("Task not found or inactive".to_string());
    }
    Ok(())
}

fn update_task_status_record(
    connection: &rusqlite::Connection,
    id: &str,
    status: &str,
    completed_at: Option<i64>,
    now: i64,
) -> Result<(), String> {
    let changed = connection.execute(
        "UPDATE tasks SET status = ?1, completed_at = ?2, updated_at = ?3 WHERE id = ?4 AND deleted_at IS NULL AND archived_at IS NULL",
        params![status, completed_at, now, id],
    ).map_err(|error| format!("Could not update status for task {id}: {error}"))?;
    if changed == 0 {
        return Err("Task not found or inactive".to_string());
    }
    Ok(())
}

#[tauri::command]
fn update_task_details(
    db: State<'_, storage::DbState>, id: String, title: String, description: String,
    status: String, priority: i64, category_id: Option<String>, due_at: Option<i64>,
    tag_ids: Vec<String>,
) -> Result<(), String> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > 240 {
        return Err("Task title must contain 1 to 240 characters".to_string());
    }
    if !["todo", "in_progress", "completed", "cancelled"].contains(&status.as_str()) {
        return Err("Unsupported task status".to_string());
    }
    if tag_ids.len() > 20 { return Err("A task can have at most 20 tags".to_string()); }
    let now = now_unix();
    let mut connection = db.0.lock().map_err(|e| e.to_string())?;
    let tx = connection.transaction().map_err(|e| e.to_string())?;
    let previous_due_at: Option<i64> = tx.query_row(
        "SELECT due_at FROM tasks WHERE id = ?1 AND deleted_at IS NULL AND archived_at IS NULL",
        params![id],
        |row| row.get(0),
    ).map_err(|_| "Task not found or inactive".to_string())?;
    update_task_details_record(
        &tx, &id, title, &description, &status, priority, category_id.as_deref(), due_at, now,
    )?;
    tx.execute("DELETE FROM task_tags WHERE task_id = ?1", params![id])
        .map_err(|e| e.to_string())?;
    let mut inserted_tag_ids: Vec<String> = Vec::new();
    for tag_id in tag_ids {
        if inserted_tag_ids.contains(&tag_id) { continue; }
        tx.execute("INSERT INTO task_tags (task_id, tag_id) VALUES (?1, ?2)", params![id, tag_id])
            .map_err(|e| e.to_string())?;
        inserted_tag_ids.push(tag_id);
    }
    update_task_reminder_schedule(&tx, &id, previous_due_at, due_at, &status, now)?;
    if status == "completed" || status == "cancelled" {
        deactivate_task_reminders(&tx, &id, now, "task_inactive")?;
    }
    tx.execute(
        "INSERT INTO task_events (id, task_id, event_type, occurred_at, payload_json) VALUES (?1, ?2, 'details_updated', ?3, ?4)",
        params![uuid::Uuid::new_v4().to_string(), id, now, serde_json::json!({"status": status, "priority": priority, "due_at": due_at}).to_string()],
    ).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

#[tauri::command]
fn list_note_tasks(db: State<'_, storage::DbState>, note_id: String) -> Result<Vec<TaskRecord>, String> {
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    let mut statement = connection.prepare(LIST_NOTE_TASKS_QUERY)
        .map_err(|e| e.to_string())?;
    let rows = statement.query_map(params![note_id], |row| Ok(TaskRecord {
        id: row.get(0)?, title: row.get(1)?, description: row.get(2)?,
        status: row.get(3)?, priority: row.get(4)?, category_id: row.get(5)?,
        due_at: row.get(6)?, completed_at: row.get(7)?, created_at: row.get(8)?, updated_at: row.get(9)?,
    })).map_err(|e| e.to_string())?;
    let mut tasks = Vec::new();
    for row in rows { tasks.push(row.map_err(|e| e.to_string())?); }
    Ok(tasks)
}

#[tauri::command]
fn list_tasks(db: State<'_, storage::DbState>) -> Result<Vec<TaskRecord>, String> {
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    let mut statement = connection.prepare(
        "SELECT id, title, description, status, priority, category_id, due_at, completed_at, created_at, updated_at FROM tasks WHERE deleted_at IS NULL AND archived_at IS NULL ORDER BY CASE status WHEN 'todo' THEN 0 WHEN 'in_progress' THEN 1 ELSE 2 END, due_at IS NULL, due_at ASC, created_at DESC"
    ).map_err(|e| e.to_string())?;
    let rows = statement.query_map([], |row| Ok(TaskRecord {
        id: row.get(0)?, title: row.get(1)?, description: row.get(2)?,
        status: row.get(3)?, priority: row.get(4)?, category_id: row.get(5)?,
        due_at: row.get(6)?, completed_at: row.get(7)?, created_at: row.get(8)?, updated_at: row.get(9)?,
    })).map_err(|e| e.to_string())?;
    let mut tasks = Vec::new();
    for row in rows { tasks.push(row.map_err(|e| e.to_string())?); }
    Ok(tasks)
}

#[tauri::command]
fn update_task_status(
    db: State<'_, storage::DbState>,
    id: String,
    status: String,
) -> Result<(), String> {
    if !["todo", "in_progress", "completed", "cancelled"].contains(&status.as_str()) {
        return Err("Unsupported task status".to_string());
    }
    let now = now_unix();
    let completed_at = if status == "completed" { Some(now) } else { None };
    let mut connection = db.0.lock().map_err(|e| e.to_string())?;
    let tx = connection.transaction().map_err(|e| e.to_string())?;
    update_task_status_record(&tx, &id, &status, completed_at, now)?;
    tx.execute(
        "INSERT INTO task_events (id, task_id, event_type, occurred_at, payload_json) VALUES (?1, ?2, 'status_changed', ?3, ?4)",
        params![uuid::Uuid::new_v4().to_string(), id, now, serde_json::json!({"status": status}).to_string()],
    ).map_err(|e| e.to_string())?;
    if status == "completed" || status == "cancelled" {
        deactivate_task_reminders(&tx, &id, now, "task_inactive")?;
    }
    tx.commit().map_err(|e| e.to_string())
}

fn skip_pending_task_reminder_deliveries(
    tx: &rusqlite::Transaction<'_>,
    task_id: &str,
    now: i64,
    error_code: &str,
) -> Result<(), String> {
    tx.execute(
        "UPDATE reminder_executions SET delivery_status = 'skipped', error_code = ?1
         WHERE delivery_status = 'pending'
           AND reminder_id IN (SELECT id FROM reminders WHERE task_id = ?2)",
        params![error_code, task_id],
    ).map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE reminder_delivery_state SET next_attempt_at = NULL, updated_at = ?1
         WHERE execution_id IN (
             SELECT e.id FROM reminder_executions e
             JOIN reminders r ON r.id = e.reminder_id
             WHERE r.task_id = ?2 AND e.delivery_status = 'skipped' AND e.error_code = ?3
         )",
        params![now, task_id, error_code],
    ).map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE reminder_snoozes SET status = 'cancelled'
         WHERE status = 'pending' AND snoozed_execution_id IN (
             SELECT e.id FROM reminder_executions e
             JOIN reminders r ON r.id = e.reminder_id
             WHERE r.task_id = ?1
         )",
        params![task_id],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

fn skip_pending_reminder_deliveries(
    tx: &rusqlite::Transaction<'_>,
    reminder_id: &str,
    now: i64,
    error_code: &str,
) -> Result<(), String> {
    tx.execute(
        "UPDATE reminder_executions SET delivery_status = 'skipped', error_code = ?1
         WHERE delivery_status = 'pending' AND reminder_id = ?2",
        params![error_code, reminder_id],
    ).map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE reminder_delivery_state SET next_attempt_at = NULL, updated_at = ?1
         WHERE execution_id IN (
             SELECT id FROM reminder_executions
             WHERE reminder_id = ?2 AND delivery_status = 'skipped' AND error_code = ?3
         )",
        params![now, reminder_id, error_code],
    ).map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE reminder_snoozes SET status = 'cancelled'
         WHERE status = 'pending' AND snoozed_execution_id IN (
             SELECT id FROM reminder_executions WHERE reminder_id = ?1
         )",
        params![reminder_id],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

fn update_task_reminder_schedule(
    tx: &rusqlite::Transaction<'_>,
    task_id: &str,
    previous_due_at: Option<i64>,
    due_at: Option<i64>,
    task_status: &str,
    now: i64,
) -> Result<(), String> {
    // A reminder edit or an additional reminder may call this helper even
    // when the task's shared due date is unchanged. Do not rewind recurring
    // reminders whose next_fire_at has already advanced to a later occurrence.
    if previous_due_at == due_at {
        return Ok(());
    }

    if let Some(due) = due_at {
        tx.execute(
            "UPDATE reminders SET trigger_at = ?1, next_fire_at = ?1 - COALESCE(lead_minutes, 0) * 60, schedule_version = schedule_version + 1, updated_at = ?2 WHERE task_id = ?3",
            params![due, now, task_id],
        ).map_err(|e| e.to_string())?;
    } else {
        tx.execute(
            "UPDATE reminders SET is_enabled = 0, schedule_version = schedule_version + 1, updated_at = ?1 WHERE task_id = ?2",
            params![now, task_id],
        ).map_err(|e| e.to_string())?;
    }

    // A due-date change replaces the old occurrence. Pending executions and
    // snoozes are independent scheduler rows, so invalidate them explicitly.
    // Completion/cancellation uses the stronger task_inactive transition below.
    if previous_due_at != due_at && !["completed", "cancelled"].contains(&task_status) {
        skip_pending_task_reminder_deliveries(tx, task_id, now, "reminder_rescheduled")?;
    }
    Ok(())
}

fn deactivate_task_reminders(
    tx: &rusqlite::Transaction<'_>,
    task_id: &str,
    now: i64,
    error_code: &str,
) -> Result<(), String> {
    tx.execute(
        "UPDATE reminders SET is_enabled = 0, schedule_version = schedule_version + 1, updated_at = ?1 WHERE task_id = ?2",
        params![now, task_id],
    ).map_err(|e| e.to_string())?;
    skip_pending_task_reminder_deliveries(tx, task_id, now, error_code)
}

fn soft_delete_task_record(
    tx: &rusqlite::Transaction<'_>,
    id: &str,
    now: i64,
) -> Result<(), String> {
    let changed = tx.execute(
        "UPDATE tasks SET deleted_at = ?1, updated_at = ?1 WHERE id = ?2 AND deleted_at IS NULL",
        params![now, id],
    ).map_err(|e| e.to_string())?;
    if changed == 0 { return Err("Task not found or already deleted".to_string()); }

    // Invalidate snooze actions from popups that were already delivered before
    // deletion. Restoring the task must not make those old occurrences current again.
    tx.execute(
        "UPDATE reminders SET schedule_version = schedule_version + 1 WHERE task_id = ?1",
        params![id],
    ).map_err(|e| e.to_string())?;
    // The scheduler excludes deleted tasks. Preserve reminder.is_enabled so a
    // manually paused reminder stays paused when the task is restored.
    // Executions already waiting for delivery must not replay after restoration.
    skip_pending_task_reminder_deliveries(&tx, &id, now, "task_deleted")?;
    tx.execute(
        "INSERT INTO task_events (id, task_id, event_type, occurred_at, payload_json) VALUES (?1, ?2, 'deleted', ?3, '{}')",
        params![uuid::Uuid::new_v4().to_string(), id, now],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn soft_delete_task(db: State<'_, storage::DbState>, id: String) -> Result<(), String> {
    let mut connection = db.0.lock().map_err(|e| e.to_string())?;
    let tx = connection.transaction().map_err(|e| e.to_string())?;
    soft_delete_task_record(&tx, &id, now_unix())?;
    tx.commit().map_err(|e| e.to_string())
}

#[tauri::command]
fn list_deleted_tasks(db: State<'_, storage::DbState>) -> Result<Vec<TaskRecord>, String> {
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    let mut statement = connection.prepare(
        "SELECT id, title, description, status, priority, category_id, due_at, completed_at, created_at, updated_at FROM tasks WHERE deleted_at IS NOT NULL ORDER BY deleted_at DESC"
    ).map_err(|e| e.to_string())?;
    let rows = statement.query_map([], |row| Ok(TaskRecord {
        id: row.get(0)?, title: row.get(1)?, description: row.get(2)?,
        status: row.get(3)?, priority: row.get(4)?, category_id: row.get(5)?,
        due_at: row.get(6)?, completed_at: row.get(7)?, created_at: row.get(8)?, updated_at: row.get(9)?,
    })).map_err(|e| e.to_string())?;
    let mut tasks = Vec::new();
    for row in rows { tasks.push(row.map_err(|e| e.to_string())?); }
    Ok(tasks)
}

fn restore_task_reminder_schedules(
    tx: &rusqlite::Transaction<'_>,
    task_id: &str,
    now: i64,
) -> Result<(), String> {
    let task_status: String = tx.query_row(
        "SELECT status FROM tasks WHERE id = ?1",
        params![task_id],
        |row| row.get(0),
    ).map_err(|error| error.to_string())?;
    if !["todo", "in_progress"].contains(&task_status.as_str()) {
        return Ok(());
    }

    let reminders = {
        let mut statement = tx.prepare(
            "SELECT id, is_enabled, next_fire_at, recurrence_rule, trigger_at, COALESCE(lead_minutes, 0)
             FROM reminders WHERE task_id = ?1",
        ).map_err(|error| error.to_string())?;
        let rows = statement.query_map(params![task_id], |row| Ok((
            row.get::<_, String>(0)?,
            row.get::<_, bool>(1)?,
            row.get::<_, Option<i64>>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, Option<i64>>(4)?,
            row.get::<_, i64>(5)?,
        ))).map_err(|error| error.to_string())?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|error| error.to_string())?
    };

    for (reminder_id, enabled, next_fire_at, recurrence_rule, trigger_at, lead_minutes) in reminders {
        if next_fire_at.map(|value| value > now).unwrap_or(false) {
            continue;
        }

        let next_recurring_fire = match (recurrence_rule.as_deref(), trigger_at) {
            (Some(rule @ ("daily" | "weekly" | "monthly")), Some(trigger_at)) => {
                next_recurrence_after(
                    reminder_recurrence_anchor(trigger_at, lead_minutes),
                    rule,
                    now,
                )
            }
            _ => None,
        };

        if let Some(next_fire_at) = next_recurring_fire {
            // Keep the schedule current even while manually paused. This lets
            // the user resume it later without changing the task due date.
            // The enabled flag is deliberately left untouched.
            tx.execute(
                "UPDATE reminders SET next_fire_at = ?1, updated_at = ?2 WHERE id = ?3",
                params![next_fire_at, now, reminder_id],
            ).map_err(|error| error.to_string())?;
        } else if enabled {
            // Expired one-shot reminders and recurring schedules without a
            // representable future occurrence remain disabled after restore.
            tx.execute(
                "UPDATE reminders SET is_enabled = 0, updated_at = ?1 WHERE id = ?2 AND is_enabled = 1",
                params![now, reminder_id],
            ).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

fn restore_task_record(
    tx: &rusqlite::Transaction<'_>,
    id: &str,
    now: i64,
) -> Result<(), String> {
    let changed = tx.execute(
        "UPDATE tasks SET deleted_at = NULL, updated_at = ?1 WHERE id = ?2 AND deleted_at IS NOT NULL",
        params![now, id],
    ).map_err(|e| e.to_string())?;
    if changed == 0 { return Err("Deleted task not found".to_string()); }

    restore_task_reminder_schedules(tx, id, now)?;
    Ok(())
}

#[tauri::command]
fn restore_task(db: State<'_, storage::DbState>, id: String) -> Result<(), String> {
    let mut connection = db.0.lock().map_err(|e| e.to_string())?;
    let tx = connection.transaction().map_err(|e| e.to_string())?;
    restore_task_record(&tx, &id, now_unix())?;
    tx.commit().map_err(|e| e.to_string())
}

#[tauri::command]
fn permanently_delete_task(db: State<'_, storage::DbState>, id: String) -> Result<(), String> {
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    let changed = connection.execute("DELETE FROM tasks WHERE id = ?1 AND deleted_at IS NOT NULL", params![id])
        .map_err(|e| e.to_string())?;
    if changed == 0 { return Err("Deleted task not found".to_string()); }
    Ok(())
}

#[derive(Serialize)]
struct CategoryRecord {
    id: String,
    name: String,
    color: String,
    sort_order: i64,
}

#[tauri::command]
fn list_categories(db: State<'_, storage::DbState>) -> Result<Vec<CategoryRecord>, String> {
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    let mut statement = connection.prepare("SELECT id, name, color, sort_order FROM categories ORDER BY sort_order, name")
        .map_err(|e| e.to_string())?;
    let rows = statement.query_map([], |row| Ok(CategoryRecord {
        id: row.get(0)?, name: row.get(1)?, color: row.get(2)?, sort_order: row.get(3)?,
    })).map_err(|e| e.to_string())?;
    let mut categories = Vec::new();
    for row in rows { categories.push(row.map_err(|e| e.to_string())?); }
    Ok(categories)
}

#[tauri::command]
fn create_category(db: State<'_, storage::DbState>, name: String, color: Option<String>) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 60 { return Err("分类名称必须为 1 到 60 个字符".to_string()); }
    let id = uuid::Uuid::new_v4().to_string();
    let now = now_unix();
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    connection.execute(
        "INSERT INTO categories (id, name, color, sort_order, created_at, updated_at) VALUES (?1, ?2, ?3, 0, ?4, ?4)",
        params![id, name, color.unwrap_or_else(|| "#7895cf".to_string()), now],
    ).map_err(|e| e.to_string())?;
    Ok(id)
}

#[tauri::command]
fn delete_category(db: State<'_, storage::DbState>, id: String) -> Result<(), String> {
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    connection.execute("DELETE FROM categories WHERE id = ?1", params![id]).map_err(|e| e.to_string())?;
    Ok(())
}



#[derive(Serialize)]
struct TagRecord {
    id: String,
    name: String,
    color: String,
}

#[derive(Serialize)]
struct NoteTagLinkRecord {
    note_id: String,
    id: String,
    name: String,
    color: String,
}

#[tauri::command]
fn list_note_tag_links(db: State<'_, storage::DbState>) -> Result<Vec<NoteTagLinkRecord>, String> {
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    let mut statement = connection.prepare(
        "SELECT nt.note_id, t.id, t.name, t.color FROM note_tags nt JOIN tags t ON t.id = nt.tag_id JOIN notes n ON n.id = nt.note_id WHERE n.deleted_at IS NULL AND n.archived_at IS NULL ORDER BY t.name COLLATE NOCASE"
    ).map_err(|e| e.to_string())?;
    let rows = statement.query_map([], |row| Ok(NoteTagLinkRecord {
        note_id: row.get(0)?, id: row.get(1)?, name: row.get(2)?, color: row.get(3)?,
    })).map_err(|e| e.to_string())?;
    let mut links = Vec::new();
    for row in rows { links.push(row.map_err(|e| e.to_string())?); }
    Ok(links)
}

#[tauri::command]
fn update_note_organization(
    db: State<'_, storage::DbState>,
    note_id: String,
    category_id: Option<String>,
    tag_ids: Vec<String>,
) -> Result<(), String> {
    if tag_ids.len() > 20 { return Err("A note can have at most 20 tags".to_string()); }
    let unique: std::collections::HashSet<&String> = tag_ids.iter().collect();
    if unique.len() != tag_ids.len() { return Err("Duplicate note tags are not allowed".to_string()); }

    let mut connection = db.0.lock().map_err(|e| e.to_string())?;
    if let Some(category) = category_id.as_ref() {
        let exists: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM categories WHERE id = ?1)", params![category], |row| row.get(0)
        ).map_err(|e| e.to_string())?;
        if !exists { return Err("Category not found".to_string()); }
    }
    for tag_id in &tag_ids {
        let exists: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM tags WHERE id = ?1)", params![tag_id], |row| row.get(0)
        ).map_err(|e| e.to_string())?;
        if !exists { return Err("One or more tags were not found".to_string()); }
    }

    let tx = connection.transaction().map_err(|e| e.to_string())?;
    let changed = tx.execute(
        "UPDATE notes SET category_id = ?1, updated_at = ?2 WHERE id = ?3 AND deleted_at IS NULL AND archived_at IS NULL",
        params![category_id, now_unix(), note_id],
    ).map_err(|e| e.to_string())?;
    if changed == 0 { return Err("Note not found".to_string()); }
    tx.execute("DELETE FROM note_tags WHERE note_id = ?1", params![note_id])
        .map_err(|e| e.to_string())?;
    for tag_id in tag_ids {
        tx.execute("INSERT INTO note_tags (note_id, tag_id) VALUES (?1, ?2)", params![note_id, tag_id])
            .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(Serialize)]
struct TaskTagLinkRecord {
    task_id: String,
    id: String,
    name: String,
    color: String,
}

#[tauri::command]
fn list_tags(db: State<'_, storage::DbState>) -> Result<Vec<TagRecord>, String> {
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    let mut statement = connection.prepare("SELECT id, name, color FROM tags ORDER BY name COLLATE NOCASE")
        .map_err(|e| e.to_string())?;
    let rows = statement.query_map([], |row| Ok(TagRecord {
        id: row.get(0)?, name: row.get(1)?, color: row.get(2)?,
    })).map_err(|e| e.to_string())?;
    let mut tags = Vec::new();
    for row in rows { tags.push(row.map_err(|e| e.to_string())?); }
    Ok(tags)
}

#[tauri::command]
fn create_tag(db: State<'_, storage::DbState>, name: String, color: Option<String>) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 40 {
        return Err("标签名称必须为 1 到 40 个字符".to_string());
    }
    let color = color.unwrap_or_else(|| "#9a8bc2".to_string());
    if color.len() != 7 || !color.starts_with('#') || !color[1..].chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("标签颜色必须是有效的十六进制颜色值".to_string());
    }
    let id = uuid::Uuid::new_v4().to_string();
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    connection.execute("INSERT INTO tags (id, name, color) VALUES (?1, ?2, ?3)", params![id, name, color])
        .map_err(|e| e.to_string())?;
    Ok(id)
}

#[tauri::command]
fn rename_tag(db: State<'_, storage::DbState>, id: String, name: String) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 40 {
        return Err("标签名称必须为 1 到 40 个字符".to_string());
    }
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    let changed = connection.execute("UPDATE tags SET name = ?1 WHERE id = ?2", params![name, id])
        .map_err(|e| e.to_string())?;
    if changed == 0 { return Err("Tag not found".to_string()); }
    Ok(())
}

#[tauri::command]
fn delete_tag(db: State<'_, storage::DbState>, id: String) -> Result<(), String> {
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    let changed = connection.execute("DELETE FROM tags WHERE id = ?1", params![id])
        .map_err(|e| e.to_string())?;
    if changed == 0 { return Err("Tag not found".to_string()); }
    Ok(())
}

#[tauri::command]
fn list_task_tag_links(db: State<'_, storage::DbState>) -> Result<Vec<TaskTagLinkRecord>, String> {
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    let mut statement = connection.prepare(
        "SELECT tt.task_id, t.id, t.name, t.color FROM task_tags tt JOIN tags t ON t.id = tt.tag_id JOIN tasks task ON task.id = tt.task_id WHERE task.deleted_at IS NULL AND task.archived_at IS NULL ORDER BY t.name COLLATE NOCASE"
    ).map_err(|e| e.to_string())?;
    let rows = statement.query_map([], |row| Ok(TaskTagLinkRecord {
        task_id: row.get(0)?, id: row.get(1)?, name: row.get(2)?, color: row.get(3)?,
    })).map_err(|e| e.to_string())?;
    let mut links = Vec::new();
    for row in rows { links.push(row.map_err(|e| e.to_string())?); }
    Ok(links)
}


#[derive(Serialize)]
struct DashboardStats {
    total: i64,
    pending: i64,
    due_soon: i64,
    overdue: i64,
    completed_this_week: i64,
}

#[tauri::command]
fn get_dashboard_stats(db: State<'_, storage::DbState>) -> Result<DashboardStats, String> {
    use chrono::{Datelike, TimeZone};
    let now = now_unix();
    let local_now = chrono::Local::now();
    let monday = local_now.date_naive()
        - chrono::Duration::days(local_now.weekday().num_days_from_monday() as i64);
    let week_start = chrono::Local
        .from_local_datetime(&monday.and_hms_opt(0, 0, 0).unwrap())
        .earliest()
        .map(|value| value.timestamp())
        .unwrap_or(now - 7 * 86400);
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    connection.query_row(
        "SELECT COUNT(*),
            COALESCE(SUM(CASE WHEN status IN ('todo','in_progress') THEN 1 ELSE 0 END),0),
            COALESCE(SUM(CASE WHEN status IN ('todo','in_progress') AND due_at >= ?1 AND due_at <= ?2 THEN 1 ELSE 0 END),0),
            COALESCE(SUM(CASE WHEN status IN ('todo','in_progress') AND due_at < ?1 THEN 1 ELSE 0 END),0),
            COALESCE(SUM(CASE WHEN status = 'completed' AND completed_at >= ?3 THEN 1 ELSE 0 END),0)
         FROM tasks WHERE deleted_at IS NULL AND archived_at IS NULL",
        params![now, now + 86400, week_start],
        |row| Ok(DashboardStats {
            total: row.get(0)?, pending: row.get(1)?, due_soon: row.get(2)?,
            overdue: row.get(3)?, completed_this_week: row.get(4)?,
        }),
    ).map_err(|e| e.to_string())
}

#[derive(Deserialize)]
struct HistoricalAnalyticsDay {
    start: i64,
    end: i64,
}

#[derive(Serialize)]
struct HistoricalAnalyticsPoint {
    start: i64,
    end: i64,
    completed_count: Option<i64>,
    overdue_count: Option<i64>,
    is_partial: bool,
}

#[derive(Serialize)]
struct HistoricalAnalytics {
    tracking_started_at: i64,
    points: Vec<HistoricalAnalyticsPoint>,
}

fn query_historical_task_analytics(
    connection: &rusqlite::Connection,
    days: Vec<HistoricalAnalyticsDay>,
) -> Result<HistoricalAnalytics, String> {
    if days.len() > 31 {
        return Err("At most 31 analytics days can be requested".to_string());
    }
    if days.iter().any(|day| day.end <= day.start) {
        return Err("Analytics day boundaries must be increasing".to_string());
    }

    let tracking_started_at: i64 = connection.query_row(
        "SELECT CAST(value AS INTEGER) FROM task_history_metadata WHERE key = 'tracking_started_at'",
        [],
        |row| row.get(0),
    ).map_err(|error| error.to_string())?;

    let mut points = Vec::with_capacity(days.len());
    for day in days {
        if day.end <= tracking_started_at {
            points.push(HistoricalAnalyticsPoint {
                start: day.start,
                end: day.end,
                completed_count: None,
                overdue_count: None,
                is_partial: false,
            });
            continue;
        }

        let effective_start = day.start.max(tracking_started_at);
        let completed_count: i64 = connection.query_row(
            "WITH ordered AS (
                SELECT task_id, event_type, status, occurred_at,
                    LAG(status) OVER (PARTITION BY task_id ORDER BY occurred_at, sequence) AS previous_status
                FROM task_state_history
                WHERE occurred_at < ?1
            )
            SELECT COUNT(*) FROM ordered
            WHERE occurred_at >= ?2
              AND event_type <> 'baseline'
              AND status = 'completed'
              AND (previous_status IS NULL OR previous_status <> 'completed')",
            params![day.end, effective_start],
            |row| row.get(0),
        ).map_err(|error| error.to_string())?;

        let overdue_count: i64 = connection.query_row(
            "WITH latest AS (
                SELECT status, due_at, deleted_at, archived_at,
                    ROW_NUMBER() OVER (PARTITION BY task_id ORDER BY occurred_at DESC, sequence DESC) AS row_number
                FROM task_state_history
                WHERE occurred_at < ?1
            )
            SELECT COUNT(*) FROM latest
            WHERE row_number = 1
              AND status IN ('todo', 'in_progress')
              AND due_at IS NOT NULL
              AND due_at < ?1
              AND deleted_at IS NULL
              AND archived_at IS NULL",
            params![day.end],
            |row| row.get(0),
        ).map_err(|error| error.to_string())?;

        points.push(HistoricalAnalyticsPoint {
            start: day.start,
            end: day.end,
            completed_count: Some(completed_count),
            overdue_count: Some(overdue_count),
            is_partial: day.start < tracking_started_at,
        });
    }

    Ok(HistoricalAnalytics { tracking_started_at, points })
}

#[tauri::command]
fn get_historical_task_analytics(
    db: State<'_, storage::DbState>,
    days: Vec<HistoricalAnalyticsDay>,
) -> Result<HistoricalAnalytics, String> {
    let connection = db.0.lock().map_err(|error| error.to_string())?;
    query_historical_task_analytics(&connection, days)
}

#[derive(Serialize, Clone)]
struct ReminderNotice {
    reminder_id: String,
    execution_id: String,
    task_id: String,
    title: String,
    scheduled_at: i64,
    attempt_count: i64,
}

#[derive(Serialize)]
struct ReminderRecord {
    id: String,
    task_id: String,
    task_title: String,
    next_fire_at: Option<i64>,
    trigger_at: i64,
    lead_minutes: Option<i64>,
    recurrence_rule: Option<String>,
    is_enabled: bool,
    last_delivery_status: Option<String>,
    delivery_attempts: Option<i64>,
    last_delivery_error: Option<String>,
}

fn ensure_task_can_receive_reminder(
    connection: &rusqlite::Connection,
    task_id: &str,
) -> Result<(), String> {
    let state: Option<(String, Option<i64>, Option<i64>)> = connection.query_row(
        "SELECT status, deleted_at, archived_at FROM tasks WHERE id = ?1",
        params![task_id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).optional().map_err(|error| format!("Could not validate task {task_id} for reminder: {error}"))?;

    let Some((status, deleted_at, archived_at)) = state else {
        return Err("Task not found".to_string());
    };
    if deleted_at.is_some() || archived_at.is_some()
        || !["todo", "in_progress"].contains(&status.as_str())
    {
        return Err("Only active, non-archived tasks can have reminders".to_string());
    }
    Ok(())
}

#[tauri::command]
fn create_reminder(
    db: State<'_, storage::DbState>,
    task_id: String,
    due_at: i64,
    lead_minutes: Option<i64>,
    recurrence_rule: Option<String>,
) -> Result<String, String> {
    let lead = lead_minutes.unwrap_or(0).clamp(0, 10080);
    if let Some(rule) = recurrence_rule.as_deref() {
        if !["daily", "weekly", "monthly"].contains(&rule) {
            return Err("Unsupported recurrence rule".to_string());
        }
    }
    let fire_at = due_at.saturating_sub(lead.saturating_mul(60));
    let now = now_unix();
    let id = uuid::Uuid::new_v4().to_string();
    let mut connection = db.0.lock().map_err(|e| e.to_string())?;
    let tx = connection.transaction().map_err(|e| e.to_string())?;
    ensure_task_can_receive_reminder(&tx, &task_id)?;
    let (previous_due_at, task_status): (Option<i64>, String) = tx.query_row(
        "SELECT due_at, status FROM tasks WHERE id = ?1 AND deleted_at IS NULL AND archived_at IS NULL",
        params![task_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).map_err(|_| "Task not found or inactive".to_string())?;
    let changed = tx.execute(
        "UPDATE tasks SET due_at = ?1, updated_at = ?2 WHERE id = ?3 AND deleted_at IS NULL AND archived_at IS NULL",
        params![due_at, now, task_id],
    ).map_err(|e| e.to_string())?;
    if changed == 0 { return Err("Task not found or inactive".to_string()); }
    tx.execute(
        "INSERT INTO reminders (id, task_id, kind, trigger_at, lead_minutes, recurrence_rule, timezone, is_enabled, next_fire_at, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'local', 1, ?7, ?8, ?8)",
        params![id, task_id, if lead > 0 { "before_due" } else { "due_time" }, due_at, lead, recurrence_rule, fire_at, now],
    ).map_err(|e| e.to_string())?;
    // The task has one shared due date. Keep every reminder aligned with it,
    // preserving each reminder's own lead time and enabled preference.
    update_task_reminder_schedule(&tx, &task_id, previous_due_at, Some(due_at), &task_status, now)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(id)
}

#[tauri::command]
fn list_reminders(db: State<'_, storage::DbState>) -> Result<Vec<ReminderRecord>, String> {
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    let mut statement = connection.prepare(LIST_REMINDERS_QUERY)
        .map_err(|e| e.to_string())?;
    let rows = statement.query_map([], |row| Ok(ReminderRecord {
        id: row.get(0)?, task_id: row.get(1)?, task_title: row.get(2)?,
        next_fire_at: row.get(3)?, trigger_at: row.get(4)?, lead_minutes: row.get(5)?, recurrence_rule: row.get(6)?, is_enabled: row.get(7)?,
        last_delivery_status: row.get(8)?, delivery_attempts: row.get(9)?, last_delivery_error: row.get(10)?,
    })).map_err(|e| e.to_string())?;
    let mut reminders = Vec::new();
    for row in rows { reminders.push(row.map_err(|e| e.to_string())?); }
    Ok(reminders)
}


#[tauri::command]
fn set_reminder_enabled(
    db: State<'_, storage::DbState>,
    id: String,
    enabled: bool,
) -> Result<(), String> {
    let now = now_unix();
    let mut connection = db.0.lock().map_err(|e| e.to_string())?;
    let tx = connection.transaction().map_err(|e| e.to_string())?;
    if enabled {
        let task_id: String = tx.query_row(
            "SELECT task_id FROM reminders WHERE id = ?1",
            params![id],
            |row| row.get(0),
        ).map_err(|_| "Reminder not found".to_string())?;
        ensure_task_can_receive_reminder(&tx, &task_id)?;
        let next_fire_at: Option<i64> = tx.query_row(
            "SELECT next_fire_at FROM reminders WHERE id = ?1",
            params![id],
            |row| row.get(0),
        ).map_err(|_| "Reminder not found".to_string())?;
        if next_fire_at.map(|value| value <= now).unwrap_or(true) {
            return Err("This reminder has no future occurrence; update the task due date first".to_string());
        }
    }
    let changed = tx.execute(
        "UPDATE reminders SET is_enabled = ?1, schedule_version = schedule_version + 1, updated_at = ?2 WHERE id = ?3",
        params![enabled, now, id],
    ).map_err(|e| e.to_string())?;
    if changed == 0 { return Err("Reminder not found".to_string()); }
    if !enabled {
        skip_pending_reminder_deliveries(&tx, &id, now, "reminder_paused")?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn update_reminder_schedule(
    db: State<'_, storage::DbState>,
    id: String,
    due_at: i64,
    lead_minutes: Option<i64>,
    recurrence_rule: Option<String>,
) -> Result<(), String> {
    let now = now_unix();
    if due_at <= now { return Err("Reminder time must be in the future".to_string()); }
    if let Some(rule) = recurrence_rule.as_deref() {
        if !["daily", "weekly", "monthly"].contains(&rule) {
            return Err("Unsupported recurrence rule".to_string());
        }
    }
    let lead = lead_minutes.unwrap_or(0).clamp(0, 10080);
    let next_fire_at = due_at.saturating_sub(lead.saturating_mul(60));
    let mut connection = db.0.lock().map_err(|e| e.to_string())?;
    let tx = connection.transaction().map_err(|e| e.to_string())?;
    let (task_id, previous_due_at, task_status): (String, Option<i64>, String) = tx.query_row(
        "SELECT r.task_id, t.due_at, t.status FROM reminders r JOIN tasks t ON t.id = r.task_id WHERE r.id = ?1",
        params![id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).map_err(|_| "Reminder not found".to_string())?;
    ensure_task_can_receive_reminder(&tx, &task_id)?;
    tx.execute(
        "UPDATE tasks SET due_at = ?1, updated_at = ?2 WHERE id = ?3 AND deleted_at IS NULL AND archived_at IS NULL",
        params![due_at, now, task_id],
    ).map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE reminders SET trigger_at = ?1, lead_minutes = ?2, recurrence_rule = ?3, next_fire_at = ?4, schedule_version = schedule_version + 1, updated_at = ?5 WHERE id = ?6",
        params![due_at, lead, recurrence_rule, next_fire_at, now, id],
    ).map_err(|e| e.to_string())?;
    update_task_reminder_schedule(&tx, &task_id, previous_due_at, Some(due_at), &task_status, now)?;
    // A metadata-only edit still replaces this reminder's occurrence, but must
    // not cancel unrelated reminders when the shared task due date is unchanged.
    if previous_due_at == Some(due_at) {
        skip_pending_reminder_deliveries(&tx, &id, now, "reminder_rescheduled")?;
    }
    tx.commit().map_err(|e| e.to_string())
}

fn create_snooze_execution(
    connection: &mut rusqlite::Connection,
    source_execution_id: &str,
    delay_minutes: i64,
    now: i64,
) -> Result<i64, String> {
    if ![5, 15, 30, 60, 1440].contains(&delay_minutes) {
        return Err("Unsupported snooze interval".to_string());
    }
    let tx = connection.transaction().map_err(|e| e.to_string())?;
    let (reminder_id, delivery_status, enabled, recurrence_rule, task_status, deleted_at, archived_at, source_schedule_version, current_schedule_version): (String, String, bool, Option<String>, String, Option<i64>, Option<i64>, i64, i64) =
        tx.query_row(
            "SELECT e.reminder_id, e.delivery_status, r.is_enabled, r.recurrence_rule, t.status, t.deleted_at, t.archived_at, e.schedule_version, r.schedule_version
             FROM reminder_executions e
             JOIN reminders r ON r.id = e.reminder_id
             JOIN tasks t ON t.id = r.task_id
             WHERE e.id = ?1",
            params![source_execution_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?, row.get(7)?, row.get(8)?)),
        ).map_err(|_| "Reminder occurrence not found".to_string())?;
    if source_schedule_version != current_schedule_version {
        return Err("This reminder occurrence belongs to an outdated schedule and can no longer be snoozed".to_string());
    }
    // One-shot reminders are automatically disabled after their sole occurrence fires.
    // Their delivered/pending occurrence may still be snoozed; disabled recurring
    // reminders represent an explicit pause and must remain ineligible.
    if (!enabled && recurrence_rule.is_some())
        || deleted_at.is_some()
        || archived_at.is_some()
        || !["todo", "in_progress"].contains(&task_status.as_str())
    {
        return Err("Snooze is unavailable for paused reminders or inactive tasks".to_string());
    }
    if delivery_status == "skipped" {
        return Err("This reminder occurrence can no longer be snoozed".to_string());
    }
    let scheduled_at = now.saturating_add(delay_minutes.saturating_mul(60));
    let snooze_id = uuid::Uuid::new_v4().to_string();
    let snoozed_execution_id = uuid::Uuid::new_v4().to_string();
    tx.execute(
        "INSERT INTO reminder_executions (id, reminder_id, occurrence_key, scheduled_at, fired_at, delivery_status, schedule_version)
         VALUES (?1, ?2, ?3, ?4, ?5, 'pending', ?6)",
        params![snoozed_execution_id, reminder_id, format!("snooze:{snooze_id}"), scheduled_at, now, current_schedule_version],
    ).map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO reminder_delivery_state (execution_id, attempt_count, next_attempt_at, updated_at)
         VALUES (?1, 0, ?2, ?3)",
        params![snoozed_execution_id, scheduled_at, now],
    ).map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO reminder_snoozes (id, source_execution_id, snoozed_execution_id, scheduled_at, status, created_at)
         VALUES (?1, ?2, ?3, ?4, 'pending', ?5)",
        params![snooze_id, source_execution_id, snoozed_execution_id, scheduled_at, now],
    ).map_err(|e| {
        if e.to_string().contains("UNIQUE") {
            "This reminder occurrence already has an active snooze".to_string()
        } else { e.to_string() }
    })?;
    if delivery_status == "pending" {
        tx.execute(
            "UPDATE reminder_executions SET delivery_status = 'skipped' WHERE id = ?1",
            params![source_execution_id],
        ).map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE reminder_delivery_state SET next_attempt_at = NULL, updated_at = ?1 WHERE execution_id = ?2",
            params![now, source_execution_id],
        ).map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(scheduled_at)
}

#[tauri::command]
fn snooze_reminder_occurrence(
    db: State<'_, storage::DbState>,
    execution_id: String,
    delay_minutes: i64,
) -> Result<i64, String> {
    let mut connection = db.0.lock().map_err(|e| e.to_string())?;
    create_snooze_execution(&mut connection, &execution_id, delay_minutes, now_unix())
}

#[tauri::command]
fn delete_reminder(db: State<'_, storage::DbState>, id: String) -> Result<(), String> {
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    let changed = connection.execute("DELETE FROM reminders WHERE id = ?1", params![id])
        .map_err(|e| e.to_string())?;
    if changed == 0 { return Err("Reminder not found".to_string()); }
    Ok(())
}

fn resolve_local_datetime_with<Tz, F>(
    mut local_time: chrono::NaiveDateTime,
    mut resolve: F,
) -> Option<chrono::DateTime<Tz>>
where
    Tz: chrono::TimeZone,
    F: FnMut(&chrono::NaiveDateTime) -> chrono::LocalResult<chrono::DateTime<Tz>>,
{
    use chrono::{Duration, LocalResult};
    for _ in 0..=180 {
        match resolve(&local_time) {
            LocalResult::Single(value) => return Some(value),
            LocalResult::Ambiguous(first, second) => {
                return Some(if first.timestamp() <= second.timestamp() { first } else { second });
            }
            LocalResult::None => {
                // A DST spring-forward gap has no matching wall-clock time.
                // Move to the first valid local minute instead of disabling the reminder.
                local_time = local_time.checked_add_signed(Duration::minutes(1))?;
            }
        }
    }
    None
}

fn resolve_local_datetime(
    local_time: chrono::NaiveDateTime,
) -> Option<chrono::DateTime<chrono::Local>> {
    use chrono::TimeZone;
    resolve_local_datetime_with(local_time, |value| chrono::Local.from_local_datetime(value))
}

fn reminder_recurrence_anchor(trigger_at: i64, lead_minutes: i64) -> i64 {
    trigger_at.saturating_sub(lead_minutes.clamp(0, 10080).saturating_mul(60))
}

fn next_recurrence_after(scheduled_at: i64, rule: &str, now: i64) -> Option<i64> {
    use chrono::{Datelike, Duration, Months, TimeZone};
    let anchor = chrono::Local.timestamp_opt(scheduled_at, 0).single()?.naive_local();
    let now_local = chrono::Local.timestamp_opt(now, 0).single()?.naive_local();

    // Jump close to the next candidate based on local calendar dates rather than
    // scanning a fixed number of past occurrences. This keeps reminders valid
    // after multi-year shutdowns while preserving wall-clock and DST behavior.
    // Calculate every monthly candidate from the original anchor so Jan 31 ->
    // Feb 28 -> Mar 31 does not drift to the 28th.
    let elapsed_days = now_local.date().signed_duration_since(anchor.date()).num_days();
    let first_occurrence = match rule {
        "daily" => elapsed_days.max(1),
        "weekly" => (elapsed_days / 7).max(1),
        "monthly" => {
            let elapsed_months = (i64::from(now_local.year()) - i64::from(anchor.year())) * 12
                + i64::from(now_local.month() as i32 - anchor.month() as i32);
            elapsed_months.max(1)
        }
        _ => return None,
    };
    let first_occurrence: u32 = first_occurrence.try_into().ok()?;

    // The date-derived candidate can already have passed today (or this week /
    // month). Check a small number of adjacent candidates to find the first
    // future wall-clock occurrence, including DST gap adjustments.
    for offset in 0..=2_u32 {
        let occurrence = first_occurrence.checked_add(offset)?;
        let naive = match rule {
            "daily" => anchor.checked_add_signed(Duration::days(i64::from(occurrence)))?,
            "weekly" => anchor.checked_add_signed(Duration::weeks(i64::from(occurrence)))?,
            "monthly" => anchor.checked_add_months(Months::new(occurrence))?,
            _ => return None,
        };
        let next = resolve_local_datetime(naive)?.timestamp();
        if next > now { return Some(next); }
    }
    None
}

fn reminder_retry_delay_seconds(attempts_made: i64) -> Option<i64> {
    match attempts_made {
        1 => Some(5),
        2 => Some(30),
        _ => None,
    }
}

fn next_reminder_retry_at(attempts_made: i64, now: i64) -> Option<i64> {
    reminder_retry_delay_seconds(attempts_made).map(|delay| now.saturating_add(delay))
}

fn reminder_task_eligibility_predicate(table_alias: &str) -> String {
    format!(
        "{table_alias}.status IN ('todo', 'in_progress') AND {table_alias}.deleted_at IS NULL AND {table_alias}.archived_at IS NULL"
    )
}

fn due_reminder_query() -> String {
    format!(
        "SELECT r.id, r.next_fire_at, r.recurrence_rule, r.trigger_at, COALESCE(r.lead_minutes, 0), r.schedule_version
         FROM reminders r JOIN tasks t ON t.id = r.task_id
         WHERE r.is_enabled = 1 AND r.next_fire_at IS NOT NULL AND r.next_fire_at <= ?1
           AND {}",
        reminder_task_eligibility_predicate("t"),
    )
}

fn persist_inactive_reminder_suppression(
    connection: &mut rusqlite::Connection,
    execution_id: &str,
    now: i64,
) -> Result<(), String> {
    let tx = connection.transaction().map_err(|error| {
        format!("Could not start inactive reminder suppression transaction: {error}")
    })?;
    tx.execute(
        "UPDATE reminder_executions SET delivery_status = 'skipped', error_code = 'task_inactive'
         WHERE id = ?1 AND delivery_status = 'pending'",
        params![execution_id],
    ).map_err(|error| format!("Could not skip inactive reminder execution {execution_id}: {error}"))?;
    tx.execute(
        "UPDATE reminder_delivery_state SET next_attempt_at = NULL, updated_at = ?1 WHERE execution_id = ?2",
        params![now, execution_id],
    ).map_err(|error| format!("Could not clear retry state for inactive execution {execution_id}: {error}"))?;
    tx.execute(
        "UPDATE reminder_snoozes SET status = 'cancelled' WHERE snoozed_execution_id = ?1 AND status = 'pending'",
        params![execution_id],
    ).map_err(|error| format!("Could not cancel snooze for inactive execution {execution_id}: {error}"))?;
    tx.commit().map_err(|error| {
        format!("Could not commit inactive reminder suppression for {execution_id}: {error}")
    })
}

fn persist_reminder_delivery_result(
    connection: &mut rusqlite::Connection,
    execution_id: &str,
    status: &str,
    error: Option<&str>,
    now: i64,
    terminal_snooze_status: Option<&str>,
) -> Result<(), String> {
    let tx = connection.transaction().map_err(|cause| {
        format!("Could not start reminder delivery result transaction: {cause}")
    })?;
    let changed = tx.execute(
        "UPDATE reminder_executions SET delivery_status = ?1, error_code = ?2 WHERE id = ?3",
        params![status, error, execution_id],
    ).map_err(|cause| format!("Could not persist execution {execution_id} delivery status: {cause}"))?;
    if changed != 1 {
        return Err(format!("Reminder execution {execution_id} disappeared before delivery result persistence"));
    }
    let changed = tx.execute(
        "UPDATE reminder_delivery_state SET last_error = ?1, updated_at = ?2 WHERE execution_id = ?3",
        params![error, now, execution_id],
    ).map_err(|cause| format!("Could not persist delivery state for {execution_id}: {cause}"))?;
    if changed != 1 {
        return Err(format!("Delivery state for reminder execution {execution_id} disappeared"));
    }
    if let Some(snooze_status) = terminal_snooze_status {
        tx.execute(
            "UPDATE reminder_snoozes SET status = ?1 WHERE snoozed_execution_id = ?2 AND status = 'pending'",
            params![snooze_status, execution_id],
        ).map_err(|cause| format!("Could not persist snooze status for {execution_id}: {cause}"))?;
    }
    tx.commit().map_err(|cause| {
        format!("Could not commit reminder delivery result for {execution_id}: {cause}")
    })
}

fn persist_reminder_eligibility_check_failure(
    connection: &mut rusqlite::Connection,
    execution_id: &str,
    attempt_count: i64,
    now: i64,
) -> Result<(), String> {
    let terminal = attempt_count >= 3;
    persist_reminder_delivery_result(
        connection,
        execution_id,
        if terminal { "failed" } else { "pending" },
        Some("eligibility_check_failed"),
        now,
        if terminal { Some("failed") } else { None },
    )
}

fn reminder_notice_is_eligible(
    connection: &rusqlite::Connection,
    task_id: &str,
    execution_id: &str,
) -> rusqlite::Result<bool> {
    let query = format!(
        "SELECT EXISTS(
            SELECT 1 FROM reminder_executions e
            JOIN reminders r ON r.id = e.reminder_id
            JOIN tasks t ON t.id = r.task_id
            WHERE e.id = ?1 AND r.task_id = ?2 AND e.delivery_status = 'pending'
              AND e.schedule_version = r.schedule_version
              AND {}
        )",
        reminder_task_eligibility_predicate("t"),
    );
    connection.query_row(&query, params![execution_id, task_id], |row| row.get(0))
}

fn ready_reminder_query() -> String {
    format!(
        "SELECT e.id, e.reminder_id, r.task_id, t.title, e.scheduled_at, s.attempt_count
         FROM reminder_executions e
         JOIN reminder_delivery_state s ON s.execution_id = e.id
         JOIN reminders r ON r.id = e.reminder_id
         JOIN tasks t ON t.id = r.task_id
         LEFT JOIN reminder_snoozes snooze ON snooze.snoozed_execution_id = e.id
         WHERE e.delivery_status = 'pending' AND s.attempt_count < 3
           AND s.next_attempt_at IS NOT NULL AND s.next_attempt_at <= ?1
           AND e.schedule_version = r.schedule_version
           AND {}
           AND (snooze.id IS NULL OR (
               snooze.status = 'pending'
               AND (r.is_enabled = 1 OR r.recurrence_rule IS NULL)
           ))
         ORDER BY s.next_attempt_at LIMIT 100",
        reminder_task_eligibility_predicate("t"),
    )
}

fn reminder_occurrence_key(schedule_version: i64, scheduled_at: i64) -> String {
    // Version 1 predates schedule-generation keys. Keep its timestamp-only
    // identity so executions written before/at the v8 migration still dedupe.
    if schedule_version <= 1 {
        scheduled_at.to_string()
    } else {
        format!("v{schedule_version}:{scheduled_at}")
    }
}

fn collect_due_reminder_notices(
    connection: &mut rusqlite::Connection,
    now: i64,
) -> Result<Vec<ReminderNotice>, String> {
    let tx = connection.transaction().map_err(|error| format!("Could not start reminder scheduler transaction: {error}"))?;

    let due_query = due_reminder_query();
    let due_items = {
        let mut statement = tx.prepare(&due_query)
            .map_err(|error| format!("Could not prepare due reminder query: {error}"))?;
        let rows = statement.query_map(params![now], |row| Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, i64>(5)?,
        )))
            .map_err(|error| format!("Could not query due reminders: {error}"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|error| format!("Could not decode a due reminder row: {error}"))?;
        rows
    };

    for (reminder_id, scheduled_at, recurrence_rule, trigger_at, lead_minutes, schedule_version) in due_items {
        // Preserve timestamp-only keys for the original schedule generation;
        // later generations may legitimately reuse a historical timestamp.
        let occurrence_key = reminder_occurrence_key(schedule_version, scheduled_at);
        let execution_id = uuid::Uuid::new_v4().to_string();
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO reminder_executions (id, reminder_id, occurrence_key, scheduled_at, fired_at, delivery_status, schedule_version) VALUES (?1, ?2, ?3, ?4, ?5, 'pending', ?6)",
            params![execution_id, reminder_id, occurrence_key, scheduled_at, now, schedule_version],
        ).map_err(|error| format!("Could not create reminder execution for {reminder_id}: {error}"))?;

        if inserted > 0 {
            tx.execute(
                "INSERT INTO reminder_delivery_state (execution_id, attempt_count, next_attempt_at, updated_at) VALUES (?1, 0, ?2, ?2)",
                params![execution_id, now],
            ).map_err(|error| format!("Could not create delivery state for reminder {reminder_id}: {error}"))?;

            let changed = if let Some(rule) = recurrence_rule.as_deref() {
                if let Some(next_fire_at) = next_recurrence_after(
                    reminder_recurrence_anchor(trigger_at, lead_minutes),
                    rule,
                    now,
                ) {
                    tx.execute(
                        "UPDATE reminders SET is_enabled = 1, next_fire_at = ?1, last_fired_at = ?2, updated_at = ?2 WHERE id = ?3",
                        params![next_fire_at, now, reminder_id],
                    )
                } else {
                    tx.execute(
                        "UPDATE reminders SET is_enabled = 0, next_fire_at = NULL, last_fired_at = ?1, updated_at = ?1 WHERE id = ?2",
                        params![now, reminder_id],
                    )
                }
            } else {
                tx.execute(
                    "UPDATE reminders SET is_enabled = 0, next_fire_at = NULL, last_fired_at = ?1, updated_at = ?1 WHERE id = ?2",
                    params![now, reminder_id],
                )
            }.map_err(|error| format!("Could not advance reminder schedule {reminder_id}: {error}"))?;

            if changed != 1 {
                return Err(format!("Reminder {reminder_id} disappeared while recording its due occurrence"));
            }
        }
    }

    let ready_query = ready_reminder_query();
    let ready = {
        let mut statement = tx.prepare(&ready_query)
            .map_err(|error| format!("Could not prepare ready reminder query: {error}"))?;
        let rows = statement.query_map(params![now], |row| Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, i64>(5)?,
        )))
            .map_err(|error| format!("Could not query ready reminders: {error}"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|error| format!("Could not decode a ready reminder row: {error}"))?;
        rows
    };

    let mut notices = Vec::with_capacity(ready.len());
    for (execution_id, reminder_id, task_id, title, scheduled_at, attempts_made) in ready {
        let attempt_count = attempts_made + 1;
        let next_attempt_at = next_reminder_retry_at(attempt_count, now);
        let changed = tx.execute(
            "UPDATE reminder_delivery_state SET attempt_count = ?1, next_attempt_at = ?2, updated_at = ?3 WHERE execution_id = ?4",
            params![attempt_count, next_attempt_at, now, execution_id],
        ).map_err(|error| format!("Could not update retry state for execution {execution_id}: {error}"))?;
        if changed != 1 {
            return Err(format!("Delivery state for execution {execution_id} disappeared"));
        }
        notices.push(ReminderNotice {
            reminder_id,
            execution_id,
            task_id,
            title,
            scheduled_at,
            attempt_count,
        });
    }

    tx.commit().map_err(|error| format!("Could not commit reminder scheduler transaction: {error}"))?;
    Ok(notices)
}

fn append_app_diagnostic(
    log_dir: &std::path::Path,
    component: &str,
    message: &str,
) -> Result<(), String> {
    use std::io::Write;

    std::fs::create_dir_all(log_dir).map_err(|error| format!("Could not create diagnostic directory: {error}"))?;
    let log_path = log_dir.join("app-diagnostics.log");
    if std::fs::metadata(&log_path)
        .map(|metadata| metadata.len() > 1_048_576)
        .unwrap_or(false)
    {
        let rotated_path = log_dir.join("app-diagnostics.log.1");
        if rotated_path.exists() {
            std::fs::remove_file(&rotated_path)
                .map_err(|error| format!("Could not remove previous diagnostic log: {error}"))?;
        }
        std::fs::rename(&log_path, &rotated_path)
            .map_err(|error| format!("Could not rotate diagnostic log: {error}"))?;
    }

    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .and_then(|mut file| writeln!(file, "{} [{}] {}", now_unix(), component, message))
        .map_err(|error| format!("Could not append diagnostic log: {error}"))
}

fn log_app_diagnostic(app: &AppHandle, component: &str, message: &str) {
    match app.path().app_data_dir() {
        Ok(log_dir) => {
            if let Err(error) = append_app_diagnostic(&log_dir, component, message) {
                eprintln!("Tick Note diagnostic logging failed: {error}; original: [{component}] {message}");
            }
        }
        Err(error) => {
            eprintln!("Tick Note diagnostic directory unavailable: {error}; original: [{component}] {message}");
        }
    }
}

fn start_reminder_scheduler(app: AppHandle) {
    std::thread::spawn(move || loop {
        let state = app.state::<storage::DbState>();
        let due_notices = match state.0.lock() {
            Ok(mut connection) => match collect_due_reminder_notices(&mut connection, now_unix()) {
                Ok(notices) => notices,
                Err(error) => {
                    log_app_diagnostic(&app, "reminder-scheduler", &format!("Database transition failed: {error}"));
                    Vec::new()
                }
            },
            Err(error) => {
                log_app_diagnostic(&app, "reminder-scheduler", &format!("Could not lock database: {error}"));
                Vec::new()
            }
        };

        for notice in due_notices {
            use tauri_plugin_notification::NotificationExt;
            let state = app.state::<storage::DbState>();
            // Keep the database lock from the final eligibility check through
            // notification delivery and popup creation. A concurrent completion or
            // cancellation then happens either before this check or after delivery.
            let _delivered = if let Ok(mut connection) = state.0.lock() {
                let eligible = match reminder_notice_is_eligible(&connection, &notice.task_id, &notice.execution_id) {
                    Ok(eligible) => Some(eligible),
                    Err(error) => {
                        log_app_diagnostic(
                            &app,
                            "reminder-scheduler",
                            &format!("Could not recheck eligibility for execution {}: {error}", notice.execution_id),
                        );
                        if let Err(persist_error) = persist_reminder_eligibility_check_failure(
                            &mut connection,
                            &notice.execution_id,
                            notice.attempt_count,
                            now_unix(),
                        ) {
                            log_app_diagnostic(
                                &app,
                                "reminder-scheduler",
                                &format!("Could not finalize eligibility-check failure for execution {}: {persist_error}", notice.execution_id),
                            );
                        }
                        None
                    }
                };
                match eligible {
                    None => false,
                    Some(false) => {
                        if let Err(error) = persist_inactive_reminder_suppression(
                            &mut connection,
                            &notice.execution_id,
                            now_unix(),
                        ) {
                            log_app_diagnostic(
                                &app,
                                "reminder-scheduler",
                                &format!("Could not atomically suppress execution {}: {error}", notice.execution_id),
                            );
                        }
                        false
                    }
                    Some(true) => {
                        let delivered = app.notification().builder()
                            .title("Tick Note · 任务提醒")
                            .body(notice.title.clone())
                            .extra("task_id", notice.task_id.clone())
                            .extra("execution_id", notice.execution_id.clone())
                            .show()
                            .is_ok();
                        let status = if delivered { "delivered" } else if notice.attempt_count >= 3 { "failed" } else { "pending" };
                        let error = if delivered { None } else { Some("notification_delivery_failed") };
                        let snooze_status = if delivered {
                            Some("delivered")
                        } else if notice.attempt_count >= 3 {
                            Some("failed")
                        } else {
                            None
                        };
                        if let Err(persist_error) = persist_reminder_delivery_result(
                            &mut connection,
                            &notice.execution_id,
                            status,
                            error,
                            now_unix(),
                            snooze_status,
                        ) {
                            log_app_diagnostic(
                                &app,
                                "reminder-scheduler",
                                &format!("Could not atomically persist delivery result for execution {}: {persist_error}", notice.execution_id),
                            );
                        }

                        // Keep the database lock until the popup exists. Restore
                        // takes the same lock before enumerating windows, so it
                        // cannot miss a popup created by an in-flight delivery.
                        if delivered && notice.attempt_count == 1 {
                            if let Err(error) = app.emit("reminder-fired", notice.clone()) {
                                log_app_diagnostic(
                                    &app,
                                    "reminder-ui-event",
                                    &format!("Could not emit fired event for reminder {} execution {}: {error}", notice.reminder_id, notice.execution_id),
                                );
                            }
                            show_reminder_popup(&app, &notice);
                        }
                        delivered
                    }
                }
            } else {
                log_app_diagnostic(&app, "reminder-scheduler", "Could not lock database for final reminder delivery check");
                false
            };
            if let Err(error) = app.emit("reminder-delivery-status", notice.clone()) {
                log_app_diagnostic(
                    &app,
                    "reminder-ui-event",
                    &format!("Could not emit delivery status for reminder {} execution {}: {error}", notice.reminder_id, notice.execution_id),
                );
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(5));
    });
}
fn task_id_from_notification_extra(
    extra: &std::collections::HashMap<String, serde_json::Value>,
) -> Option<String> {
    extra
        .get("task_id")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|task_id| !task_id.is_empty())
        .map(str::to_owned)
}

fn execution_id_from_notification_extra(
    extra: &std::collections::HashMap<String, serde_json::Value>,
) -> Option<String> {
    extra
        .get("execution_id")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|execution_id| !execution_id.is_empty())
        .map(str::to_owned)
}

fn task_can_receive_reminder_navigation(
    connection: &rusqlite::Connection,
    task_id: &str,
) -> rusqlite::Result<bool> {
    let query = format!(
        "SELECT EXISTS(
            SELECT 1 FROM tasks t
            WHERE t.id = ?1 AND {}
        )",
        reminder_task_eligibility_predicate("t"),
    );
    connection.query_row(&query, params![task_id], |row| row.get(0))
}

fn validate_reminder_execution_for_task(
    connection: &rusqlite::Connection,
    task_id: &str,
    execution_id: &str,
) -> Result<(), String> {
    let query = format!(
        "SELECT EXISTS(
            SELECT 1
            FROM reminder_executions e
            JOIN reminders r ON r.id = e.reminder_id
            JOIN tasks t ON t.id = r.task_id
            WHERE e.id = ?1 AND r.task_id = ?2
              AND e.delivery_status IN ('pending', 'delivered')
              AND {}
        )",
        reminder_task_eligibility_predicate("t"),
    );
    let current: bool = connection
        .query_row(&query, params![execution_id, task_id], |row| row.get(0))
        .map_err(|error| format!("Could not validate reminder execution {execution_id}: {error}"))?;
    if !current {
        return Err("This reminder is no longer associated with an active task".to_string());
    }
    Ok(())
}

#[tauri::command]
fn open_task_from_reminder(
    app: AppHandle,
    db: State<'_, storage::DbState>,
    task_id: String,
    execution_id: String,
) -> Result<(), String> {
    // Keep the database lock until navigation has been emitted. Backup restore
    // uses the same lock while replacing the database and invalidating old
    // reminder popups; releasing it after validation would allow a restore to
    // replace the execution before this stale popup navigates to a reused task ID.
    let connection = db.0.lock().map_err(|error| error.to_string())?;
    validate_reminder_execution_for_task(&connection, &task_id, &execution_id)?;
    show_management_center(app.clone())?;
    app.emit("navigate-task", task_id).map_err(|e| e.to_string())
}

#[tauri::command]
fn complete_task_from_reminder(
    db: State<'_, storage::DbState>,
    task_id: String,
    execution_id: String,
) -> Result<(), String> {
    let now = now_unix();
    let mut connection = db.0.lock().map_err(|error| error.to_string())?;
    let tx = connection.transaction().map_err(|error| error.to_string())?;
    validate_reminder_execution_for_task(&tx, &task_id, &execution_id)?;
    update_task_status_record(&tx, &task_id, "completed", Some(now), now)?;
    tx.execute(
        "INSERT INTO task_events (id, task_id, event_type, occurred_at, payload_json)
         VALUES (?1, ?2, 'status_changed', ?3, ?4)",
        params![
            uuid::Uuid::new_v4().to_string(),
            task_id,
            now,
            serde_json::json!({"status": "completed", "source": "reminder"}).to_string()
        ],
    ).map_err(|error| error.to_string())?;
    deactivate_task_reminders(&tx, &task_id, now, "task_inactive")?;
    tx.commit().map_err(|error| error.to_string())
}

#[tauri::command]
fn close_current_window(window: tauri::WebviewWindow) -> Result<(), String> {
    window.close().map_err(|e| e.to_string())
}

fn show_reminder_popup(app: &AppHandle, notice: &ReminderNotice) {
    let label = format!("reminder-{}-{}", notice.reminder_id, notice.execution_id);
    if let Some(existing) = app.get_webview_window(&label) {
        if let Err(error) = existing.show() {
            log_app_diagnostic(
                app,
                "reminder-popup",
                &format!("Could not show popup for reminder {} execution {}: {error}", notice.reminder_id, notice.execution_id),
            );
        }
        if let Err(error) = existing.set_focus() {
            log_app_diagnostic(
                app,
                "reminder-popup",
                &format!("Could not focus popup for reminder {} execution {}: {error}", notice.reminder_id, notice.execution_id),
            );
        }
        return;
    }
    if let Err(error) = WebviewWindowBuilder::new(
        app,
        &label,
        WebviewUrl::App(format!("index.html?surface=reminder&id={}&execution_id={}", notice.task_id, notice.execution_id).into()),
    )
    .title("Tick Note · 任务提醒")
    .inner_size(430.0, 250.0)
    .min_inner_size(360.0, 230.0)
    .center()
    .decorations(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .resizable(false)
    .visible(true)
    .build() {
        log_app_diagnostic(
            app,
            "reminder-popup",
            &format!(
                "Could not build popup for reminder {} execution {} task {}: {error}",
                notice.reminder_id, notice.execution_id, notice.task_id,
            ),
        );
    }
}

#[cfg(windows)]
fn replace_backup_file(
    temporary: &std::path::Path,
    destination: &std::path::Path,
) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    let temporary: Vec<u16> = temporary.as_os_str().encode_wide().chain(Some(0)).collect();
    let destination: Vec<u16> = destination.as_os_str().encode_wide().chain(Some(0)).collect();
    let succeeded = unsafe {
        MoveFileExW(
            temporary.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if succeeded == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}

#[cfg(not(windows))]
fn replace_backup_file(
    temporary: &std::path::Path,
    destination: &std::path::Path,
) -> Result<(), String> {
    std::fs::rename(temporary, destination).map_err(|error| error.to_string())
}

fn verify_foreign_key_integrity(
    connection: &rusqlite::Connection,
    context: &str,
) -> Result<(), String> {
    let mut statement = connection.prepare("PRAGMA foreign_key_check")
        .map_err(|error| format!("{context} foreign-key check could not run: {error}"))?;
    let rows = statement.query_map([], |row| {
        let table: String = row.get(0)?;
        let rowid: Option<i64> = row.get(1)?;
        let parent: String = row.get(2)?;
        let constraint: i64 = row.get(3)?;
        Ok(format!(
            "table={table}, rowid={}, parent={parent}, constraint={constraint}",
            rowid.map(|value| value.to_string()).unwrap_or_else(|| "NULL".to_string())
        ))
    }).map_err(|error| format!("{context} foreign-key check failed: {error}"))?;
    let violations = rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|error| format!("{context} foreign-key check failed: {error}"))?;
    if !violations.is_empty() {
        return Err(format!(
            "{context} foreign-key check found {} violation(s): {}",
            violations.len(),
            violations.join("; ")
        ));
    }
    Ok(())
}

fn verify_backup_file(path: &std::path::Path) -> Result<(), String> {
    let backup = rusqlite::Connection::open(path).map_err(|e| e.to_string())?;
    let integrity: String = backup.query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(|e| e.to_string())?;
    if integrity != "ok" {
        return Err(format!("Backup integrity check failed: {integrity}"));
    }
    verify_foreign_key_integrity(&backup, "Backup")?;
    let version: i64 = backup.query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|e| e.to_string())?;
    if version != storage::CURRENT_SCHEMA_VERSION {
        return Err(format!("Backup schema version mismatch: {version}"));
    }
    Ok(())
}

fn write_backup_atomically(
    connection: &rusqlite::Connection,
    destination: &std::path::Path,
) -> Result<(), String> {
    if destination.is_dir() {
        return Err("Backup destination must be a file, not a directory".to_string());
    }
    let parent = destination.parent()
        .filter(|value| !value.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let file_name = destination.file_name()
        .ok_or_else(|| "Backup destination must include a file name".to_string())?
        .to_string_lossy();
    let token = uuid::Uuid::new_v4().to_string();
    let temporary = parent.join(format!(".{file_name}.{token}.tmp"));
    let temporary_sql_path = temporary.to_string_lossy().to_string();

    if let Err(error) = connection.execute("VACUUM INTO ?1", params![temporary_sql_path]) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error.to_string());
    }
    if let Err(error) = verify_backup_file(&temporary) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }

    if let Err(error) = replace_backup_file(&temporary, destination) {
        let _ = std::fs::remove_file(&temporary);
        return Err(format!("Could not atomically replace the backup: {error}"));
    }
    Ok(())
}

#[tauri::command]
fn backup_database(db: State<'_, storage::DbState>, destination: String) -> Result<(), String> {
    let requested_path = std::path::PathBuf::from(destination);
    let absolute_path = if requested_path.is_absolute() {
        requested_path
    } else {
        std::env::current_dir().map_err(|e| e.to_string())?.join(requested_path)
    };
    let parent = absolute_path.parent()
        .ok_or_else(|| "Backup destination must include a parent directory".to_string())?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let canonical_parent = std::fs::canonicalize(parent).map_err(|e| e.to_string())?;
    let file_name = absolute_path.file_name()
        .ok_or_else(|| "Backup destination must include a file name".to_string())?;
    let path = canonical_parent.join(file_name);
    let live_path = std::fs::canonicalize(&db.1).unwrap_or_else(|_| db.1.clone());
    if path == live_path {
        return Err("Backup destination cannot be the live database".to_string());
    }
    let connection = db.0.lock().map_err(|e| e.to_string())?;
    write_backup_atomically(&connection, &path)
}

fn restore_database_connection(
    source: &rusqlite::Connection,
    destination: &mut rusqlite::Connection,
) -> Result<(), String> {
    let integrity: String = source.query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(|e| e.to_string())?;
    if integrity != "ok" {
        return Err(format!("Backup integrity check failed: {integrity}"));
    }
    verify_foreign_key_integrity(source, "Backup")?;
    let version: i64 = source.query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|e| e.to_string())?;
    if version < 1 || version > storage::CURRENT_SCHEMA_VERSION {
        return Err(format!("Unsupported backup schema version: {version}"));
    }

    // Normalize an older backup in memory so restore upgrades it without
    // modifying the user's original backup file.
    let mut normalized_source = rusqlite::Connection::open_in_memory()
        .map_err(|e| e.to_string())?;
    {
        let backup = rusqlite::backup::Backup::new(source, &mut normalized_source)
            .map_err(|e| e.to_string())?;
        backup.run_to_completion(5, std::time::Duration::from_millis(250), None)
            .map_err(|e| e.to_string())?;
    }
    normalized_source.pragma_update(None, "foreign_keys", "ON")
        .map_err(|e| e.to_string())?;
    storage::migrate(&normalized_source).map_err(|e| e.to_string())?;

    let normalized_integrity: String = normalized_source
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(|e| e.to_string())?;
    if normalized_integrity != "ok" {
        return Err(format!("Migrated backup integrity check failed: {normalized_integrity}"));
    }
    verify_foreign_key_integrity(&normalized_source, "Migrated backup")?;
    let normalized_version: i64 = normalized_source
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|e| e.to_string())?;
    if normalized_version != storage::CURRENT_SCHEMA_VERSION {
        return Err(format!("Unsupported backup schema version: {normalized_version}"));
    }

    {
        let backup = rusqlite::backup::Backup::new(&normalized_source, destination)
            .map_err(|e| e.to_string())?;
        backup.run_to_completion(5, std::time::Duration::from_millis(250), None)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(windows)]
fn windows_file_identity(path: &std::path::Path) -> Result<(u32, u64), String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };

    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut information = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
    let succeeded = unsafe {
        GetFileInformationByHandle(file.as_raw_handle() as _, information.as_mut_ptr())
    };
    if succeeded == 0 {
        return Err(format!(
            "Unable to identify restore source file: {}",
            std::io::Error::last_os_error()
        ));
    }

    let information = unsafe { information.assume_init() };
    let file_index = (u64::from(information.nFileIndexHigh) << 32)
        | u64::from(information.nFileIndexLow);
    Ok((information.dwVolumeSerialNumber, file_index))
}

fn ensure_restore_source_is_not_live_database(
    source: &std::path::Path,
    live_database: &std::path::Path,
) -> Result<std::path::PathBuf, String> {
    let canonical_source = std::fs::canonicalize(source).map_err(|e| e.to_string())?;
    let canonical_live = std::fs::canonicalize(live_database).map_err(|e| e.to_string())?;
    if canonical_source == canonical_live {
        return Err("Cannot restore from the active database file".to_string());
    }

    #[cfg(unix)]
    {
        let source_metadata = std::fs::metadata(&canonical_source).map_err(|e| e.to_string())?;
        let live_metadata = std::fs::metadata(&canonical_live).map_err(|e| e.to_string())?;
        use std::os::unix::fs::MetadataExt;
        if source_metadata.dev() == live_metadata.dev()
            && source_metadata.ino() == live_metadata.ino()
        {
            return Err("Cannot restore from the active database file".to_string());
        }
    }

    #[cfg(windows)]
    {
        let source_identity = windows_file_identity(&canonical_source)?;
        let live_identity = windows_file_identity(&canonical_live)?;
        if source_identity == live_identity {
            return Err("Cannot restore from the active database file".to_string());
        }
    }

    Ok(canonical_source)
}

#[derive(Serialize)]
struct BackupRestoreResult {
    warnings: Vec<String>,
}

fn is_reminder_popup_window(label: &str) -> bool {
    label.starts_with("reminder-")
}

fn ensure_note_windows_hidden(
    visibility_results: impl IntoIterator<Item = Result<bool, String>>,
) -> Result<(), String> {
    for visibility in visibility_results {
        match visibility {
            Ok(true) => {
                return Err("恢复备份前，请先隐藏所有桌面便签，避免覆盖尚未保存的内容。".to_string());
            }
            Ok(false) => {}
            Err(error) => {
                return Err(format!(
                    "无法确认桌面便签窗口是否全部隐藏，已取消备份恢复：{error}"
                ));
            }
        }
    }
    Ok(())
}

#[tauri::command]
async fn restore_database(app: AppHandle, db: State<'_, storage::DbState>, source_path: String) -> Result<BackupRestoreResult, String> {
    let path = std::path::PathBuf::from(source_path);
    if !path.is_file() { return Err("Backup file does not exist".to_string()); }
    let safe_source = ensure_restore_source_is_not_live_database(&path, &db.1)?;
    let source = rusqlite::Connection::open(&safe_source).map_err(|e| e.to_string())?;

    // Serialize window enumeration with reminder delivery. The scheduler keeps
    // this same database lock until it has created any popup for a delivered notice.
    let mut destination = db.0.lock().map_err(|e| e.to_string())?;
    let windows = app.webview_windows();
    let note_windows: Vec<_> = windows.values()
        .filter(|window| window.label().starts_with("note-"))
        .cloned()
        .collect();
    // Reminder popups are snapshots of a particular execution. Keep their
    // handles so they can be invalidated after a successful database restore.
    let reminder_windows: Vec<_> = windows.into_values()
        .filter(|window| is_reminder_popup_window(window.label()))
        .collect();
    ensure_note_windows_hidden(
        note_windows.iter().map(|window| window.is_visible().map_err(|error| error.to_string()))
    )?;

    restore_database_connection(&source, &mut destination)?;
    drop(destination);

    // Existing reminder popups refer to execution IDs from the old database.
    // Destroy them so stale actions cannot target records replaced by this restore.
    let mut recovery_failures = Vec::new();
    for window in reminder_windows {
        let label = window.label().to_string();
        if let Err(error) = window.destroy() {
            recovery_failures.push((label, error.to_string()));
        }
    }

    // Existing hidden note webviews still hold their pre-restore content in memory.
    // Destroy them so a later reopen always reads the restored database.
    for window in note_windows {
        let label = window.label().to_string();
        if let Err(error) = window.destroy() {
            recovery_failures.push((label, error.to_string()));
        }
    }
    if let Err(error) = restore_note_windows(&app).await {
        recovery_failures.push(("note-window recreation".to_string(), error));
    }
    let warnings = if recovery_failures.is_empty() {
        Vec::new()
    } else {
        vec![format!(
            "便签窗口清理/重建过程中发生错误：{}",
            format_note_window_recovery_failures(&recovery_failures),
        )]
    };
    Ok(BackupRestoreResult { warnings })
}

fn handle_autostart_registry_read<T>(
    key_result: std::io::Result<T>,
    read_value: impl FnOnce(T) -> std::io::Result<String>,
) -> Result<bool, String> {
    let key = match key_result {
        Ok(key) => key,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => {
            return Err(format!("Failed to open Tick Note startup registry key: {error}"));
        }
    };

    match read_value(key) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("Failed to read Tick Note startup registry value: {error}")),
    }
}


#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct GlobalShortcutSettings {
    open_manager: String,
    new_note: String,
}

impl Default for GlobalShortcutSettings {
    fn default() -> Self {
        Self {
            open_manager: "Control+Alt+KeyN".to_string(),
            new_note: "Control+Alt+Shift+KeyN".to_string(),
        }
    }
}

const GLOBAL_SHORTCUT_SETTINGS_KEY: &str = "global_shortcuts";

fn parse_global_shortcut(value: &str) -> Result<tauri_plugin_global_shortcut::Shortcut, String> {
    use std::str::FromStr;
    let shortcut = tauri_plugin_global_shortcut::Shortcut::from_str(value.trim())
        .map_err(|error| format!("快捷键格式无效：{error}"))?;
    if shortcut.mods.is_empty() {
        return Err("全局快捷键至少需要一个修饰键（Ctrl、Alt、Shift 或 Win）".to_string());
    }
    Ok(shortcut)
}

fn normalize_global_shortcut_settings(
    settings: GlobalShortcutSettings,
) -> Result<(GlobalShortcutSettings, tauri_plugin_global_shortcut::Shortcut, tauri_plugin_global_shortcut::Shortcut), String> {
    let open_manager = parse_global_shortcut(&settings.open_manager)?;
    let new_note = parse_global_shortcut(&settings.new_note)?;
    if open_manager == new_note {
        return Err("打开管理中心和新建便签不能使用相同的快捷键".to_string());
    }
    Ok((
        GlobalShortcutSettings {
            open_manager: open_manager.to_string(),
            new_note: new_note.to_string(),
        },
        open_manager,
        new_note,
    ))
}

fn load_global_shortcut_settings(
    connection: &rusqlite::Connection,
) -> Result<GlobalShortcutSettings, String> {
    let value: Option<String> = connection.query_row(
        "SELECT value FROM app_settings WHERE key = ?1",
        params![GLOBAL_SHORTCUT_SETTINGS_KEY],
        |row| row.get(0),
    ).optional().map_err(|error| format!("读取快捷键设置失败：{error}"))?;
    let settings = match value {
        Some(value) => serde_json::from_str::<GlobalShortcutSettings>(&value)
            .unwrap_or_else(|_| GlobalShortcutSettings::default()),
        None => GlobalShortcutSettings::default(),
    };
    match normalize_global_shortcut_settings(settings.clone()) {
        Ok((normalized, _, _)) => Ok(normalized),
        Err(_) => Ok(GlobalShortcutSettings::default()),
    }
}

fn save_global_shortcut_settings(
    connection: &rusqlite::Connection,
    settings: &GlobalShortcutSettings,
) -> Result<(), String> {
    let value = serde_json::to_string(settings)
        .map_err(|error| format!("序列化快捷键设置失败：{error}"))?;
    connection.execute(
        "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![GLOBAL_SHORTCUT_SETTINGS_KEY, value, now_unix()],
    ).map_err(|error| format!("保存快捷键设置失败：{error}"))?;
    Ok(())
}

#[tauri::command]
fn get_global_shortcut_settings(
    db: State<'_, storage::DbState>,
) -> Result<GlobalShortcutSettings, String> {
    let connection = db.0.lock().map_err(|error| error.to_string())?;
    load_global_shortcut_settings(&connection)
}

#[tauri::command]
fn set_global_shortcut_settings(
    app: AppHandle,
    db: State<'_, storage::DbState>,
    settings: GlobalShortcutSettings,
) -> Result<GlobalShortcutSettings, String> {
    use tauri_plugin_global_shortcut::GlobalShortcutExt;

    let (settings, new_manager, new_note) = normalize_global_shortcut_settings(settings)?;
    let old_settings = {
        let connection = db.0.lock().map_err(|error| error.to_string())?;
        load_global_shortcut_settings(&connection)?
    };
    let (_, old_manager, old_note) = normalize_global_shortcut_settings(old_settings)?;
    let shortcuts = app.global_shortcut();
    let old_manager_was_registered = shortcuts.is_registered(old_manager);
    let old_note_was_registered = shortcuts.is_registered(old_note);

    if old_manager_was_registered {
        shortcuts.unregister(old_manager)
            .map_err(|error| format!("无法暂时注销旧的管理中心快捷键，设置未更改：{error}"))?;
    }
    if old_note_was_registered {
        if let Err(error) = shortcuts.unregister(old_note) {
            let rollback = if old_manager_was_registered {
                shortcuts.register(old_manager).map(|_| "成功".to_string()).unwrap_or_else(|e| format!("失败（{e}）"))
            } else {
                "原本未注册".to_string()
            };
            return Err(format!("无法暂时注销旧的新建便签快捷键：{error}；管理中心快捷键恢复结果：{rollback}"));
        }
    }

    if let Err(error) = shortcuts.register(new_manager) {
        let restore_manager = if old_manager_was_registered {
            shortcuts.register(old_manager).map(|_| "成功".to_string()).unwrap_or_else(|e| format!("失败（{e}）"))
        } else { "原本未注册".to_string() };
        let restore_note = if old_note_was_registered {
            shortcuts.register(old_note).map(|_| "成功".to_string()).unwrap_or_else(|e| format!("失败（{e}）"))
        } else { "原本未注册".to_string() };
        return Err(format!(
            "管理中心快捷键注册失败：{error}。旧快捷键恢复结果：管理中心={restore_manager}，新建便签={restore_note}"
        ));
    }

    if let Err(error) = shortcuts.register(new_note) {
        let _ = shortcuts.unregister(new_manager);
        let restore_manager = if old_manager_was_registered {
            shortcuts.register(old_manager).map(|_| "成功".to_string()).unwrap_or_else(|e| format!("失败（{e}）"))
        } else { "原本未注册".to_string() };
        let restore_note = if old_note_was_registered {
            shortcuts.register(old_note).map(|_| "成功".to_string()).unwrap_or_else(|e| format!("失败（{e}）"))
        } else { "原本未注册".to_string() };
        return Err(format!(
            "新建便签快捷键注册失败：{error}。旧快捷键恢复结果：管理中心={restore_manager}，新建便签={restore_note}"
        ));
    }

    let persist_result = match db.0.lock() {
        Ok(connection) => save_global_shortcut_settings(&connection, &settings),
        Err(error) => Err(format!("锁定设置数据库失败：{error}")),
    };
    if let Err(error) = persist_result {
        let _ = shortcuts.unregister(new_manager);
        let _ = shortcuts.unregister(new_note);
        let restore_manager = if old_manager_was_registered {
            shortcuts.register(old_manager).map(|_| "成功".to_string()).unwrap_or_else(|e| format!("失败（{e}）"))
        } else { "原本未注册".to_string() };
        let restore_note = if old_note_was_registered {
            shortcuts.register(old_note).map(|_| "成功".to_string()).unwrap_or_else(|e| format!("失败（{e}）"))
        } else { "原本未注册".to_string() };
        return Err(format!(
            "{error}。已尝试恢复旧快捷键：管理中心={restore_manager}，新建便签={restore_note}"
        ));
    }

    Ok(settings)
}

#[cfg(windows)]
#[tauri::command]
fn get_autostart_enabled() -> Result<bool, String> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let current_user = RegKey::predef(HKEY_CURRENT_USER);
    let key = current_user.open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    handle_autostart_registry_read(key, |key| key.get_value::<String, _>("Tick Note"))
}

#[cfg(not(windows))]
#[tauri::command]
fn get_autostart_enabled() -> Result<bool, String> { Ok(false) }

fn handle_autostart_delete_result(result: std::io::Result<()>) -> Result<(), String> {
    match result {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("Failed to remove Tick Note startup entry: {error}")),
    }
}

#[cfg(windows)]
#[tauri::command]
fn set_autostart_enabled(enabled: bool) -> Result<(), String> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let current_user = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = current_user.create_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Run").map_err(|e| e.to_string())?;
    if enabled {
        let executable = std::env::current_exe().map_err(|e| e.to_string())?;
        let command = format!("\"{}\" --background", executable.display());
        key.set_value("Tick Note", &command).map_err(|e| e.to_string())?;
    } else {
        handle_autostart_delete_result(key.delete_value("Tick Note"))?;
    }
    Ok(())
}

#[cfg(not(windows))]
#[tauri::command]
fn set_autostart_enabled(_enabled: bool) -> Result<(), String> {
    Err("Automatic startup is only supported on Windows".to_string())
}

#[tauri::command]
fn set_current_window_pin(
    window: tauri::WebviewWindow,
    db: State<'_, storage::DbState>,
    pinned: bool,
) -> Result<(), String> {
    window.set_always_on_top(pinned).map_err(|e| e.to_string())?;
    if let Some(note_id) = window.label().strip_prefix("note-") {
        let persist_result = (|| -> Result<(), String> {
            let connection = db.0.lock().map_err(|e| e.to_string())?;
            let changed = connection.execute(
                "UPDATE note_windows SET always_on_top = ?1, updated_at = ?2 WHERE note_id = ?3",
                params![pinned, now_unix(), note_id],
            ).map_err(|e| e.to_string())?;
            if changed != 1 {
                return Err("便签窗口状态不存在，无法保存置顶设置".to_string());
            }
            Ok(())
        })();

        if let Err(persist_error) = persist_result {
            return match window.set_always_on_top(!pinned) {
                Ok(()) => Err(persist_error),
                Err(rollback_error) => Err(format!(
                    "{persist_error}; additionally failed to restore native pin state: {rollback_error}"
                )),
            };
        }
    }
    Ok(())
}

#[tauri::command]
fn hide_current_window(
    window: tauri::WebviewWindow,
    db: State<'_, storage::DbState>,
) -> Result<(), String> {
    window.hide().map_err(|e| e.to_string())?;
    if let Some(note_id) = window.label().strip_prefix("note-") {
        let persist_result = (|| -> Result<(), String> {
            let connection = db.0.lock().map_err(|e| e.to_string())?;
            let changed = connection.execute(
                "UPDATE note_windows SET is_hidden = 1, updated_at = ?1 WHERE note_id = ?2",
                params![now_unix(), note_id],
            ).map_err(|e| e.to_string())?;
            if changed != 1 {
                return Err("便签窗口状态不存在，无法保存隐藏状态".to_string());
            }
            Ok(())
        })();

        if let Err(persist_error) = persist_result {
            return match window.show() {
                Ok(()) => Err(persist_error),
                Err(show_error) => Err(format!(
                    "{persist_error}; additionally failed to restore note visibility: {show_error}"
                )),
            };
        }
    }
    Ok(())
}

#[tauri::command]
fn show_current_note_window(
    app: AppHandle,
    window: tauri::WebviewWindow,
    db: State<'_, storage::DbState>,
) -> Result<(), String> {
    let note_id = window.label().strip_prefix("note-")
        .ok_or_else(|| "Only a desktop note window can be shown with this command".to_string())?;
    recover_existing_note_window_position(&window, &app);
    window.show().map_err(|error| format!("Could not show refreshed note window: {error}"))?;
    if let Err(error) = persist_note_window_visible_state(&db, note_id) {
        return Err(rollback_note_window_show(&window, error));
    }
    if let Err(error) = window.set_focus() {
        log_app_diagnostic(
            &app,
            "note-window",
            &format!("Note window {note_id} was shown but could not be focused: {error}"),
        );
    }
    Ok(())
}

fn validate_note_window_geometry(
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    scale_factor: f64,
) -> Result<(), String> {
    if !x.is_finite() || !y.is_finite()
        || !width.is_finite() || !height.is_finite()
        || width <= 0.0 || height <= 0.0
        || !scale_factor.is_finite() || scale_factor <= 0.0
    {
        return Err("Refusing to persist invalid note-window geometry".to_string());
    }
    Ok(())
}

fn save_note_window_geometry(
    connection: &rusqlite::Connection,
    note_id: &str,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    monitor_id: Option<&str>,
    scale_factor: f64,
) -> Result<(), String> {
    validate_note_window_geometry(x, y, width, height, scale_factor)?;
    let changed = connection.execute(
        "UPDATE note_windows SET x = ?1, y = ?2, width = ?3, height = ?4, updated_at = ?5, monitor_id = ?6, scale_factor = ?7 WHERE note_id = ?8",
        params![x, y, width, height, now_unix(), monitor_id, scale_factor, note_id],
    ).map_err(|error| format!("Failed to persist note-window geometry: {error}"))?;
    if changed != 1 {
        return Err(format!("Cannot persist geometry: note-window state for {note_id} was not found"));
    }
    Ok(())
}

fn persist_note_window(window: &tauri::Window) -> Result<(), String> {
    let Some(note_id) = window.label().strip_prefix("note-") else { return Ok(()); };
    let current_monitor = window.current_monitor().map_err(|error| error.to_string())?;
    let scale = match current_monitor.as_ref() {
        Some(monitor) => monitor.scale_factor(),
        None => window.scale_factor().map_err(|error| error.to_string())?,
    };
    let monitor_id = current_monitor.as_ref().and_then(|monitor| monitor.name().cloned());
    // A move/resize event must never replace a valid saved snapshot with defaults or
    // NULLs. Read the complete geometry first, then validate and persist it atomically.
    let position = window.outer_position().map_err(|error| error.to_string())?
        .to_logical::<f64>(scale);
    let size = window.outer_size().map_err(|error| error.to_string())?
        .to_logical::<f64>(scale);
    validate_note_window_geometry(position.x, position.y, size.width, size.height, scale)?;
    let state = window.state::<storage::DbState>();
    let connection = state.0.lock().map_err(|error| format!("Failed to lock database for note-window geometry: {error}"))?;
    save_note_window_geometry(
        &connection,
        note_id,
        position.x,
        position.y,
        size.width,
        size.height,
        monitor_id.as_deref(),
        scale,
    )
}

fn retain_note_window_restore_intent(
    connection: &rusqlite::Connection,
    note_id: &str,
) -> Result<(), String> {
    persist_note_window_visible(connection, note_id)
        .map_err(|error| format!("Failed to preserve note-window restore intent: {error}"))
}

fn list_visible_note_window_ids(connection: &rusqlite::Connection) -> Result<Vec<String>, String> {
    let mut statement = connection.prepare(
        "SELECT n.id FROM notes n JOIN note_windows w ON w.note_id = n.id WHERE n.deleted_at IS NULL AND n.archived_at IS NULL AND w.is_hidden = 0 ORDER BY n.created_at"
    ).map_err(|error| format!("Failed to prepare startup note restore query: {error}"))?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))
        .map_err(|error| format!("Failed to query startup note restore list: {error}"))?;
    let mut note_ids = Vec::new();
    for row in rows {
        note_ids.push(row.map_err(|error| format!("Failed to read startup note restore row: {error}"))?);
    }
    Ok(note_ids)
}

fn format_note_window_recovery_failures(failures: &[(String, String)]) -> String {
    failures.iter()
        .map(|(note_id, error)| format!("{note_id}: {error}"))
        .collect::<Vec<_>>()
        .join("; ")
}

fn spawn_create_note_window(app: AppHandle, note_id: Option<String>, source: &'static str) {
    tauri::async_runtime::spawn(async move {
        if let Err(error) = create_note_window(app.clone(), note_id).await {
            log_app_diagnostic(&app, source, &format!("Could not create a desktop note: {error}"));
        }
    });
}

async fn restore_note_windows(app: &AppHandle) -> Result<(), String> {
    let note_ids = {
        let state = app.state::<storage::DbState>();
        let connection = state.0.lock()
            .map_err(|error| format!("Failed to lock database for note-window restore: {error}"))?;
        list_visible_note_window_ids(&connection)?
    };
    let mut failures = Vec::new();
    for note_id in note_ids {
        if let Err(error) = create_note_window(app.clone(), Some(note_id.clone())).await {
            // Preparation marks the window hidden before attempting native
            // creation. Restore the prior visible preference on failure so a
            // transient startup/backup-recovery error is retried next launch.
            let retry_state = app.state::<storage::DbState>();
            let retry_intent = match retry_state.0.lock() {
                Ok(connection) => retain_note_window_restore_intent(&connection, &note_id),
                Err(lock_error) => Err(format!("Failed to lock database to preserve retry intent: {lock_error}")),
            };
            let detail = match retry_intent {
                Ok(()) => format!("{error}; visibility preference preserved for next startup retry"),
                Err(retry_error) => format!("{error}; additionally, {retry_error}"),
            };
            // One damaged/unavailable note must not prevent other visible notes from restoring.
            failures.push((note_id, detail));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "Failed to restore {} note window(s): {}",
            failures.len(),
            format_note_window_recovery_failures(&failures),
        ))
    }
}

fn show_tasks_center(app: AppHandle) -> Result<(), String> {
    show_management_center(app.clone())?;
    app.emit("navigate-task", ()).map_err(|e| e.to_string())
}

fn show_settings_center(app: AppHandle) -> Result<(), String> {
    show_management_center(app.clone())?;
    app.emit("navigate-settings", ()).map_err(|e| e.to_string())
}

fn persist_note_window_visible(
    connection: &rusqlite::Connection,
    note_id: &str,
) -> Result<(), String> {
    let changed = connection.execute(
        "UPDATE note_windows SET is_hidden = 0, updated_at = ?1 WHERE note_id = ?2",
        params![now_unix(), note_id],
    ).map_err(|error| format!("Failed to persist note-window visibility: {error}"))?;
    if changed != 1 {
        return Err(format!("Cannot show note window: state for {note_id} was not found"));
    }
    Ok(())
}

fn determine_bulk_note_visibility(
    visibility_results: impl IntoIterator<Item = Result<bool, String>>,
) -> Result<bool, String> {
    let mut any_visible = false;
    for visibility in visibility_results {
        match visibility {
            Ok(true) => any_visible = true,
            Ok(false) => {}
            Err(error) => {
                return Err(format!("无法确认全部便签窗口的可见状态：{error}"));
            }
        }
    }
    Ok(any_visible)
}

fn toggle_all_note_windows(app: &AppHandle) {
    let windows: Vec<_> = app.webview_windows().into_values()
        .filter(|window| window.label().starts_with("note-"))
        .collect();
    let should_hide = match determine_bulk_note_visibility(
        windows.iter().map(|window| window.is_visible().map_err(|error| error.to_string()))
    ) {
        Ok(should_hide) => should_hide,
        Err(error) => {
            log_app_diagnostic(app, "tray-note-windows", &format!("Aborted bulk visibility toggle: {error}"));
            return;
        }
    };

    if should_hide {
        // Let each Vue surface flush its debounced edit before the native window hides.
        // The individual hide command updates the persisted hidden flag only after save succeeds.
        for window in windows {
            if let Err(error) = window.emit("request-hide-note-window", ()) {
                log_app_diagnostic(app, "tray-note-windows", &format!("Failed to request note hide: {error}"));
            }
        }
        return;
    }

    for window in windows {
        // The frontend acknowledges only after its asynchronous SQLite refresh
        // succeeds. It then invokes show_current_note_window, which owns the
        // native show + persisted visibility transition.
        if let Err(error) = window.emit("refresh-note-window", ()) {
            log_app_diagnostic(
                app,
                "tray-note-windows",
                &format!("Refused to show {} because refresh could not be requested: {error}", window.label()),
            );
        }
    }
}

#[tauri::command]
fn show_management_center(app: AppHandle) -> Result<(), String> {
    let window = app.get_webview_window("manager").ok_or("Management window is not available")?;
    window.show().map_err(|e| e.to_string())?;
    window.unminimize().map_err(|e| e.to_string())?;
    window.set_focus().map_err(|e| e.to_string())
}

fn startup_initialization_error(
    context: &str,
    error: impl std::fmt::Display,
) -> std::io::Error {
    std::io::Error::other(format!("{context}: {error}"))
}

fn is_background_launch(args: &[String]) -> bool {
    args.iter().any(|argument| argument == "--background")
}

#[cfg(test)]
mod startup_visibility_tests {
    use super::is_background_launch;

    #[test]
    fn detects_background_launch_argument() {
        let args = vec!["tick-note.exe".to_string(), "--background".to_string()];
        assert!(is_background_launch(&args));
    }

    #[test]
    fn normal_launch_does_not_match_background_argument_substrings() {
        let args = vec![
            "tick-note.exe".to_string(),
            "--background=false".to_string(),
            "--open".to_string(),
        ];
        assert!(!is_background_launch(&args));
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            if let Err(error) = show_management_center(app.clone()) {
                log_app_diagnostic(app, "single-instance", &format!("Could not activate existing management center: {error}"));
            }
        }))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let app_data_dir = app.path().app_data_dir().map_err(|error| {
                startup_initialization_error("Unable to resolve Tick Note app data directory", error)
            })?;
            std::fs::create_dir_all(&app_data_dir).map_err(|error| {
                startup_initialization_error("Unable to create Tick Note app data directory", error)
            })?;
            let db_path = app_data_dir.join("tick-note.sqlite");
            let connection = storage::open(&db_path).map_err(|error| {
                startup_initialization_error("Unable to initialize Tick Note database", error)
            })?;
            app.manage(storage::DbState(std::sync::Mutex::new(connection), db_path));

            use tauri_plugin_notification::NotificationExt;
            let notification_app = app.handle().clone();
            app.handle().notification().on_action(move |action| {
                if action.action_id() != "tap" {
                    return;
                }
                let Some(notification) = action.notification() else {
                    return;
                };
                let Some(task_id) = task_id_from_notification_extra(notification.extra()) else {
                    return;
                };
                let Some(execution_id) = execution_id_from_notification_extra(notification.extra()) else {
                    return;
                };
                if let Err(error) = open_task_from_reminder(
                    notification_app.clone(),
                    notification_app.state::<storage::DbState>(),
                    task_id.clone(),
                    execution_id,
                ) {
                    log_app_diagnostic(
                        &notification_app,
                        "notification-navigation",
                        &format!("Could not open task {task_id} from notification: {error}"),
                    );
                }
            })?;

            use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
            let initial_shortcuts = {
                let state = app.state::<storage::DbState>();
                let settings = match state.0.lock() {
                    Ok(connection) => load_global_shortcut_settings(&connection)
                        .unwrap_or_else(|error| {
                            log_app_diagnostic(app.handle(), "global-shortcut", &format!("Could not load saved shortcuts; using defaults: {error}"));
                            GlobalShortcutSettings::default()
                        }),
                    Err(error) => {
                        log_app_diagnostic(app.handle(), "global-shortcut", &format!("Could not lock settings database; using default shortcuts: {error}"));
                        GlobalShortcutSettings::default()
                    }
                };
                settings
            };
            let (initial_settings, initial_manager, initial_note) =
                normalize_global_shortcut_settings(initial_shortcuts).unwrap_or_else(|error| {
                    log_app_diagnostic(app.handle(), "global-shortcut", &format!("Saved shortcuts are invalid; using defaults: {error}"));
                    let defaults = GlobalShortcutSettings::default();
                    let (settings, manager, note) = normalize_global_shortcut_settings(defaults.clone())
                        .expect("built-in default shortcuts must be valid");
                    (settings, manager, note)
                });
            let _ = initial_settings;
            app.handle().plugin(
                tauri_plugin_global_shortcut::Builder::new()
                    .with_handler(move |app, shortcut, event| {
                        if event.state() != ShortcutState::Pressed {
                            return;
                        }
                        let action = {
                            let state = app.state::<storage::DbState>();
                            let settings = state.0.lock().ok()
                                .and_then(|connection| load_global_shortcut_settings(&connection).ok())
                                .unwrap_or_default();
                            let manager = parse_global_shortcut(&settings.open_manager).ok();
                            let new_note = parse_global_shortcut(&settings.new_note).ok();
                            if new_note.as_ref() == Some(shortcut) {
                                Some("new-note")
                            } else if manager.as_ref() == Some(shortcut) {
                                Some("open-manager")
                            } else {
                                None
                            }
                        };
                        match action {
                            Some("new-note") => {
                                spawn_create_note_window(app.clone(), None, "global-shortcut");
                            }
                            Some("open-manager") => {
                                if let Err(error) = show_management_center(app.clone()) {
                                    log_app_diagnostic(app, "global-shortcut", &format!("Could not open the management center: {error}"));
                                }
                            }
                            _ => {}
                        }
                    })
                    .build(),
            )?;
            if let Err(error) = app.global_shortcut().register(initial_manager) {
                log_app_diagnostic(app.handle(), "global-shortcut", &format!("Could not register management-center shortcut {}: {error}", initial_manager));
            }
            if let Err(error) = app.global_shortcut().register(initial_note) {
                log_app_diagnostic(app.handle(), "global-shortcut", &format!("Could not register new-note shortcut {}: {error}", initial_note));
            }

            let open_item = MenuItem::with_id(app, "open", "打开管理中心", true, None::<&str>)?;
            let tasks_item = MenuItem::with_id(app, "tasks", "打开任务中心", true, None::<&str>)?;
            let new_item = MenuItem::with_id(app, "new-note", "新建便签", true, None::<&str>)?;
            let toggle_notes_item = MenuItem::with_id(app, "toggle-notes", "显示 / 隐藏全部便签", true, None::<&str>)?;
            let settings_item = MenuItem::with_id(app, "settings", "设置", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "退出 Tick Note", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open_item, &tasks_item, &new_item, &toggle_notes_item, &settings_item, &quit_item])?;

            TrayIconBuilder::new()
                .icon(app.default_window_icon().cloned().expect("Default application icon is configured"))
                .tooltip("Tick Note")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open" => {
                        if let Err(error) = show_management_center(app.clone()) {
                            log_app_diagnostic(app, "tray-menu", &format!("Could not open management center: {error}"));
                        }
                    }
                    "tasks" => {
                        if let Err(error) = show_tasks_center(app.clone()) {
                            log_app_diagnostic(app, "tray-menu", &format!("Could not open task center: {error}"));
                        }
                    }
                    "new-note" => {
                        spawn_create_note_window(app.clone(), None, "tray-menu");
                    }
                    "toggle-notes" => toggle_all_note_windows(app),
                    "settings" => {
                        if let Err(error) = show_settings_center(app.clone()) {
                            log_app_diagnostic(app, "tray-menu", &format!("Could not open settings: {error}"));
                        }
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
                        if let Err(error) = show_management_center(tray.app_handle().clone()) {
                            log_app_diagnostic(tray.app_handle(), "tray-click", &format!("Could not open management center from tray click: {error}"));
                        }
                    }
                })
                .build(app)?;

            let startup_app = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                if let Err(error) = restore_note_windows(&startup_app).await {
                    log_app_diagnostic(&startup_app, "note-window-restore", &format!("Startup note-window restore failed: {error}"));
                }
            });
            let startup_args: Vec<String> = std::env::args().collect();
            if !is_background_launch(&startup_args) {
                if let Err(error) = show_management_center(app.handle().clone()) {
                    log_app_diagnostic(app.handle(), "startup", &format!("Could not show management center after interactive startup: {error}"));
                }
            }
            start_reminder_scheduler(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            create_note_window,
            save_note,
            update_note_appearance,
            list_notes,
            list_note_tag_links,
            update_note_organization,
            soft_delete_note,
            list_deleted_notes,
            restore_note,
            permanently_delete_note,
            get_note_window_state,
            set_note_display_mode,
            create_task,
            create_task_with_reminder,
            get_task,
            list_note_tasks,
            list_categories,
            create_category,
            delete_category,
            list_tags,
            create_tag,
            rename_tag,
            delete_tag,
            list_task_tag_links,
            list_tasks,
            update_task_status,
            update_task_details,
            soft_delete_task,
            list_deleted_tasks,
            restore_task,
            permanently_delete_task,
            open_task_from_reminder,
            complete_task_from_reminder,
            snooze_reminder_occurrence,
            close_current_window,
            get_dashboard_stats,
            get_historical_task_analytics,
            create_reminder,
            list_reminders,
            set_reminder_enabled,
            update_reminder_schedule,
            delete_reminder,
            backup_database,
            restore_database,
            get_autostart_enabled,
            set_autostart_enabled,
            get_global_shortcut_settings,
            set_global_shortcut_settings,
            set_current_window_pin,
            hide_current_window,
            show_current_note_window,
            show_management_center
        ])
        .on_window_event(|window, event| {
            if window.label() == "manager" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    if let Err(error) = window.hide() {
                        log_app_diagnostic(
                            window.app_handle(),
                            "manager-lifecycle",
                            &format!("Could not hide management center to tray: {error}"),
                        );
                    }
                }
            } else if window.label().starts_with("note-") {
                match event {
                    WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        if let Err(error) = persist_note_window(window) {
                            log_app_diagnostic(window.app_handle(), "note-window-geometry", &error.to_string());
                        }
                        // Native close (for example Alt+F4) must use the same awaited
                        // save path as the note toolbar and tray bulk-hide action.
                        if let Err(error) = window.emit("request-hide-note-window", ()) {
                            log_app_diagnostic(
                                window.app_handle(),
                                "note-window-close",
                                &format!("Could not deliver save-before-hide request for {}: {error}", window.label()),
                            );
                        }
                    }
                    WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
                        if let Err(error) = persist_note_window(window) {
                            log_app_diagnostic(window.app_handle(), "note-window-geometry", &error.to_string());
                        }
                    }
                    _ => {}
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running Tick Note");
}


#[cfg(test)]
mod global_shortcut_settings_tests {
    use super::*;
    use rusqlite::Connection;

    fn migrated_legacy_settings_connection() -> Connection {
        let connection = Connection::open_in_memory().expect("database should open");
        connection.execute_batch(
            "CREATE TABLE app_settings (
                key TEXT PRIMARY KEY NOT NULL,
                value_json TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );",
        ).expect("legacy settings schema should initialize");
        connection.execute_batch(include_str!("../migrations/0007_app_settings.sql"))
            .expect("legacy settings schema should migrate");
        connection
    }

    #[test]
    fn defaults_are_valid_distinct_global_shortcuts() {
        let (settings, manager, new_note) =
            normalize_global_shortcut_settings(GlobalShortcutSettings::default())
                .expect("built-in defaults should parse");
        assert_eq!(settings.open_manager, "control+alt+KeyN");
        assert_eq!(settings.new_note, "shift+control+alt+KeyN");
        assert_ne!(manager, new_note);
    }

    #[test]
    fn rejects_duplicate_shortcuts() {
        let settings = GlobalShortcutSettings {
            open_manager: "Control+Alt+KeyN".to_string(),
            new_note: "Alt+Control+KeyN".to_string(),
        };
        let error = normalize_global_shortcut_settings(settings)
            .expect_err("duplicate combinations must be rejected");
        assert!(error.contains("不能使用相同"));
    }

    #[test]
    fn rejects_shortcuts_without_a_modifier() {
        let error = parse_global_shortcut("KeyN")
            .expect_err("a bare key must not become a global shortcut");
        assert!(error.contains("至少需要一个修饰键"));
    }

    #[test]
    fn missing_persisted_settings_fall_back_to_defaults() {
        let connection = migrated_legacy_settings_connection();
        let settings = load_global_shortcut_settings(&connection)
            .expect("legacy database without a settings row should use defaults");
        assert_eq!(settings, normalize_global_shortcut_settings(GlobalShortcutSettings::default()).unwrap().0);
    }

    #[test]
    fn legacy_settings_values_survive_schema_migration() {
        let connection = Connection::open_in_memory().expect("database should open");
        connection.execute_batch(
            "CREATE TABLE app_settings (
                key TEXT PRIMARY KEY NOT NULL,
                value_json TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );
            INSERT INTO app_settings (key, value_json, updated_at)
            VALUES ('legacy.preference', '{\"enabled\":true}', 0);",
        ).expect("legacy settings should initialize");

        connection.execute_batch(include_str!("../migrations/0007_app_settings.sql"))
            .expect("legacy settings schema should migrate");

        let (value, updated_at): (String, i64) = connection.query_row(
            "SELECT value, updated_at FROM app_settings WHERE key = 'legacy.preference'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).expect("migrated setting should be readable");
        assert_eq!(value, "{\"enabled\":true}");
        assert_eq!(updated_at, 0, "legacy settings receive a neutral migration timestamp");
    }

    #[test]
    fn malformed_persisted_settings_fall_back_to_defaults() {
        let connection = migrated_legacy_settings_connection();
        connection.execute(
            "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, 1)",
            params![GLOBAL_SHORTCUT_SETTINGS_KEY, "{not-json"],
        ).expect("malformed setting should be inserted");
        assert_eq!(
            load_global_shortcut_settings(&connection).expect("fallback should load"),
            normalize_global_shortcut_settings(GlobalShortcutSettings::default())
                .expect("default shortcuts should normalize")
                .0
        );
    }

    #[test]
    fn persisted_shortcut_settings_round_trip() {
        let connection = migrated_legacy_settings_connection();
        let (settings, _, _) = normalize_global_shortcut_settings(GlobalShortcutSettings {
            open_manager: "Control+Shift+KeyM".to_string(),
            new_note: "Alt+Shift+KeyN".to_string(),
        }).expect("custom shortcuts should parse");
        save_global_shortcut_settings(&connection, &settings)
            .expect("settings should save");
        assert_eq!(
            load_global_shortcut_settings(&connection).expect("settings should load"),
            settings
        );
    }
}

#[cfg(test)]
mod archived_task_read_query_tests {
    use super::{GET_TASK_QUERY, LIST_NOTE_TASKS_QUERY, LIST_REMINDERS_QUERY};
    use crate::storage;
    use rusqlite::params;
    use std::path::Path;

    #[test]
    fn task_detail_note_checklist_and_reminder_queries_exclude_archived_tasks() {
        let connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        connection.execute(
            "INSERT INTO notes (id, title, created_at, updated_at) VALUES ('note', 'Note', 1, 1)",
            [],
        ).expect("note should be inserted");
        connection.execute(
            "INSERT INTO notes (id, title, created_at, updated_at, archived_at) VALUES ('archived-note', 'Archived note', 1, 1, 10)",
            [],
        ).expect("archived note should be inserted");
        connection.execute(
            "INSERT INTO notes (id, title, created_at, updated_at, deleted_at) VALUES ('deleted-note', 'Deleted note', 1, 1, 10)",
            [],
        ).expect("deleted note should be inserted");

        for (id, deleted_at, archived_at) in [
            ("active", None, None),
            ("deleted", Some(10_i64), None),
            ("archived", None, Some(10_i64)),
        ] {
            connection.execute(
                "INSERT INTO tasks (id, title, created_at, updated_at, deleted_at, archived_at)
                 VALUES (?1, ?1, 1, 1, ?2, ?3)",
                params![id, deleted_at, archived_at],
            ).expect("task should be inserted");
            connection.execute(
                "INSERT INTO note_tasks (note_id, task_id, sort_order) VALUES ('note', ?1, 0)",
                params![id],
            ).expect("note-task link should be inserted");
            connection.execute(
                "INSERT INTO reminders (id, task_id, kind, trigger_at, timezone, is_enabled, next_fire_at, created_at, updated_at)
                 VALUES (?1, ?1, 'due_time', 100, 'local', 1, 100, 1, 1)",
                params![id],
            ).expect("reminder should be inserted");
        }

        let active_title: String = connection.query_row(
            GET_TASK_QUERY, params!["active"], |row| row.get(1),
        ).expect("active task should be returned");
        assert_eq!(active_title, "active");
        for id in ["deleted", "archived"] {
            assert!(
                connection.query_row(GET_TASK_QUERY, params![id], |row| row.get::<_, String>(0)).is_err(),
                "{id} task must not be returned by single-task lookup"
            );
        }

        for inactive_note in ["archived-note", "deleted-note"] {
            connection.execute(
                "INSERT INTO note_tasks (note_id, task_id, sort_order) VALUES (?1, 'active', 0)",
                params![inactive_note],
            ).expect("inactive note link should be inserted");
        }

        let note_task_ids: Vec<String> = {
            let mut statement = connection.prepare(LIST_NOTE_TASKS_QUERY).unwrap();
            statement.query_map(params!["note"], |row| row.get(0)).unwrap()
                .collect::<rusqlite::Result<Vec<String>>>().unwrap()
        };
        assert_eq!(note_task_ids, vec!["active"]);
        for inactive_note in ["archived-note", "deleted-note"] {
            let ids: Vec<String> = {
                let mut statement = connection.prepare(LIST_NOTE_TASKS_QUERY).unwrap();
                statement.query_map(params![inactive_note], |row| row.get(0)).unwrap()
                    .collect::<rusqlite::Result<Vec<String>>>().unwrap()
            };
            assert!(ids.is_empty(), "checklist for {inactive_note} must be hidden");
        }

        let reminder_ids: Vec<String> = {
            let mut statement = connection.prepare(LIST_REMINDERS_QUERY).unwrap();
            statement.query_map([], |row| row.get(0)).unwrap()
                .collect::<rusqlite::Result<Vec<String>>>().unwrap()
        };
        assert_eq!(reminder_ids, vec!["active"]);
    }
}

#[cfg(test)]
mod archived_task_edit_tests {
    use super::{update_task_details_record, update_task_status_record};
    use crate::storage;
    use std::path::Path;

    #[test]
    fn task_detail_and_status_updates_reject_inactive_tasks_without_mutation() {
        let connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        for (id, deleted_at, archived_at) in [
            ("active", None, None),
            ("deleted", Some(10_i64), None),
            ("archived", None, Some(10_i64)),
        ] {
            connection.execute(
                "INSERT INTO tasks (id, title, description, status, priority, created_at, updated_at, deleted_at, archived_at)
                 VALUES (?1, 'Original title', 'Original description', 'todo', 2, 1, 1, ?2, ?3)",
                rusqlite::params![id, deleted_at, archived_at],
            ).expect("task fixture should be inserted");
        }

        assert!(update_task_details_record(
            &connection, "active", "Updated", "New description", "in_progress", 3, None, Some(500), 20,
        ).is_ok());
        assert!(update_task_status_record(&connection, "active", "completed", Some(21), 21).is_ok());

        for id in ["deleted", "archived", "missing"] {
            assert!(update_task_details_record(
                &connection, id, "Should not update", "Should not update", "in_progress", 4, None, Some(900), 30,
            ).is_err());
            assert!(update_task_status_record(&connection, id, "completed", Some(31), 31).is_err());
        }

        let (title, description, status, priority, due_at, updated_at): (String, String, String, i64, Option<i64>, i64) =
            connection.query_row(
                "SELECT title, description, status, priority, due_at, updated_at FROM tasks WHERE id = 'archived'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?)),
            ).expect("archived task should remain readable");
        assert_eq!((title.as_str(), description.as_str(), status.as_str()), ("Original title", "Original description", "todo"));
        assert_eq!((priority, due_at, updated_at), (2, None, 1));
        let event_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM task_events WHERE task_id = 'archived'",
            [],
            |row| row.get(0),
        ).expect("event count should be readable");
        assert_eq!(event_count, 0, "rejected task mutations must not append events");
    }
}

#[cfg(test)]
mod task_due_date_reminder_sync_tests {
    use super::update_task_reminder_schedule;
    use crate::storage;
    use rusqlite::params;
    use std::path::Path;

    fn seeded_connection() -> rusqlite::Connection {
        let connection = storage::open(Path::new(":memory:")).unwrap();
        connection.execute(
            "INSERT INTO tasks (id, title, status, due_at, created_at, updated_at)
             VALUES ('task', 'Task', 'todo', 500, 1, 1)",
            [],
        ).unwrap();
        connection.execute(
            "INSERT INTO reminders (id, task_id, kind, trigger_at, lead_minutes, is_enabled, next_fire_at, created_at, updated_at)
             VALUES ('reminder', 'task', 'at_time', 500, 0, 1, 500, 1, 1)",
            [],
        ).unwrap();
        connection.execute(
            "INSERT INTO reminder_executions (id, reminder_id, occurrence_key, scheduled_at, fired_at, delivery_status)
             VALUES ('execution', 'reminder', '500', 500, 500, 'pending')",
            [],
        ).unwrap();
        connection.execute(
            "INSERT INTO reminder_delivery_state (execution_id, attempt_count, next_attempt_at, updated_at)
             VALUES ('execution', 1, 500, 1)",
            [],
        ).unwrap();
        connection.execute(
            "INSERT INTO reminder_snoozes (id, source_execution_id, snoozed_execution_id, scheduled_at, status, created_at)
             VALUES ('snooze', 'execution', 'execution', 600, 'pending', 1)",
            [],
        ).unwrap();
        connection
    }

    fn apply_schedule(connection: &mut rusqlite::Connection, previous: Option<i64>, due: Option<i64>, status: &str) {
        let tx = connection.transaction().unwrap();
        update_task_reminder_schedule(&tx, "task", previous, due, status, 200).unwrap();
        tx.commit().unwrap();
    }

    fn delivery_state(connection: &rusqlite::Connection) -> (String, Option<i64>, String) {
        connection.query_row(
            "SELECT e.delivery_status, s.next_attempt_at, z.status
             FROM reminder_executions e
             JOIN reminder_delivery_state s ON s.execution_id = e.id
             JOIN reminder_snoozes z ON z.snoozed_execution_id = e.id
             WHERE e.id = 'execution'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).unwrap()
    }

    #[test]
    fn changing_due_date_skips_old_delivery_and_cancels_snooze() {
        let mut connection = seeded_connection();
        apply_schedule(&mut connection, Some(500), Some(900), "todo");
        assert_eq!(delivery_state(&connection), ("skipped".into(), None, "cancelled".into()));
        let (trigger_at, next_fire_at): (i64, i64) = connection.query_row(
            "SELECT trigger_at, next_fire_at FROM reminders WHERE id = 'reminder'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).unwrap();
        assert_eq!((trigger_at, next_fire_at), (900, 900));
    }

    #[test]
    fn removing_due_date_disables_reminder_and_cancels_old_delivery() {
        let mut connection = seeded_connection();
        apply_schedule(&mut connection, Some(500), None, "todo");
        assert_eq!(delivery_state(&connection), ("skipped".into(), None, "cancelled".into()));
        let (enabled,): (bool,) = connection.query_row(
            "SELECT is_enabled FROM reminders WHERE id = 'reminder'",
            [],
            |row| Ok((row.get(0)?,)),
        ).unwrap();
        assert!(!enabled);
    }

    #[test]
    fn metadata_only_edit_preserves_pending_delivery_and_snooze() {
        let mut connection = seeded_connection();
        apply_schedule(&mut connection, Some(500), Some(500), "todo");
        assert_eq!(delivery_state(&connection), ("pending".into(), Some(500), "pending".into()));
    }

    #[test]
    fn completed_task_uses_task_inactive_cancellation_path() {
        let mut connection = seeded_connection();
        let tx = connection.transaction().unwrap();
        update_task_reminder_schedule(&tx, "task", Some(500), Some(900), "completed", 200).unwrap();
        super::deactivate_task_reminders(&tx, "task", 200, "task_inactive").unwrap();
        tx.commit().unwrap();
        assert_eq!(delivery_state(&connection), ("skipped".into(), None, "cancelled".into()));
        let error_code: String = connection.query_row(
            "SELECT error_code FROM reminder_executions WHERE id = 'execution'",
            [],
            |row| row.get(0),
        ).unwrap();
        assert_eq!(error_code, "task_inactive");
    }
}

#[cfg(test)]
mod archived_note_edit_tests {
    use super::{save_note_record, update_note_appearance_record};
    use crate::storage;
    use std::path::Path;

    #[test]
    fn note_content_and_appearance_writes_reject_inactive_notes() {
        let connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        for (id, deleted_at, archived_at) in [
            ("active", None, None),
            ("deleted", Some(10_i64), None),
            ("archived", None, Some(10_i64)),
        ] {
            connection.execute(
                "INSERT INTO notes (id, title, content, color_theme, opacity, font_size, created_at, updated_at, deleted_at, archived_at)
                 VALUES (?1, 'Original title', 'Original body', 'cream', 0.94, 14, 1, 1, ?2, ?3)",
                rusqlite::params![id, deleted_at, archived_at],
            ).expect("note fixture should be inserted");
        }

        assert!(save_note_record(&connection, "active", "Updated", "New body", 20).is_ok());
        assert!(update_note_appearance_record(&connection, "active", "mint", 0.8, 16, 21).is_ok());

        for id in ["deleted", "archived", "missing"] {
            assert!(save_note_record(&connection, id, "Should not save", "Should not save", 30).is_err());
            assert!(update_note_appearance_record(&connection, id, "coral", 0.7, 18, 31).is_err());
        }

        let (title, content, theme, opacity, font_size, updated_at): (String, String, String, f64, i64, i64) =
            connection.query_row(
                "SELECT title, content, color_theme, opacity, font_size, updated_at FROM notes WHERE id = 'archived'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?)),
            ).expect("archived note should remain readable");
        assert_eq!((title.as_str(), content.as_str(), theme.as_str()), ("Original title", "Original body", "cream"));
        assert_eq!((opacity, font_size, updated_at), (0.94, 14, 1));
    }
}

#[cfg(test)]
mod reminder_task_eligibility_tests {
    use super::ensure_task_can_receive_reminder;
    use crate::storage;
    use rusqlite::params;
    use std::path::Path;

    #[test]
    fn only_active_non_archived_tasks_can_receive_reminders() {
        let connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        for (id, status, deleted_at, archived_at) in [
            ("todo", "todo", None, None),
            ("in-progress", "in_progress", None, None),
            ("completed", "completed", None, None),
            ("cancelled", "cancelled", None, None),
            ("deleted", "todo", Some(10_i64), None),
            ("archived", "todo", None, Some(10_i64)),
        ] {
            connection.execute(
                "INSERT INTO tasks (id, title, status, created_at, updated_at, deleted_at, archived_at)
                 VALUES (?1, ?1, ?2, 1, 1, ?3, ?4)",
                params![id, status, deleted_at, archived_at],
            ).expect("task fixture should be inserted");
        }

        assert!(ensure_task_can_receive_reminder(&connection, "todo").is_ok());
        assert!(ensure_task_can_receive_reminder(&connection, "in-progress").is_ok());
        for id in ["completed", "cancelled", "deleted", "archived", "missing"] {
            assert!(
                ensure_task_can_receive_reminder(&connection, id).is_err(),
                "{id} must not receive a reminder"
            );
        }
    }

    #[test]
    fn rejected_reminder_creation_leaves_task_and_reminder_rows_unchanged() {
        let mut connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        connection.execute(
            "INSERT INTO tasks (id, title, status, created_at, updated_at, archived_at)
             VALUES ('archived', 'Archived', 'todo', 1, 1, 2)",
            [],
        ).expect("archived task should be inserted");

        let tx = connection.transaction().expect("transaction should start");
        assert!(ensure_task_can_receive_reminder(&tx, "archived").is_err());
        drop(tx);

        let (due_at, reminder_count): (Option<i64>, i64) = connection.query_row(
            "SELECT due_at, (SELECT COUNT(*) FROM reminders) FROM tasks WHERE id = 'archived'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).expect("task state should be readable");
        assert_eq!(due_at, None);
        assert_eq!(reminder_count, 0);
    }
}

#[cfg(test)]
mod reminder_tests {
    use super::{next_recurrence_after, resolve_local_datetime};
    use chrono::{Datelike, NaiveDate, NaiveTime, TimeZone, Timelike};

    #[test]
    fn daily_recurrence_moves_to_a_future_local_time() {
        let now = chrono::Local::now().timestamp();
        let scheduled_at = now - 2 * 86400;
        let next = next_recurrence_after(scheduled_at, "daily", now)
            .expect("daily recurrence should produce a future occurrence");
        assert!(next > now);
    }

    #[test]
    fn daily_recurrence_advances_after_more_than_one_thousand_missed_occurrences() {
        let anchor = NaiveDate::from_ymd_opt(2020, 1, 1)
            .unwrap()
            .and_time(NaiveTime::from_hms_opt(9, 0, 0).unwrap());
        let scheduled_at = chrono::Local
            .from_local_datetime(&anchor)
            .single()
            .expect("anchor should be a valid local time")
            .timestamp();
        let now = chrono::Local
            .from_local_datetime(
                &(anchor + chrono::Duration::days(1_500) + chrono::Duration::hours(10))
            )
            .single()
            .expect("current local time should be valid")
            .timestamp();

        let next = next_recurrence_after(scheduled_at, "daily", now)
            .expect("daily recurrence should survive more than 1,000 missed occurrences");
        assert!(next > now);
        let next_local = chrono::Local.timestamp_opt(next, 0).single().unwrap();
        assert_eq!((next_local.year(), next_local.month(), next_local.day(), next_local.hour()),
                   (2024, 2, 10, 9));
    }

    #[test]
    fn weekly_recurrence_moves_forward_by_a_week() {
        let now = chrono::Local::now().timestamp();
        let scheduled_at = now - 8 * 86400;
        let next = next_recurrence_after(scheduled_at, "weekly", now)
            .expect("weekly recurrence should produce a future occurrence");
        assert!(next > now);
    }

    #[test]
    fn monthly_recurrence_preserves_end_of_month_anchor() {
        let anchor = NaiveDate::from_ymd_opt(2025, 1, 31)
            .unwrap()
            .and_time(NaiveTime::from_hms_opt(9, 30, 0).unwrap());
        let scheduled_at = chrono::Local
            .from_local_datetime(&anchor)
            .single()
            .expect("anchor should be a valid local time")
            .timestamp();
        let february = resolve_local_datetime(
            anchor.checked_add_months(chrono::Months::new(1)).unwrap()
        ).unwrap().timestamp();
        let march = resolve_local_datetime(
            anchor.checked_add_months(chrono::Months::new(2)).unwrap()
        ).unwrap().timestamp();

        let next_after_january = next_recurrence_after(scheduled_at, "monthly", scheduled_at)
            .expect("February occurrence should exist");
        let next_after_february = next_recurrence_after(scheduled_at, "monthly", february)
            .expect("March occurrence should exist");

        assert_eq!(next_after_january, february);
        assert_eq!(next_after_february, march);
        assert_eq!(
            chrono::Local.timestamp_opt(march, 0).single().unwrap().day(),
            31
        );
    }

    #[test]
    fn recurring_reminder_anchor_keeps_lead_time_offset() {
        let due_at = 1_800_000_000_i64;
        assert_eq!(super::reminder_recurrence_anchor(due_at, 15), due_at - 900);
        assert_eq!(super::reminder_recurrence_anchor(due_at, 0), due_at);
        assert_eq!(super::reminder_recurrence_anchor(due_at, 20_000), due_at - 10_080 * 60);
    }

    #[test]
    fn local_time_resolution_accepts_valid_local_times() {
        let valid = NaiveDate::from_ymd_opt(2025, 1, 15)
            .unwrap()
            .and_time(NaiveTime::from_hms_opt(9, 0, 0).unwrap());
        assert!(resolve_local_datetime(valid).is_some());
    }

    #[test]
    fn unknown_recurrence_is_rejected() {
        let now = chrono::Local::now().timestamp();
        assert!(next_recurrence_after(now, "hourly", now).is_none());
    }
}

#[cfg(test)]
mod reminder_retry_tests {
    use super::{next_reminder_retry_at, persist_reminder_eligibility_check_failure, reminder_retry_delay_seconds};
    use crate::storage;
    use rusqlite::params;
    use std::path::Path;

    #[test]
    fn retries_use_bounded_backoff_and_stop_after_three_attempts() {
        assert_eq!(reminder_retry_delay_seconds(1), Some(5));
        assert_eq!(reminder_retry_delay_seconds(2), Some(30));
        assert_eq!(reminder_retry_delay_seconds(3), None);
        assert_eq!(reminder_retry_delay_seconds(4), None);
        assert_eq!(next_reminder_retry_at(1, 100), Some(105));
        assert_eq!(next_reminder_retry_at(2, 100), Some(130));
        assert_eq!(next_reminder_retry_at(3, 100), None);
    }

    #[test]
    fn occurrence_execution_is_idempotent_for_the_same_reminder_time() {
        let connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        connection.execute(
            "INSERT INTO tasks (id, title, created_at, updated_at) VALUES ('task-1', 'Task', 1, 1)",
            [],
        ).expect("task should be inserted");
        connection.execute(
            "INSERT INTO reminders (id, task_id, kind, trigger_at, lead_minutes, timezone, is_enabled, next_fire_at, created_at, updated_at)
             VALUES ('reminder-1', 'task-1', 'due_time', 100, 0, 'local', 1, 100, 1, 1)",
            [],
        ).expect("reminder should be inserted");

        let first = connection.execute(
            "INSERT OR IGNORE INTO reminder_executions (id, reminder_id, occurrence_key, scheduled_at, fired_at, delivery_status)
             VALUES ('execution-1', 'reminder-1', '100', 100, 100, 'pending')",
            [],
        ).expect("first occurrence should be inserted");
        let duplicate = connection.execute(
            "INSERT OR IGNORE INTO reminder_executions (id, reminder_id, occurrence_key, scheduled_at, fired_at, delivery_status)
             VALUES ('execution-2', 'reminder-1', '100', 100, 100, 'pending')",
            [],
        ).expect("duplicate occurrence should be ignored");
        let count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM reminder_executions WHERE reminder_id = 'reminder-1' AND occurrence_key = '100'",
            [], |row| row.get(0),
        ).expect("execution count should be readable");

        assert_eq!(first, 1);
        assert_eq!(duplicate, 0);
        assert_eq!(count, 1);
    }

    fn add_pending_delivery(
        connection: &rusqlite::Connection,
        execution_id: &str,
        attempt_count: i64,
        next_attempt_at: Option<i64>,
    ) {
        connection.execute(
            "INSERT INTO tasks (id, title, created_at, updated_at) VALUES (?1, 'Task', 1, 1)",
            params![format!("task-{execution_id}")],
        ).expect("task should be inserted");
        connection.execute(
            "INSERT INTO reminders (id, task_id, kind, trigger_at, lead_minutes, timezone, is_enabled, next_fire_at, created_at, updated_at)
             VALUES (?1, ?2, 'due_time', 100, 0, 'local', 1, 100, 1, 1)",
            params![format!("reminder-{execution_id}"), format!("task-{execution_id}")],
        ).expect("reminder should be inserted");
        connection.execute(
            "INSERT INTO reminder_executions (id, reminder_id, occurrence_key, scheduled_at, fired_at, delivery_status)
             VALUES (?1, ?2, '100', 100, 100, 'pending')",
            params![execution_id, format!("reminder-{execution_id}")],
        ).expect("execution should be inserted");
        connection.execute(
            "INSERT INTO reminder_delivery_state (execution_id, attempt_count, next_attempt_at, updated_at)
             VALUES (?1, ?2, ?3, 100)",
            params![execution_id, attempt_count, next_attempt_at],
        ).expect("delivery state should be inserted");
    }

    #[test]
    fn eligibility_check_error_keeps_pending_execution_retryable_before_final_attempt() {
        let mut connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        add_pending_delivery(&connection, "execution-1", 1, Some(205));

        persist_reminder_eligibility_check_failure(&mut connection, "execution-1", 1, 200)
            .expect("eligibility failure should be persisted");

        let (status, error_code): (String, Option<String>) = connection.query_row(
            "SELECT delivery_status, error_code FROM reminder_executions WHERE id = 'execution-1'",
            [], |row| Ok((row.get(0)?, row.get(1)?)),
        ).expect("execution state should be readable");
        let (attempts, next_attempt, last_error): (i64, Option<i64>, Option<String>) = connection.query_row(
            "SELECT attempt_count, next_attempt_at, last_error FROM reminder_delivery_state WHERE execution_id = 'execution-1'",
            [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).expect("delivery state should be readable");

        assert_eq!(status, "pending");
        assert_eq!(error_code.as_deref(), Some("eligibility_check_failed"));
        assert_eq!((attempts, next_attempt), (1, Some(205)));
        assert_eq!(last_error.as_deref(), Some("eligibility_check_failed"));
    }

    #[test]
    fn eligibility_check_error_marks_final_attempt_failed_instead_of_leaving_it_pending() {
        let mut connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        add_pending_delivery(&connection, "execution-3", 3, None);

        persist_reminder_eligibility_check_failure(&mut connection, "execution-3", 3, 300)
            .expect("terminal eligibility failure should be persisted");

        let (status, error_code): (String, Option<String>) = connection.query_row(
            "SELECT delivery_status, error_code FROM reminder_executions WHERE id = 'execution-3'",
            [], |row| Ok((row.get(0)?, row.get(1)?)),
        ).expect("execution state should be readable");
        let (attempts, next_attempt, last_error): (i64, Option<i64>, Option<String>) = connection.query_row(
            "SELECT attempt_count, next_attempt_at, last_error FROM reminder_delivery_state WHERE execution_id = 'execution-3'",
            [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).expect("delivery state should be readable");

        assert_eq!(status, "failed");
        assert_eq!(error_code.as_deref(), Some("eligibility_check_failed"));
        assert_eq!((attempts, next_attempt), (3, None));
        assert_eq!(last_error.as_deref(), Some("eligibility_check_failed"));
    }

    #[test]
    fn terminal_delivery_failure_keeps_retry_state_after_three_attempts() {
        let connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        connection.execute(
            "INSERT INTO tasks (id, title, created_at, updated_at) VALUES ('task-1', 'Task', 1, 1)",
            [],
        ).expect("task should be inserted");
        connection.execute(
            "INSERT INTO reminders (id, task_id, kind, trigger_at, lead_minutes, timezone, is_enabled, next_fire_at, created_at, updated_at)
             VALUES ('reminder-1', 'task-1', 'due_time', 100, 0, 'local', 1, 100, 1, 1)",
            [],
        ).expect("reminder should be inserted");
        connection.execute(
            "INSERT INTO reminder_executions (id, reminder_id, occurrence_key, scheduled_at, fired_at, delivery_status)
             VALUES ('execution-1', 'reminder-1', '100', 100, 100, 'pending')",
            [],
        ).expect("execution should be inserted");
        connection.execute(
            "INSERT INTO reminder_delivery_state (execution_id, attempt_count, next_attempt_at, updated_at)
             VALUES ('execution-1', 0, 100, 100)",
            [],
        ).expect("delivery state should be inserted");

        for attempt in 1..=3_i64 {
            connection.execute(
                "UPDATE reminder_delivery_state SET attempt_count = ?1, next_attempt_at = ?2, last_error = 'notification_delivery_failed', updated_at = 200 WHERE execution_id = 'execution-1'",
                params![attempt, next_reminder_retry_at(attempt, 200)],
            ).expect("attempt state should update");
            if attempt == 3 {
                connection.execute(
                    "UPDATE reminder_executions SET delivery_status = 'failed', error_code = 'notification_delivery_failed' WHERE id = 'execution-1'",
                    [],
                ).expect("execution should become terminal");
            }
        }

        let (attempts, next_attempt): (i64, Option<i64>) = connection.query_row(
            "SELECT attempt_count, next_attempt_at FROM reminder_delivery_state WHERE execution_id = 'execution-1'",
            [], |row| Ok((row.get(0)?, row.get(1)?)),
        ).expect("retry state should be readable");
        let status: String = connection.query_row(
            "SELECT delivery_status FROM reminder_executions WHERE id = 'execution-1'",
            [], |row| row.get(0),
        ).expect("delivery status should be readable");
        assert_eq!(attempts, 3);
        assert_eq!(next_attempt, None);
        assert_eq!(status, "failed");
    }
}

#[cfg(test)]
mod backup_restore_tests {
    use super::{replace_backup_file, restore_database_connection, verify_foreign_key_integrity};
    use crate::storage;
    use std::path::Path;

    #[test]
    fn backup_replacement_atomically_replaces_existing_file() {
        let directory = std::env::temp_dir().join(format!("tick-note-backup-replace-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("temporary directory should be created");
        let destination = directory.join("backup.sqlite");
        let temporary = directory.join(".backup.sqlite.tmp");
        std::fs::write(&destination, b"previous valid backup").expect("old backup should be written");
        std::fs::write(&temporary, b"new verified backup").expect("new backup should be written");

        replace_backup_file(&temporary, &destination).expect("replacement should succeed");

        assert_eq!(std::fs::read(&destination).expect("destination should exist"), b"new verified backup");
        assert!(!temporary.exists(), "temporary file should have been moved");
        std::fs::remove_dir_all(&directory).expect("temporary directory should be removed");
    }

    #[test]
    fn backup_replacement_creates_missing_destination() {
        let directory = std::env::temp_dir().join(format!("tick-note-backup-create-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("temporary directory should be created");
        let destination = directory.join("backup.sqlite");
        let temporary = directory.join(".backup.sqlite.tmp");
        std::fs::write(&temporary, b"new verified backup").expect("new backup should be written");

        replace_backup_file(&temporary, &destination).expect("replacement should succeed");

        assert_eq!(std::fs::read(&destination).expect("destination should exist"), b"new verified backup");
        assert!(!temporary.exists(), "temporary file should have been moved");
        std::fs::remove_dir_all(&directory).expect("temporary directory should be removed");
    }

    #[test]
    fn backup_replacement_failure_preserves_existing_destination() {
        let directory = std::env::temp_dir().join(format!("tick-note-backup-failure-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("temporary directory should be created");
        let destination = directory.join("backup.sqlite");
        let missing_temporary = directory.join(".missing.tmp");
        std::fs::write(&destination, b"previous valid backup").expect("old backup should be written");

        assert!(replace_backup_file(&missing_temporary, &destination).is_err());
        assert_eq!(std::fs::read(&destination).expect("old backup should remain"), b"previous valid backup");
        std::fs::remove_dir_all(&directory).expect("temporary directory should be removed");
    }

    #[test]
    fn backup_restore_replaces_destination_data() {
        let source = storage::open(Path::new(":memory:")).expect("source schema should initialize");
        let mut destination = storage::open(Path::new(":memory:")).expect("destination schema should initialize");
        source.execute(
            "INSERT INTO notes (id, title, created_at, updated_at) VALUES ('restored-note', 'From backup', 1, 1)",
            [],
        ).expect("source row should be inserted");
        destination.execute(
            "INSERT INTO notes (id, title, created_at, updated_at) VALUES ('old-note', 'Old data', 1, 1)",
            [],
        ).expect("destination row should be inserted");

        restore_database_connection(&source, &mut destination)
            .expect("valid backup should restore successfully");

        let restored_title: String = destination.query_row(
            "SELECT title FROM notes WHERE id = 'restored-note'",
            [], |row| row.get(0),
        ).expect("restored row should exist");
        let old_rows: i64 = destination.query_row(
            "SELECT COUNT(*) FROM notes WHERE id = 'old-note'",
            [], |row| row.get(0),
        ).expect("old row count should be readable");
        assert_eq!(restored_title, "From backup");
        assert_eq!(old_rows, 0, "restore must replace pre-existing destination data");
    }

    #[test]
    fn backup_restore_preserves_minimal_task_history() {
        let source = storage::open(Path::new(":memory:")).expect("source schema should initialize");
        let mut destination = storage::open(Path::new(":memory:")).expect("destination schema should initialize");
        source.execute(
            "INSERT INTO tasks (id, title, created_at, updated_at) VALUES ('history-backup-task', 'Private task title', 10, 10)",
            [],
        ).unwrap();
        source.execute(
            "UPDATE tasks SET status = 'completed', completed_at = 20, updated_at = 20 WHERE id = 'history-backup-task'",
            [],
        ).unwrap();

        restore_database_connection(&source, &mut destination)
            .expect("backup should restore task history with the database");

        let (history_count, title_columns): (i64, i64) = destination.query_row(
            "SELECT
                (SELECT COUNT(*) FROM task_state_history WHERE task_id = 'history-backup-task'),
                (SELECT COUNT(*) FROM pragma_table_info('task_state_history') WHERE name IN ('title', 'description'))",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).unwrap();
        assert_eq!(history_count, 2, "created and completed snapshots should survive backup/restore");
        assert_eq!(title_columns, 0, "historical analytics must not retain task titles or descriptions");
    }

    #[test]
    fn backup_restore_migrates_v1_backup_without_mutating_source() {
        let source = rusqlite::Connection::open_in_memory().expect("legacy backup should open");
        source.execute_batch(include_str!("../migrations/0001_initial.sql"))
            .expect("legacy v1 schema should initialize");
        source.execute(
            "INSERT INTO notes (id, title, created_at, updated_at) VALUES ('legacy-note', 'Legacy backup', 1, 1)",
            [],
        ).expect("legacy note should be inserted");
        let mut destination = storage::open(Path::new(":memory:"))
            .expect("current destination schema should initialize");

        restore_database_connection(&source, &mut destination)
            .expect("v1 backup should be migrated and restored");

        let restored_title: String = destination.query_row(
            "SELECT title FROM notes WHERE id = 'legacy-note'",
            [], |row| row.get(0),
        ).expect("legacy note should be restored");
        let source_version: i64 = source.query_row(
            "PRAGMA user_version", [], |row| row.get(0),
        ).expect("source schema version should be readable");
        let destination_version: i64 = destination.query_row(
            "PRAGMA user_version", [], |row| row.get(0),
        ).expect("destination schema version should be readable");
        assert_eq!(restored_title, "Legacy backup");
        assert_eq!(source_version, 1, "the original backup must remain unchanged");
        assert_eq!(destination_version, storage::CURRENT_SCHEMA_VERSION);
    }

    #[test]
    fn backup_restore_migrates_v5_note_window_geometry_to_v6_without_mutating_source() {
        let source = rusqlite::Connection::open_in_memory().expect("legacy backup should open");
        for migration in [
            include_str!("../migrations/0001_initial.sql"),
            include_str!("../migrations/0002_reminder_delivery_state.sql"),
            include_str!("../migrations/0003_reminder_snooze.sql"),
            include_str!("../migrations/0004_note_categories_tags.sql"),
            include_str!("../migrations/0005_task_state_history.sql"),
        ] {
            source.execute_batch(migration).expect("v5 backup schema should initialize");
        }
        source.execute(
            "INSERT INTO notes (id, title, created_at, updated_at) VALUES ('v5-note', 'V5 note', 1, 1)",
            [],
        ).unwrap();
        source.execute(
            "INSERT INTO note_windows (id, note_id, x, y, width, height, monitor_id, updated_at) VALUES ('v5-window', 'v5-note', -1200, 80, 360, 300, 'DISPLAY2', 1)",
            [],
        ).unwrap();
        let mut destination = storage::open(Path::new(":memory:"))
            .expect("current destination schema should initialize");

        restore_database_connection(&source, &mut destination)
            .expect("v5 backup should migrate and restore");

        let geometry: (Option<f64>, Option<f64>, f64, f64, Option<String>, f64) =
            destination.query_row(
                "SELECT x, y, width, height, monitor_id, scale_factor FROM note_windows WHERE note_id = 'v5-note'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?)),
            ).unwrap();
        let source_version: i64 = source.query_row("PRAGMA user_version", [], |row| row.get(0)).unwrap();
        let destination_version: i64 = destination.query_row("PRAGMA user_version", [], |row| row.get(0)).unwrap();
        assert_eq!(geometry, (Some(-1200.0), Some(80.0), 360.0, 300.0, Some("DISPLAY2".to_string()), 1.0));
        assert_eq!(source_version, 5, "the original backup must remain unchanged");
        assert_eq!(destination_version, storage::CURRENT_SCHEMA_VERSION);
    }

    #[test]
    fn backup_restore_rejects_foreign_key_violations_without_mutating_destination() {
        let source = storage::open(Path::new(":memory:")).expect("source schema should initialize");
        source.pragma_update(None, "foreign_keys", "OFF").unwrap();
        source.execute(
            "INSERT INTO note_tasks (note_id, task_id, sort_order) VALUES ('missing-note', 'missing-task', 0)",
            [],
        ).expect("foreign keys are disabled for the malformed fixture");
        let mut destination = storage::open(Path::new(":memory:")).expect("destination schema should initialize");
        destination.execute(
            "INSERT INTO notes (id, title, created_at, updated_at) VALUES ('keep-note', 'Keep me', 1, 1)",
            [],
        ).unwrap();

        let error = restore_database_connection(&source, &mut destination)
            .expect_err("orphan rows must be rejected before destination replacement");
        let remaining: i64 = destination.query_row(
            "SELECT COUNT(*) FROM notes WHERE id = 'keep-note'",
            [], |row| row.get(0),
        ).unwrap();
        assert!(error.contains("foreign-key check found"));
        assert!(error.contains("note_tasks"));
        assert_eq!(remaining, 1, "foreign-key validation failure must leave destination untouched");
    }

    #[test]
    fn foreign_key_validation_accepts_a_clean_database() {
        let connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        verify_foreign_key_integrity(&connection, "Test").expect("clean database should pass");
    }

    #[test]
    fn backup_restore_rejects_unsupported_schema_version_without_mutating_destination() {
        let source = storage::open(Path::new(":memory:")).expect("source schema should initialize");
        let mut destination = storage::open(Path::new(":memory:")).expect("destination schema should initialize");
        destination.execute(
            "INSERT INTO notes (id, title, created_at, updated_at) VALUES ('keep-note', 'Keep me', 1, 1)",
            [],
        ).expect("destination row should be inserted");
        source.pragma_update(None, "user_version", 99_i64)
            .expect("source schema version should be updated");

        let error = restore_database_connection(&source, &mut destination)
            .expect_err("unsupported schema version must be rejected");
        let remaining: i64 = destination.query_row(
            "SELECT COUNT(*) FROM notes WHERE id = 'keep-note'",
            [], |row| row.get(0),
        ).expect("destination row count should be readable");
        assert!(error.contains("Unsupported backup schema version"));
        assert_eq!(remaining, 1, "failed validation must leave destination untouched");
    }
}


#[cfg(test)]
mod reminder_snooze_tests {
    use super::{create_snooze_execution, update_task_reminder_schedule};
    use crate::storage;
    use std::path::Path;

    fn seeded_database() -> rusqlite::Connection {
        let connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        connection.execute(
            "INSERT INTO tasks (id, title, status, created_at, updated_at) VALUES ('task-1', 'Snooze me', 'todo', 1, 1)",
            [],
        ).expect("task should be inserted");
        connection.execute(
            "INSERT INTO reminders (id, task_id, kind, trigger_at, lead_minutes, recurrence_rule, timezone, is_enabled, next_fire_at, created_at, updated_at)
             VALUES ('reminder-1', 'task-1', 'recurring', 1000, 0, 'daily', 'local', 1, 1000, 1, 1)",
            [],
        ).expect("recurring reminder should be inserted");
        connection.execute(
            "INSERT INTO reminder_executions (id, reminder_id, occurrence_key, scheduled_at, fired_at, delivery_status)
             VALUES ('source-1', 'reminder-1', '1000', 1000, 1000, 'delivered')",
            [],
        ).expect("source occurrence should be inserted");
        connection
    }

    #[test]
    fn snoozing_creates_independent_occurrence_without_shifting_recurrence() {
        let mut connection = seeded_database();
        let next_fire_before: i64 = connection.query_row(
            "SELECT next_fire_at FROM reminders WHERE id = 'reminder-1'", [], |row| row.get(0),
        ).expect("next recurrence should be readable");

        let scheduled = create_snooze_execution(&mut connection, "source-1", 15, 2_000)
            .expect("valid snooze should be created");
        let next_fire_after: i64 = connection.query_row(
            "SELECT next_fire_at FROM reminders WHERE id = 'reminder-1'", [], |row| row.get(0),
        ).expect("next recurrence should remain readable");
        let (status, delay): (String, i64) = connection.query_row(
            "SELECT s.status, e.scheduled_at FROM reminder_snoozes s
             JOIN reminder_executions e ON e.id = s.snoozed_execution_id
             WHERE s.source_execution_id = 'source-1'",
            [], |row| Ok((row.get(0)?, row.get(1)?)),
        ).expect("snooze should be persisted");

        assert_eq!(scheduled, 2_900);
        assert_eq!(delay, scheduled);
        assert_eq!(status, "pending");
        assert_eq!(next_fire_after, next_fire_before, "snooze must not move the recurring schedule");
    }

    #[test]
    fn duplicate_active_snooze_is_rejected_and_invalid_interval_is_rejected() {
        let mut connection = seeded_database();
        create_snooze_execution(&mut connection, "source-1", 5, 2_000)
            .expect("first snooze should be created");
        let duplicate = create_snooze_execution(&mut connection, "source-1", 15, 2_001)
            .expect_err("second active snooze for the same occurrence must be rejected");
        let invalid = create_snooze_execution(&mut connection, "source-1", 7, 2_002)
            .expect_err("unsupported interval must be rejected");

        assert!(duplicate.contains("already has an active snooze"));
        assert!(invalid.contains("Unsupported snooze interval"));
        let count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM reminder_snoozes WHERE source_execution_id = 'source-1' AND status = 'pending'",
            [], |row| row.get(0),
        ).expect("active snooze count should be readable");
        assert_eq!(count, 1);
    }

    #[test]
    fn delivered_popup_cannot_snooze_after_task_due_date_changes() {
        let mut connection = seeded_database();
        {
            let tx = connection.transaction().expect("transaction should start");
            update_task_reminder_schedule(&tx, "task-1", Some(1_000), Some(2_000), "todo", 2_000)
                .expect("task due date should reschedule reminders");
            tx.commit().expect("reschedule should commit");
        }

        let error = create_snooze_execution(&mut connection, "source-1", 15, 2_001)
            .expect_err("an old delivered popup must not snooze a superseded schedule");
        assert!(error.contains("outdated schedule"));

        let snooze_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM reminder_snoozes", [], |row| row.get(0),
        ).expect("snooze history should be readable");
        assert_eq!(snooze_count, 0, "stale snooze must not persist");
    }

    #[test]
    fn snooze_is_rejected_for_inactive_tasks_and_paused_reminders() {
        let mut connection = seeded_database();
        connection.execute("UPDATE tasks SET status = 'completed' WHERE id = 'task-1'", [])
            .expect("task should complete");
        let inactive = create_snooze_execution(&mut connection, "source-1", 5, 2_000)
            .expect_err("completed task cannot be snoozed");
        assert!(inactive.contains("inactive tasks"));

        connection.execute("UPDATE tasks SET status = 'todo' WHERE id = 'task-1'", [])
            .expect("task should reactivate");
        connection.execute("UPDATE reminders SET is_enabled = 0 WHERE id = 'reminder-1'", [])
            .expect("reminder should pause");
        let paused = create_snooze_execution(&mut connection, "source-1", 5, 2_000)
            .expect_err("paused reminder cannot be snoozed");
        assert!(paused.contains("paused reminders"));
    }

    #[test]
    fn snooze_is_rejected_for_archived_tasks_without_persisting_state() {
        let mut connection = seeded_database();
        connection.execute(
            "UPDATE tasks SET archived_at = 1_500 WHERE id = 'task-1'",
            [],
        ).expect("task should be archived");

        let error = create_snooze_execution(&mut connection, "source-1", 15, 2_000)
            .expect_err("archived task cannot be snoozed");
        assert!(error.contains("inactive tasks"));

        let execution_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM reminder_executions",
            [],
            |row| row.get(0),
        ).expect("execution count should be readable");
        let snooze_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM reminder_snoozes",
            [],
            |row| row.get(0),
        ).expect("snooze count should be readable");
        assert_eq!(execution_count, 1, "rejected snooze must not create an execution");
        assert_eq!(snooze_count, 0, "rejected snooze must not create snooze history");
    }

    #[test]
    fn one_shot_occurrence_can_be_snoozed_after_parent_reminder_auto_disables() {
        let mut connection = seeded_database();
        connection.execute(
            "UPDATE reminders SET recurrence_rule = NULL, is_enabled = 0, next_fire_at = NULL WHERE id = 'reminder-1'",
            [],
        ).expect("one-shot reminder should be disabled after firing");

        create_snooze_execution(&mut connection, "source-1", 15, 2_000)
            .expect("a fired one-shot occurrence should remain snoozable");
        let (status, scheduled_at): (String, i64) = connection.query_row(
            "SELECT s.status, s.scheduled_at FROM reminder_snoozes s
             WHERE s.source_execution_id = 'source-1'",
            [], |row| Ok((row.get(0)?, row.get(1)?)),
        ).expect("one-shot snooze should be persisted");
        assert_eq!(status, "pending");
        assert_eq!(scheduled_at, 2_900);

        let eligible: i64 = connection.query_row(
            "SELECT COUNT(*) FROM reminder_executions e
             JOIN reminder_snoozes snooze ON snooze.snoozed_execution_id = e.id
             JOIN reminders r ON r.id = e.reminder_id
             JOIN tasks t ON t.id = r.task_id
             WHERE e.delivery_status = 'pending'
               AND t.status IN ('todo', 'in_progress') AND t.deleted_at IS NULL
               AND snooze.status = 'pending'
               AND (r.is_enabled = 1 OR r.recurrence_rule IS NULL)",
            [], |row| row.get(0),
        ).expect("one-shot snooze should pass scheduler eligibility");
        assert_eq!(eligible, 1);
    }

    #[test]
    fn snoozing_pending_delivery_cancels_the_original_retry() {
        let mut connection = seeded_database();
        connection.execute(
            "UPDATE reminder_executions SET delivery_status = 'pending' WHERE id = 'source-1'", [],
        ).expect("source should become pending");
        connection.execute(
            "INSERT INTO reminder_delivery_state (execution_id, attempt_count, next_attempt_at, updated_at)
             VALUES ('source-1', 1, 2_000, 2_000)", [],
        ).expect("source retry state should be inserted");

        create_snooze_execution(&mut connection, "source-1", 15, 2_000)
            .expect("pending delivery can be snoozed");
        let (status, next_attempt): (String, Option<i64>) = connection.query_row(
            "SELECT e.delivery_status, s.next_attempt_at FROM reminder_executions e
             JOIN reminder_delivery_state s ON s.execution_id = e.id WHERE e.id = 'source-1'",
            [], |row| Ok((row.get(0)?, row.get(1)?)),
        ).expect("source retry should be readable");
        assert_eq!(status, "skipped");
        assert_eq!(next_attempt, None);
    }
}

#[cfg(test)]
mod reminder_snooze_persistence_tests {
    use super::create_snooze_execution;
    use crate::storage;
    use std::path::PathBuf;

    #[test]
    fn snooze_is_persisted_across_database_reopen() {
        let path: PathBuf = std::env::temp_dir()
            .join(format!("tick-note-snooze-{}.sqlite", uuid::Uuid::new_v4()));
        {
            let mut connection = storage::open(&path).expect("database should initialize");
            connection.execute(
                "INSERT INTO tasks (id, title, status, created_at, updated_at) VALUES ('task-1', 'Persistent snooze', 'todo', 1, 1)",
                [],
            ).expect("task should be inserted");
            connection.execute(
                "INSERT INTO reminders (id, task_id, kind, trigger_at, lead_minutes, recurrence_rule, timezone, is_enabled, next_fire_at, created_at, updated_at)
                 VALUES ('reminder-1', 'task-1', 'recurring', 1000, 0, 'daily', 'local', 1, 1000, 1, 1)",
                [],
            ).expect("reminder should be inserted");
            connection.execute(
                "INSERT INTO reminder_executions (id, reminder_id, occurrence_key, scheduled_at, fired_at, delivery_status)
                 VALUES ('source-1', 'reminder-1', '1000', 1000, 1000, 'delivered')",
                [],
            ).expect("source occurrence should be inserted");
            create_snooze_execution(&mut connection, "source-1", 30, 2_000)
                .expect("snooze should be created");
        }
        {
            let connection = storage::open(&path).expect("database should reopen");
            let (status, scheduled_at): (String, i64) = connection.query_row(
                "SELECT status, scheduled_at FROM reminder_snoozes",
                [], |row| Ok((row.get(0)?, row.get(1)?)),
            ).expect("snooze should survive restart");
            assert_eq!(status, "pending");
            assert_eq!(scheduled_at, 3_800);
        }
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("sqlite-shm"));
        let _ = std::fs::remove_file(path.with_extension("sqlite-wal"));
    }
}

#[cfg(test)]
mod recurrence_calendar_boundary_tests {
    use super::{next_recurrence_after, reminder_recurrence_anchor, resolve_local_datetime_with};
    use chrono::{DateTime, Datelike, FixedOffset, Local, NaiveDate, NaiveTime, TimeZone, Timelike};

    fn local_timestamp(year: i32, month: u32, day: u32, hour: u32) -> i64 {
        let date = NaiveDate::from_ymd_opt(year, month, day).expect("valid calendar date");
        let time = NaiveTime::from_hms_opt(hour, 0, 0).expect("valid wall-clock time");
        Local.from_local_datetime(&date.and_time(time))
            .earliest()
            .expect("test date should be representable in local timezone")
            .timestamp()
    }


    #[test]
    fn nonexistent_dst_wall_time_advances_to_first_valid_minute() {
        let date = NaiveDate::from_ymd_opt(2026, 3, 8).expect("valid date");
        let requested = date.and_hms_opt(2, 0, 0).expect("valid wall time");
        let first_valid = requested + chrono::Duration::minutes(60);
        let offset = FixedOffset::east_opt(-5 * 3600).expect("valid offset");
        let resolved = resolve_local_datetime_with(requested, |candidate| {
            if *candidate < first_valid {
                chrono::LocalResult::None
            } else {
                chrono::LocalResult::Single(offset.from_local_datetime(candidate).single().expect("fixed offset resolves"))
            }
        }).expect("gap should resolve within retry window");

        assert_eq!(resolved.naive_local(), first_valid);
    }

    #[test]
    fn ambiguous_dst_wall_time_selects_the_earlier_instant() {
        let offset = FixedOffset::east_opt(0).expect("valid offset");
        let first: DateTime<FixedOffset> = offset.timestamp_opt(1_000, 0).single().expect("first instant");
        let second: DateTime<FixedOffset> = offset.timestamp_opt(2_000, 0).single().expect("second instant");
        let requested = NaiveDate::from_ymd_opt(2026, 11, 1)
            .expect("valid date").and_hms_opt(1, 30, 0).expect("valid wall time");
        let resolved = resolve_local_datetime_with(requested, |_| {
            chrono::LocalResult::Ambiguous(second, first)
        }).expect("ambiguous time should resolve");

        assert_eq!(resolved.timestamp(), 1_000);
    }

    #[test]
    fn recurrence_anchor_applies_bounded_lead_time_without_drift() {
        let trigger_at = 1_735_689_600_i64;
        assert_eq!(reminder_recurrence_anchor(trigger_at, 15), trigger_at - 900);
        assert_eq!(reminder_recurrence_anchor(trigger_at, -10), trigger_at);
        assert_eq!(reminder_recurrence_anchor(trigger_at, 20_000), trigger_at - 10_080 * 60);
    }

    #[test]
    fn monthly_recurrence_keeps_january_31_anchor_through_leap_february() {
        let anchor = local_timestamp(2024, 1, 31, 9);
        let february = next_recurrence_after(anchor, "monthly", anchor + 1)
            .expect("February occurrence should exist");
        let march = next_recurrence_after(anchor, "monthly", february + 1)
            .expect("March occurrence should exist");
        let february_local = Local.timestamp_opt(february, 0).single().expect("valid February timestamp");
        let march_local = Local.timestamp_opt(march, 0).single().expect("valid March timestamp");

        assert_eq!((february_local.month(), february_local.day()), (2, 29));
        assert_eq!((march_local.month(), march_local.day()), (3, 31));
    }

    #[test]
    fn monthly_recurrence_clamps_non_leap_february_but_returns_to_anchor_day() {
        let anchor = local_timestamp(2025, 1, 31, 9);
        let february = next_recurrence_after(anchor, "monthly", anchor + 1)
            .expect("February occurrence should exist");
        let march = next_recurrence_after(anchor, "monthly", february + 1)
            .expect("March occurrence should exist");
        let february_local = Local.timestamp_opt(february, 0).single().expect("valid February timestamp");
        let march_local = Local.timestamp_opt(march, 0).single().expect("valid March timestamp");

        assert_eq!((february_local.month(), february_local.day()), (2, 28));
        assert_eq!((march_local.month(), march_local.day()), (3, 31));
    }

    #[test]
    fn daily_and_weekly_recurrence_advance_from_the_original_anchor() {
        let anchor = local_timestamp(2026, 3, 7, 9);
        let daily = next_recurrence_after(anchor, "daily", anchor + 1)
            .expect("daily occurrence should exist");
        let weekly = next_recurrence_after(anchor, "weekly", anchor + 1)
            .expect("weekly occurrence should exist");
        let daily_local = Local.timestamp_opt(daily, 0).single().expect("valid daily timestamp");
        let weekly_local = Local.timestamp_opt(weekly, 0).single().expect("valid weekly timestamp");

        assert_eq!((daily_local.month(), daily_local.day(), daily_local.hour()), (3, 8, 9));
        assert_eq!((weekly_local.month(), weekly_local.day(), weekly_local.hour()), (3, 14, 9));
    }
}


#[cfg(test)]
mod notification_activation_tests {
    use super::{task_can_receive_reminder_navigation, task_id_from_notification_extra};
    use crate::storage;
    use rusqlite::params;
    use serde_json::{json, Value};
    use std::collections::HashMap;
    use std::path::Path;

    fn payload(entries: &[(&str, Value)]) -> HashMap<String, Value> {
        entries.iter().map(|(key, value)| ((*key).to_string(), value.clone())).collect()
    }

    #[test]
    fn extracts_task_id_from_native_notification_payload() {
        let extra = payload(&[
            ("task_id", json!("task-123")),
            ("execution_id", json!("execution-456")),
        ]);
        assert_eq!(task_id_from_notification_extra(&extra).as_deref(), Some("task-123"));
    }

    #[test]
    fn ignores_missing_non_string_and_blank_task_ids() {
        assert_eq!(task_id_from_notification_extra(&HashMap::new()), None);
        assert_eq!(task_id_from_notification_extra(&payload(&[("task_id", json!(42))])), None);
        assert_eq!(task_id_from_notification_extra(&payload(&[("task_id", json!("  "))])), None);
    }

    #[test]
    fn only_active_non_archived_tasks_accept_notification_navigation() {
        let connection = storage::open(Path::new(":memory:")).expect("database should initialize");
        for (id, status) in [
            ("active-task", "todo"),
            ("progress-task", "in_progress"),
            ("completed-task", "completed"),
            ("cancelled-task", "cancelled"),
        ] {
            connection.execute(
                "INSERT INTO tasks (id, title, status, created_at, updated_at) VALUES (?1, ?1, ?2, 1, 1)",
                params![id, status],
            ).expect("task should be inserted");
        }
        connection.execute(
            "INSERT INTO tasks (id, title, status, created_at, updated_at, deleted_at) VALUES ('deleted-task', 'Deleted', 'todo', 1, 1, 2)",
            [],
        ).expect("deleted task should be inserted");
        connection.execute(
            "INSERT INTO tasks (id, title, status, created_at, updated_at, archived_at) VALUES ('archived-task', 'Archived', 'todo', 1, 1, 2)",
            [],
        ).expect("archived task should be inserted");

        assert!(task_can_receive_reminder_navigation(&connection, "active-task").unwrap());
        assert!(task_can_receive_reminder_navigation(&connection, "progress-task").unwrap());
        for id in ["completed-task", "cancelled-task", "deleted-task", "archived-task", "missing-task"] {
            assert!(!task_can_receive_reminder_navigation(&connection, id).unwrap(), "{id} must not be navigable from a stale reminder");
        }
    }
}


#[cfg(test)]
mod historical_task_analytics_tests {
    use super::{query_historical_task_analytics, HistoricalAnalyticsDay};
    use crate::storage;
    use rusqlite::params;
    use std::path::Path;

    #[test]
    fn historical_metrics_count_completion_transitions_and_as_of_overdue_state() {
        let connection = storage::open(Path::new(":memory:")).expect("database should initialize");
        let tracking_started_at: i64 = connection.query_row(
            "SELECT CAST(value AS INTEGER) FROM task_history_metadata WHERE key = 'tracking_started_at'",
            [],
            |row| row.get(0),
        ).unwrap();

        connection.execute(
            "INSERT INTO tasks (id, title, status, due_at, created_at, updated_at) VALUES ('repeat-completion', 'Repeat completion', 'todo', ?1, ?2, ?2)",
            params![tracking_started_at - 1, tracking_started_at + 1],
        ).unwrap();
        connection.execute(
            "INSERT INTO tasks (id, title, status, due_at, created_at, updated_at) VALUES ('restored-overdue', 'Restored overdue', 'todo', ?1, ?2, ?2)",
            params![tracking_started_at - 1, tracking_started_at + 1],
        ).unwrap();
        connection.execute(
            "INSERT INTO tasks (id, title, status, due_at, created_at, updated_at) VALUES ('archived-overdue', 'Archived overdue', 'todo', ?1, ?2, ?2)",
            params![tracking_started_at - 1, tracking_started_at + 1],
        ).unwrap();

        connection.execute(
            "UPDATE tasks SET status = 'completed', completed_at = ?1, updated_at = ?1 WHERE id = 'repeat-completion'",
            params![tracking_started_at + 20],
        ).unwrap();
        connection.execute(
            "UPDATE tasks SET status = 'todo', completed_at = NULL, updated_at = ?1 WHERE id = 'repeat-completion'",
            params![tracking_started_at + 30],
        ).unwrap();
        connection.execute(
            "UPDATE tasks SET status = 'completed', completed_at = ?1, updated_at = ?1 WHERE id = 'repeat-completion'",
            params![tracking_started_at + 40],
        ).unwrap();
        connection.execute(
            "UPDATE tasks SET deleted_at = ?1, updated_at = ?1 WHERE id = 'restored-overdue'",
            params![tracking_started_at + 50],
        ).unwrap();
        connection.execute(
            "UPDATE tasks SET archived_at = ?1, updated_at = ?1 WHERE id = 'archived-overdue'",
            params![tracking_started_at + 60],
        ).unwrap();
        connection.execute(
            "UPDATE tasks SET deleted_at = NULL, updated_at = ?1 WHERE id = 'restored-overdue'",
            params![tracking_started_at + 70],
        ).unwrap();

        let result = query_historical_task_analytics(&connection, vec![
            HistoricalAnalyticsDay {
                start: tracking_started_at - 100,
                end: tracking_started_at - 1,
            },
            HistoricalAnalyticsDay {
                start: tracking_started_at - 100,
                end: tracking_started_at + 100,
            },
        ]).expect("historical analytics should query successfully");

        assert_eq!(result.tracking_started_at, tracking_started_at);
        assert_eq!(result.points[0].completed_count, None);
        assert_eq!(result.points[0].overdue_count, None);
        assert_eq!(result.points[0].is_partial, false);
        assert_eq!(result.points[1].completed_count, Some(2), "re-completion after reopening is a second completion event");
        assert_eq!(result.points[1].overdue_count, Some(1), "restored overdue tasks count, archived tasks do not");
        assert_eq!(result.points[1].is_partial, true, "the first tracked calendar day is marked partial");
    }

    #[test]
    fn historical_analytics_rejects_invalid_or_oversized_day_ranges() {
        let connection = storage::open(Path::new(":memory:")).expect("database should initialize");
        assert!(query_historical_task_analytics(&connection, vec![
            HistoricalAnalyticsDay { start: 10, end: 10 }
        ]).is_err());
        assert!(query_historical_task_analytics(&connection, (0..32).map(|day| {
            HistoricalAnalyticsDay { start: day, end: day + 1 }
        }).collect()).is_err());
    }
}


#[cfg(test)]
mod note_window_monitor_restore_tests {
    use super::{
        clamp_window_axis, resolve_saved_note_window_position, NoteMonitorWorkArea,
    };

    fn monitor(
        id: &str, x: f64, y: f64, width: f64, height: f64, scale_factor: f64, is_primary: bool,
    ) -> NoteMonitorWorkArea {
        NoteMonitorWorkArea {
            id: Some(id.to_string()),
            x, y, width, height, scale_factor, is_primary,
        }
    }

    #[test]
    fn preserves_negative_coordinates_when_the_original_left_monitor_is_connected() {
        let monitors = vec![
            monitor("DISPLAY2", -1920.0, 0.0, 1920.0, 1040.0, 1.0, false),
            monitor("DISPLAY1", 0.0, 0.0, 1920.0, 1040.0, 1.0, true),
        ];
        let position = resolve_saved_note_window_position(
            Some(-1800.0), Some(100.0), 360.0, 300.0,
            Some("DISPLAY2"), 1.0, &monitors,
        ).unwrap();
        assert_eq!(position, (-1800.0, 100.0));
    }

    #[test]
    fn removed_monitor_rehomes_the_window_to_the_primary_work_area() {
        let monitors = vec![monitor("DISPLAY1", 0.0, 0.0, 1920.0, 1040.0, 1.0, true)];
        let position = resolve_saved_note_window_position(
            Some(-1800.0), Some(100.0), 360.0, 300.0,
            Some("DISPLAY2"), 1.25, &monitors,
        ).unwrap();
        assert_eq!(position, (780.0, 370.0));
    }

    #[test]
    fn partially_visible_saved_window_is_clamped_back_inside_work_area() {
        let monitors = vec![monitor("DISPLAY1", 0.0, 0.0, 1920.0, 1040.0, 1.0, true)];
        let position = resolve_saved_note_window_position(
            Some(1850.0), Some(900.0), 360.0, 300.0,
            Some("DISPLAY1"), 1.0, &monitors,
        ).unwrap();
        assert_eq!(position, (1560.0, 740.0));
    }

    #[test]
    fn mixed_dpi_restore_converts_saved_logical_coordinates_using_saved_scale() {
        let monitors = vec![
            monitor("DISPLAY1", 0.0, 0.0, 1920.0, 1080.0, 1.0, true),
            monitor("DISPLAY2", 1920.0, 0.0, 2560.0, 1440.0, 1.25, false),
        ];
        let position = resolve_saved_note_window_position(
            Some(1400.0), Some(100.0), 360.0, 300.0,
            Some("DISPLAY2"), 1.5, &monitors,
        ).unwrap();
        assert_eq!(position, (2100.0, 150.0));
    }

    #[test]
    fn legacy_position_without_monitor_id_uses_the_connected_monitor_with_most_overlap() {
        let monitors = vec![
            monitor("DISPLAY2", -1920.0, 0.0, 1920.0, 1040.0, 1.0, false),
            monitor("DISPLAY1", 0.0, 0.0, 1920.0, 1040.0, 1.5, true),
        ];
        let position = resolve_saved_note_window_position(
            Some(-1800.0), Some(100.0), 360.0, 300.0,
            None, 1.0, &monitors,
        ).unwrap();
        assert_eq!(position, (-1800.0, 100.0));
    }

    #[test]
    fn oversized_window_keeps_a_minimum_visible_strip() {
        let origin = clamp_window_axis(-1000.0, 500.0, 0.0, 100.0);
        assert_eq!(origin, -420.0);
        assert_eq!(origin + 500.0, 80.0);
    }

    #[test]
    fn no_connected_monitor_leaves_saved_position_unmodified_for_native_fallback() {
        assert_eq!(
            resolve_saved_note_window_position(
                Some(10.0), Some(20.0), 360.0, 300.0,
                Some("DISPLAY1"), 1.0, &[],
            ),
            None,
        );
    }
}


#[cfg(test)]
mod archived_reminder_scheduler_tests {
    use super::{due_reminder_query, ready_reminder_query};
    use crate::storage;
    use rusqlite::params;
    use std::path::Path;

    #[test]
    fn archived_tasks_are_excluded_from_due_and_pending_reminders_until_restored() {
        let connection = storage::open(Path::new(":memory:")).expect("database should initialize");
        connection.execute(
            "INSERT INTO tasks (id, title, status, created_at, updated_at) VALUES ('active-task', 'Active', 'todo', 1, 1)",
            [],
        ).unwrap();
        connection.execute(
            "INSERT INTO tasks (id, title, status, created_at, updated_at, archived_at) VALUES ('archived-task', 'Archived', 'todo', 1, 1, 50)",
            [],
        ).unwrap();

        for (reminder_id, task_id, execution_id) in [
            ("active-reminder", "active-task", "active-execution"),
            ("archived-reminder", "archived-task", "archived-execution"),
        ] {
            connection.execute(
                "INSERT INTO reminders (id, task_id, kind, trigger_at, is_enabled, next_fire_at, created_at, updated_at) VALUES (?1, ?2, 'at_time', 100, 1, 100, 1, 1)",
                params![reminder_id, task_id],
            ).unwrap();
            connection.execute(
                "INSERT INTO reminder_executions (id, reminder_id, occurrence_key, scheduled_at, fired_at, delivery_status) VALUES (?1, ?2, '100', 100, 100, 'pending')",
                params![execution_id, reminder_id],
            ).unwrap();
            connection.execute(
                "INSERT INTO reminder_delivery_state (execution_id, attempt_count, next_attempt_at, updated_at) VALUES (?1, 0, 100, 100)",
                params![execution_id],
            ).unwrap();
        }

        let due_query = due_reminder_query();
        let due_reminders: Vec<String> = {
            let mut statement = connection.prepare(&due_query).unwrap();
            statement.query_map(params![200], |row| row.get(0)).unwrap()
                .collect::<rusqlite::Result<Vec<String>>>().unwrap()
        };
        let ready_query = ready_reminder_query();
        let ready_tasks: Vec<String> = {
            let mut statement = connection.prepare(&ready_query).unwrap();
            statement.query_map(params![200], |row| row.get(2)).unwrap()
                .collect::<rusqlite::Result<Vec<String>>>().unwrap()
        };
        assert_eq!(due_reminders, vec!["active-reminder"]);
        assert_eq!(ready_tasks, vec!["active-task"]);

        connection.execute(
            "UPDATE tasks SET archived_at = NULL, updated_at = 201 WHERE id = 'archived-task'",
            [],
        ).unwrap();
        let due_reminders_after_restore: Vec<String> = {
            let mut statement = connection.prepare(&due_query).unwrap();
            statement.query_map(params![202], |row| row.get(0)).unwrap()
                .collect::<rusqlite::Result<Vec<String>>>().unwrap()
        };
        let ready_tasks_after_restore: Vec<String> = {
            let mut statement = connection.prepare(&ready_query).unwrap();
            statement.query_map(params![202], |row| row.get(2)).unwrap()
                .collect::<rusqlite::Result<Vec<String>>>().unwrap()
        };
        assert_eq!(due_reminders_after_restore.len(), 2);
        assert_eq!(ready_tasks_after_restore.len(), 2);
    }
}


#[cfg(test)]
mod task_delete_reminder_state_tests {
    use super::{due_reminder_query, ready_reminder_query, restore_task_record, soft_delete_task_record};
    use crate::storage;
    use rusqlite::params;
    use std::path::Path;

    #[test]
    fn delete_and_restore_preserve_manual_pause_and_cancel_stale_delivery() {
        let mut connection = storage::open(Path::new(":memory:")).expect("database should initialize");
        connection.execute(
            "INSERT INTO tasks (id, title, status, created_at, updated_at) VALUES ('task-restore', 'Restore', 'todo', 1, 1)",
            [],
        ).unwrap();

        for (id, enabled, next_fire_at) in [
            ("future-enabled", 1, 300),
            ("future-paused", 0, 300),
            ("expired-enabled", 1, 100),
        ] {
            connection.execute(
                "INSERT INTO reminders (id, task_id, kind, trigger_at, is_enabled, next_fire_at, created_at, updated_at) VALUES (?1, 'task-restore', 'at_time', ?3, ?2, ?3, 1, 1)",
                params![id, enabled, next_fire_at],
            ).unwrap();
        }
        connection.execute(
            "INSERT INTO reminder_executions (id, reminder_id, occurrence_key, scheduled_at, fired_at, delivery_status) VALUES ('pending-execution', 'future-enabled', '200', 200, 200, 'pending')",
            [],
        ).unwrap();
        connection.execute(
            "INSERT INTO reminder_delivery_state (execution_id, attempt_count, next_attempt_at, updated_at) VALUES ('pending-execution', 0, 200, 200)",
            [],
        ).unwrap();

        {
            let tx = connection.transaction().unwrap();
            soft_delete_task_record(&tx, "task-restore", 200).unwrap();
            tx.commit().unwrap();
        }
        let enabled_during_delete: Vec<(String, bool)> = {
            let mut statement = connection.prepare(
                "SELECT id, is_enabled FROM reminders WHERE task_id = 'task-restore' ORDER BY id",
            ).unwrap();
            statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?))).unwrap()
                .collect::<rusqlite::Result<Vec<_>>>().unwrap()
        };
        assert_eq!(enabled_during_delete, vec![
            ("expired-enabled".to_string(), true),
            ("future-enabled".to_string(), true),
            ("future-paused".to_string(), false),
        ]);
        let execution_state: (String, Option<i64>) = connection.query_row(
            "SELECT e.delivery_status, s.next_attempt_at FROM reminder_executions e JOIN reminder_delivery_state s ON s.execution_id = e.id WHERE e.id = 'pending-execution'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).unwrap();
        assert_eq!(execution_state, ("skipped".to_string(), None));

        let due_query = due_reminder_query();
        let due_while_deleted: i64 = connection.query_row(
            &format!("SELECT COUNT(*) FROM ({due_query})"), params![400], |row| row.get(0),
        ).unwrap();
        let ready_query = ready_reminder_query();
        let ready_while_deleted: i64 = connection.query_row(
            &format!("SELECT COUNT(*) FROM ({ready_query})"), params![400], |row| row.get(0),
        ).unwrap();
        assert_eq!(due_while_deleted, 0);
        assert_eq!(ready_while_deleted, 0);

        {
            let tx = connection.transaction().unwrap();
            restore_task_record(&tx, "task-restore", 250).unwrap();
            tx.commit().unwrap();
        }
        let restored_states: Vec<(String, bool)> = {
            let mut statement = connection.prepare(
                "SELECT id, is_enabled FROM reminders WHERE task_id = 'task-restore' ORDER BY id",
            ).unwrap();
            statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?))).unwrap()
                .collect::<rusqlite::Result<Vec<_>>>().unwrap()
        };
        assert_eq!(restored_states, vec![
            ("expired-enabled".to_string(), false),
            ("future-enabled".to_string(), true),
            ("future-paused".to_string(), false),
        ]);

        let due_after_restore: Vec<String> = {
            let mut statement = connection.prepare(&due_query).unwrap();
            statement.query_map(params![400], |row| row.get(0)).unwrap()
                .collect::<rusqlite::Result<Vec<String>>>().unwrap()
        };
        let ready_after_restore: Vec<String> = {
            let mut statement = connection.prepare(&ready_query).unwrap();
            statement.query_map(params![400], |row| row.get(1)).unwrap()
                .collect::<rusqlite::Result<Vec<String>>>().unwrap()
        };
        assert_eq!(due_after_restore, vec!["future-enabled"]);
        assert!(ready_after_restore.is_empty(), "a pending execution skipped on deletion must not replay after restore");
    }
}



#[cfg(test)]
mod inactive_task_reminder_delivery_tests {
    use super::{
        deactivate_task_reminders, reminder_notice_is_eligible, skip_pending_task_reminder_deliveries,
    };
    use crate::storage;
    use rusqlite::params;
    use std::path::Path;

    fn insert_task_with_pending_reminder(
        connection: &rusqlite::Connection,
        task_id: &str,
        status: &str,
    ) {
        connection.execute(
            "INSERT INTO tasks (id, title, status, created_at, updated_at) VALUES (?1, 'Inactive task', ?2, 1, 1)",
            params![task_id, status],
        ).unwrap();
        let reminder_id = format!("reminder-{task_id}");
        let execution_id = format!("execution-{task_id}");
        connection.execute(
            "INSERT INTO reminders (id, task_id, kind, trigger_at, is_enabled, next_fire_at, created_at, updated_at) VALUES (?1, ?2, 'at_time', 500, 1, 500, 1, 1)",
            params![reminder_id, task_id],
        ).unwrap();
        connection.execute(
            "INSERT INTO reminder_executions (id, reminder_id, occurrence_key, scheduled_at, fired_at, delivery_status) VALUES (?1, ?2, '500', 500, 500, 'pending')",
            params![execution_id, reminder_id],
        ).unwrap();
        connection.execute(
            "INSERT INTO reminder_delivery_state (execution_id, attempt_count, next_attempt_at, updated_at) VALUES (?1, 1, 500, 1)",
            params![execution_id],
        ).unwrap();
        connection.execute(
            "INSERT INTO reminder_snoozes (id, source_execution_id, snoozed_execution_id, scheduled_at, status, created_at) VALUES (?1, ?2, ?2, 600, 'pending', 1)",
            params![format!("snooze-{task_id}"), execution_id],
        ).unwrap();
    }

    #[test]
    fn completed_and_cancelled_tasks_cannot_replay_pending_deliveries_after_reopen() {
        for inactive_status in ["completed", "cancelled"] {
            let mut connection = storage::open(Path::new(":memory:")).unwrap();
            let task_id = format!("task-{inactive_status}");
            insert_task_with_pending_reminder(&connection, &task_id, inactive_status);

            {
                let tx = connection.unchecked_transaction().unwrap();
                deactivate_task_reminders(&tx, &task_id, 200, "task_inactive").unwrap();
                tx.commit().unwrap();
            }

            let execution_id = format!("execution-{task_id}");
            let state: (String, Option<i64>, bool) = connection.query_row(
                "SELECT e.delivery_status, s.next_attempt_at, r.is_enabled FROM reminder_executions e JOIN reminder_delivery_state s ON s.execution_id = e.id JOIN reminders r ON r.id = e.reminder_id WHERE e.id = ?1",
                params![execution_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            ).unwrap();
            assert_eq!(state, ("skipped".to_string(), None, false));
            let snooze_status: String = connection.query_row(
                "SELECT status FROM reminder_snoozes WHERE id = ?1",
                params![format!("snooze-{task_id}")],
                |row| row.get(0),
            ).unwrap();
            assert_eq!(snooze_status, "cancelled");

            connection.execute(
                "UPDATE tasks SET status = 'todo' WHERE id = ?1",
                params![task_id],
            ).unwrap();
            assert!(!reminder_notice_is_eligible(&connection, &task_id, &execution_id).unwrap());
        }
    }

    #[test]
    fn queued_notice_is_rejected_after_task_becomes_inactive() {
        let connection = storage::open(Path::new(":memory:")).unwrap();
        insert_task_with_pending_reminder(&connection, "race-task", "todo");
        assert!(reminder_notice_is_eligible(&connection, "race-task", "execution-race-task").unwrap());

        connection.execute(
            "UPDATE tasks SET status = 'completed' WHERE id = 'race-task'",
            [],
        ).unwrap();
        {
            let tx = connection.unchecked_transaction().unwrap();
            deactivate_task_reminders(&tx, "race-task", 200, "task_inactive").unwrap();
            tx.commit().unwrap();
        }
        assert!(!reminder_notice_is_eligible(&connection, "race-task", "execution-race-task").unwrap());
    }

    #[test]
    fn deleting_a_task_keeps_its_schedule_preference_but_cancels_pending_delivery() {
        let mut connection = storage::open(Path::new(":memory:")).unwrap();
        insert_task_with_pending_reminder(&connection, "deleted-task", "todo");
        connection.execute(
            "UPDATE tasks SET deleted_at = 200 WHERE id = 'deleted-task'",
            [],
        ).unwrap();
        {
            let tx = connection.unchecked_transaction().unwrap();
            skip_pending_task_reminder_deliveries(&tx, "deleted-task", 200, "task_deleted").unwrap();
            tx.commit().unwrap();
        }
        let state: (String, bool) = connection.query_row(
            "SELECT e.delivery_status, r.is_enabled FROM reminder_executions e JOIN reminders r ON r.id = e.reminder_id WHERE e.id = 'execution-deleted-task'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).unwrap();
        assert_eq!(state, ("skipped".to_string(), true));
    }
}



#[cfg(test)]
mod reminder_pause_reschedule_delivery_tests {
    use super::skip_pending_reminder_deliveries;
    use crate::storage;
    use rusqlite::params;
    use std::path::Path;

    fn add_reminder_with_pending_delivery(
        connection: &rusqlite::Connection,
        task_id: &str,
        reminder_id: &str,
    ) {
        connection.execute(
            "INSERT INTO reminders (id, task_id, kind, trigger_at, is_enabled, next_fire_at, created_at, updated_at) VALUES (?1, ?2, 'at_time', 500, 1, 500, 1, 1)",
            params![reminder_id, task_id],
        ).unwrap();
        let execution_id = format!("execution-{reminder_id}");
        connection.execute(
            "INSERT INTO reminder_executions (id, reminder_id, occurrence_key, scheduled_at, fired_at, delivery_status) VALUES (?1, ?2, '500', 500, 500, 'pending')",
            params![execution_id, reminder_id],
        ).unwrap();
        connection.execute(
            "INSERT INTO reminder_delivery_state (execution_id, attempt_count, next_attempt_at, updated_at) VALUES (?1, 1, 500, 1)",
            params![execution_id],
        ).unwrap();
        connection.execute(
            "INSERT INTO reminder_snoozes (id, source_execution_id, snoozed_execution_id, scheduled_at, status, created_at) VALUES (?1, ?2, ?2, 600, 'pending', 1)",
            params![format!("snooze-{reminder_id}"), execution_id],
        ).unwrap();
    }

    #[test]
    fn pausing_or_rescheduling_only_cancels_the_selected_reminders_pending_delivery() {
        let mut connection = storage::open(Path::new(":memory:")).unwrap();
        connection.execute(
            "INSERT INTO tasks (id, title, status, created_at, updated_at) VALUES ('shared-task', 'Shared task', 'todo', 1, 1)",
            [],
        ).unwrap();
        add_reminder_with_pending_delivery(&connection, "shared-task", "reminder-a");
        add_reminder_with_pending_delivery(&connection, "shared-task", "reminder-b");

        {
            let tx = connection.unchecked_transaction().unwrap();
            skip_pending_reminder_deliveries(&tx, "reminder-a", 200, "reminder_paused").unwrap();
            tx.commit().unwrap();
        }
        let a: (String, Option<i64>, String) = connection.query_row(
            "SELECT e.delivery_status, s.next_attempt_at, z.status FROM reminder_executions e JOIN reminder_delivery_state s ON s.execution_id = e.id JOIN reminder_snoozes z ON z.snoozed_execution_id = e.id WHERE e.reminder_id = 'reminder-a'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).unwrap();
        assert_eq!(a, ("skipped".to_string(), None, "cancelled".to_string()));

        let b: (String, Option<i64>, String) = connection.query_row(
            "SELECT e.delivery_status, s.next_attempt_at, z.status FROM reminder_executions e JOIN reminder_delivery_state s ON s.execution_id = e.id JOIN reminder_snoozes z ON z.snoozed_execution_id = e.id WHERE e.reminder_id = 'reminder-b'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).unwrap();
        assert_eq!(b, ("pending".to_string(), Some(500), "pending".to_string()));

        {
            let tx = connection.unchecked_transaction().unwrap();
            skip_pending_reminder_deliveries(&tx, "reminder-b", 300, "reminder_rescheduled").unwrap();
            tx.commit().unwrap();
        }
        let b_after_reschedule: (String, Option<i64>, String) = connection.query_row(
            "SELECT e.delivery_status, s.next_attempt_at, z.status FROM reminder_executions e JOIN reminder_delivery_state s ON s.execution_id = e.id JOIN reminder_snoozes z ON z.snoozed_execution_id = e.id WHERE e.reminder_id = 'reminder-b'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).unwrap();
        assert_eq!(b_after_reschedule, ("skipped".to_string(), None, "cancelled".to_string()));
    }
}



#[cfg(test)]
mod atomic_backup_tests {
    use super::write_backup_atomically;
    use rusqlite::Connection;
    use std::path::{Path, PathBuf};

    fn unique_test_path(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "tick-note-{label}-{}.db",
            uuid::Uuid::new_v4()
        ))
    }

    fn assert_no_backup_temporary_files(destination: &Path) {
        let parent = destination.parent().unwrap();
        let prefix = format!(".{}.", destination.file_name().unwrap().to_string_lossy());
        let leftovers = std::fs::read_dir(parent).unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .filter(|name| name.starts_with(&prefix) && (name.ends_with(".tmp") || name.ends_with(".previous")))
            .collect::<Vec<_>>();
        assert!(leftovers.is_empty(), "temporary backup files left behind: {leftovers:?}");
    }

    #[test]
    fn successful_backup_replaces_existing_file_with_verified_database() {
        let destination = unique_test_path("atomic-success");
        std::fs::write(&destination, "old backup placeholder").unwrap();
        let source = crate::storage::open(Path::new(":memory:")).unwrap();
        source.execute_batch(
            "CREATE TABLE backup_payload (value TEXT NOT NULL);
             INSERT INTO backup_payload (value) VALUES ('new verified backup');",
        ).unwrap();

        write_backup_atomically(&source, &destination).unwrap();

        let restored = Connection::open(&destination).unwrap();
        let value: String = restored.query_row(
            "SELECT value FROM backup_payload",
            [],
            |row| row.get(0),
        ).unwrap();
        assert_eq!(value, "new verified backup");
        assert_no_backup_temporary_files(&destination);
        drop(restored);
        std::fs::remove_file(destination).unwrap();
    }

    #[test]
    fn failed_vacuum_preserves_existing_backup_and_cleans_temporary_file() {
        let destination = unique_test_path("atomic-failure");
        let original = "previous valid backup must survive";
        std::fs::write(&destination, original).unwrap();
        let mut source = Connection::open_in_memory().unwrap();
        source.execute_batch("CREATE TABLE source_payload (value TEXT);").unwrap();

        let tx = source.unchecked_transaction().unwrap();
        let result = write_backup_atomically(&tx, &destination);
        assert!(result.is_err(), "VACUUM INTO must fail inside an open transaction");
        drop(tx);

        assert_eq!(std::fs::read_to_string(&destination).unwrap(), original);
        assert_no_backup_temporary_files(&destination);
        std::fs::remove_file(destination).unwrap();
    }
}



#[cfg(test)]
mod restore_path_safety_tests {
    use super::ensure_restore_source_is_not_live_database;
    use std::path::PathBuf;

    fn unique_path(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!("tick-note-restore-{label}-{}.db", uuid::Uuid::new_v4()))
    }

    #[test]
    fn direct_active_database_path_is_rejected() {
        let live = unique_path("direct");
        std::fs::write(&live, b"live database").unwrap();

        let result = ensure_restore_source_is_not_live_database(&live, &live);

        assert_eq!(result.unwrap_err(), "Cannot restore from the active database file");
        std::fs::remove_file(live).unwrap();
    }

    #[test]
    fn hard_link_to_active_database_is_rejected() {
        let live = unique_path("hardlink-target");
        let alias = unique_path("hardlink-alias");
        std::fs::write(&live, b"live database").unwrap();
        if let Err(error) = std::fs::hard_link(&live, &alias) {
            if matches!(
                error.kind(),
                std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::Unsupported
            ) {
                eprintln!("skipping hard-link restore guard test: hard links unavailable: {error}");
                std::fs::remove_file(live).unwrap();
                return;
            }
            panic!("failed to create hard link for regression test: {error}");
        }

        let result = ensure_restore_source_is_not_live_database(&alias, &live);

        assert_eq!(result.unwrap_err(), "Cannot restore from the active database file");
        std::fs::remove_file(alias).unwrap();
        std::fs::remove_file(live).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn symlink_to_active_database_is_rejected() {
        use std::os::unix::fs::symlink;

        let live = unique_path("symlink-target");
        let alias = unique_path("symlink-alias");
        std::fs::write(&live, b"live database").unwrap();
        if let Err(error) = symlink(&live, &alias) {
            if matches!(
                error.kind(),
                std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::Unsupported
            ) {
                eprintln!("skipping symlink restore guard test: symlinks unavailable: {error}");
                std::fs::remove_file(live).unwrap();
                return;
            }
            panic!("failed to create symlink for regression test: {error}");
        }

        let result = ensure_restore_source_is_not_live_database(&alias, &live);

        assert_eq!(result.unwrap_err(), "Cannot restore from the active database file");
        std::fs::remove_file(alias).unwrap();
        std::fs::remove_file(live).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn symlink_to_active_database_is_rejected_when_supported() {
        use std::os::windows::fs::symlink_file;

        let live = unique_path("symlink-target");
        let alias = unique_path("symlink-alias");
        std::fs::write(&live, b"live database").unwrap();
        if let Err(error) = symlink_file(&live, &alias) {
            if matches!(
                error.kind(),
                std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::Unsupported
            ) {
                eprintln!("skipping symlink restore guard test: symlinks unavailable: {error}");
                std::fs::remove_file(live).unwrap();
                return;
            }
            panic!("failed to create symlink for regression test: {error}");
        }

        let result = ensure_restore_source_is_not_live_database(&alias, &live);

        assert_eq!(result.unwrap_err(), "Cannot restore from the active database file");
        std::fs::remove_file(alias).unwrap();
        std::fs::remove_file(live).unwrap();
    }
    #[test]
    fn invalid_note_window_geometry_is_rejected_without_overwriting_saved_values() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(
            "CREATE TABLE note_windows (
                note_id TEXT PRIMARY KEY, x REAL, y REAL, width REAL, height REAL,
                updated_at INTEGER, monitor_id TEXT, scale_factor REAL
            );
            INSERT INTO note_windows VALUES ('note-1', 120.0, 240.0, 400.0, 320.0, 1, 'DISPLAY1', 1.5);"
        ).unwrap();

        let result = super::save_note_window_geometry(
            &connection, "note-1", f64::NAN, 240.0, 500.0, 350.0, Some("DISPLAY2"), 2.0,
        );

        assert!(result.is_err());
        let saved: (f64, f64, f64, f64, Option<String>, f64) = connection.query_row(
            "SELECT x, y, width, height, monitor_id, scale_factor FROM note_windows WHERE note_id = 'note-1'",
            [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?)),
        ).unwrap();
        assert_eq!(saved, (120.0, 240.0, 400.0, 320.0, Some("DISPLAY1".to_string()), 1.5));
    }

    #[test]
    fn note_window_geometry_persistence_reports_missing_rows() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(
            "CREATE TABLE note_windows (
                note_id TEXT PRIMARY KEY, x REAL, y REAL, width REAL, height REAL,
                updated_at INTEGER, monitor_id TEXT, scale_factor REAL
            );"
        ).unwrap();

        let result = super::save_note_window_geometry(
            &connection, "missing", 10.0, 20.0, 400.0, 300.0, None, 1.0,
        );

        assert!(result.unwrap_err().contains("was not found"));
    }

    #[test]
    fn note_window_geometry_persists_complete_valid_snapshot() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(
            "CREATE TABLE note_windows (
                note_id TEXT PRIMARY KEY, x REAL, y REAL, width REAL, height REAL,
                updated_at INTEGER, monitor_id TEXT, scale_factor REAL
            );
            INSERT INTO note_windows VALUES ('note-1', 1.0, 2.0, 300.0, 200.0, 1, NULL, 1.0);"
        ).unwrap();

        super::save_note_window_geometry(
            &connection, "note-1", -120.0, 80.0, 640.0, 480.0, Some("DISPLAY2"), 1.5,
        ).unwrap();

        let saved: (f64, f64, f64, f64, Option<String>, f64) = connection.query_row(
            "SELECT x, y, width, height, monitor_id, scale_factor FROM note_windows WHERE note_id = 'note-1'",
            [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?)),
        ).unwrap();
        assert_eq!(saved, (-120.0, 80.0, 640.0, 480.0, Some("DISPLAY2".to_string()), 1.5));
    }

    #[test]
    fn tray_bulk_show_visibility_persistence_updates_existing_window_only() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(
            "CREATE TABLE note_windows (note_id TEXT PRIMARY KEY, is_hidden INTEGER NOT NULL, updated_at INTEGER NOT NULL);
             INSERT INTO note_windows VALUES ('note-1', 1, 1);"
        ).unwrap();

        super::persist_note_window_visible(&connection, "note-1").unwrap();

        let hidden: bool = connection.query_row(
            "SELECT is_hidden FROM note_windows WHERE note_id = 'note-1'",
            [], |row| row.get(0),
        ).unwrap();
        assert!(!hidden);
        assert!(super::persist_note_window_visible(&connection, "missing").is_err());
    }

    #[test]
    fn tray_bulk_show_visibility_persistence_reports_sql_errors() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();

        let error = super::persist_note_window_visible(&connection, "note-1").unwrap_err();

        assert!(error.contains("Failed to persist note-window visibility"));
    }

    #[test]
    fn startup_note_restore_query_returns_only_active_visible_notes() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(
            "CREATE TABLE notes (id TEXT PRIMARY KEY, deleted_at INTEGER, archived_at INTEGER, created_at INTEGER);
             CREATE TABLE note_windows (note_id TEXT PRIMARY KEY, is_hidden INTEGER NOT NULL);
             INSERT INTO notes VALUES ('visible', NULL, NULL, 1), ('hidden', NULL, NULL, 2), ('deleted', 3, NULL, 3), ('archived', NULL, 4, 4);
             INSERT INTO note_windows VALUES ('visible', 0), ('hidden', 1), ('deleted', 0), ('archived', 0);"
        ).unwrap();

        let ids = super::list_visible_note_window_ids(&connection).unwrap();

        assert_eq!(ids, vec!["visible".to_string()]);
    }

    #[test]
    fn startup_note_restore_query_reports_database_errors() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();

        let error = super::list_visible_note_window_ids(&connection).unwrap_err();

        assert!(error.contains("Failed to prepare startup note restore query"));
    }

}


#[cfg(test)]
mod reminder_scheduler_transaction_tests {
    use super::collect_due_reminder_notices;
    use crate::storage;
    use rusqlite::params;
    use std::path::Path;

    fn add_due_reminder(connection: &rusqlite::Connection, recurrence_rule: Option<&str>) {
        connection.execute(
            "INSERT INTO tasks (id, title, status, created_at, updated_at) VALUES ('scheduler-task', 'Scheduler task', 'todo', 1, 1)",
            [],
        ).expect("task should be inserted");
        connection.execute(
            "INSERT INTO reminders (id, task_id, kind, trigger_at, lead_minutes, recurrence_rule, timezone, is_enabled, next_fire_at, created_at, updated_at) VALUES ('scheduler-reminder', 'scheduler-task', 'at_time', 100, 0, ?1, 'local', 1, 100, 1, 1)",
            params![recurrence_rule],
        ).expect("due reminder should be inserted");
    }

    #[test]
    fn occurrence_key_preserves_legacy_identity_for_schedule_generation_one() {
        assert_eq!(super::reminder_occurrence_key(1, 100), "100");
        assert_eq!(super::reminder_occurrence_key(2, 100), "v2:100");
        assert_eq!(super::reminder_occurrence_key(3, 100), "v3:100");
    }

    #[test]
    fn rescheduled_occurrence_can_fire_again_at_a_historical_timestamp() {
        let mut connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        add_due_reminder(&connection, None);

        // Simulate a previously delivered schedule generation using the same
        // timestamp that the user has now selected again.
        connection.execute(
            "INSERT INTO reminder_executions
             (id, reminder_id, occurrence_key, scheduled_at, fired_at, delivery_status, schedule_version)
             VALUES ('old-execution', 'scheduler-reminder', '100', 100, 100, 'delivered', 1)",
            [],
        ).expect("historical execution should be inserted");
        connection.execute(
            "UPDATE reminders SET schedule_version = 2 WHERE id = 'scheduler-reminder'",
            [],
        ).expect("rescheduling should advance the schedule generation");

        let notices = collect_due_reminder_notices(&mut connection, 1_000)
            .expect("new schedule occurrence should be collected");

        assert_eq!(notices.len(), 1, "the historical timestamp must not suppress the new occurrence");
        let executions: Vec<(String, i64, String)> = {
            let mut statement = connection.prepare(
                "SELECT occurrence_key, schedule_version, delivery_status
                 FROM reminder_executions
                 WHERE reminder_id = 'scheduler-reminder'
                 ORDER BY schedule_version",
            ).expect("execution query should prepare");
            let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                .expect("executions should query");
            rows.collect::<rusqlite::Result<Vec<_>>>()
                .expect("execution rows should decode")
        };
        assert_eq!(executions, vec![
            ("100".to_string(), 1, "delivered".to_string()),
            ("v2:100".to_string(), 2, "pending".to_string()),
        ]);

        let reminder_state: (bool, Option<i64>) = connection.query_row(
            "SELECT is_enabled, next_fire_at FROM reminders WHERE id = 'scheduler-reminder'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).expect("reminder state should be readable");
        assert_eq!(reminder_state, (false, None), "one-shot schedule should be consumed normally");
    }

    #[test]
    fn failed_delivery_state_insert_rolls_back_execution_and_recurrence() {
        let mut connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        add_due_reminder(&connection, Some("daily"));
        connection.execute_batch(
            "CREATE TRIGGER fail_scheduler_delivery_state
             BEFORE INSERT ON reminder_delivery_state
             BEGIN SELECT RAISE(ABORT, 'forced delivery-state failure'); END;",
        ).expect("failure trigger should be installed");

        let result = collect_due_reminder_notices(&mut connection, 1_000);
        assert!(result.is_err(), "scheduler must surface the database failure");

        let execution_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM reminder_executions WHERE reminder_id = 'scheduler-reminder'",
            [],
            |row| row.get(0),
        ).expect("execution count should be readable");
        assert_eq!(execution_count, 0, "failed transaction must not leave an orphan execution");

        let reminder_state: (bool, Option<i64>) = connection.query_row(
            "SELECT is_enabled, next_fire_at FROM reminders WHERE id = 'scheduler-reminder'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).expect("reminder state should be readable");
        assert_eq!(reminder_state, (true, Some(100)), "failed transaction must not advance recurrence");
    }

    #[test]
    fn successful_scheduler_transition_commits_execution_retry_state_and_one_shot_disable() {
        let mut connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        add_due_reminder(&connection, None);

        let notices = collect_due_reminder_notices(&mut connection, 1_000)
            .expect("scheduler transition should commit");
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].attempt_count, 1);
        assert_eq!(notices[0].task_id, "scheduler-task");

        let execution_state: (String, i64, Option<i64>) = connection.query_row(
            "SELECT e.delivery_status, s.attempt_count, s.next_attempt_at
             FROM reminder_executions e
             JOIN reminder_delivery_state s ON s.execution_id = e.id
             WHERE e.reminder_id = 'scheduler-reminder'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).expect("execution and delivery state should both exist");
        assert_eq!(execution_state, ("pending".to_string(), 1, Some(1_005)));

        let reminder_state: (bool, Option<i64>) = connection.query_row(
            "SELECT is_enabled, next_fire_at FROM reminders WHERE id = 'scheduler-reminder'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).expect("reminder state should be readable");
        assert_eq!(reminder_state, (false, None));
    }
}


#[cfg(test)]
mod note_window_recovery_error_tests {
    use super::format_note_window_recovery_failures;

    #[test]
    fn recovery_failure_summary_includes_every_note_and_cause() {
        let failures = vec![
            ("note-a".to_string(), "window destroy failed".to_string()),
            ("note-b".to_string(), "webview creation failed".to_string()),
        ];

        let summary = format_note_window_recovery_failures(&failures);

        assert!(summary.contains("note-a: window destroy failed"));
        assert!(summary.contains("note-b: webview creation failed"));
    }

    #[test]
    fn recovery_failure_summary_is_empty_for_no_failures() {
        assert_eq!(format_note_window_recovery_failures(&[]), "");
    }
}


#[cfg(test)]
mod note_window_visibility_persistence_tests {
    use super::{list_visible_note_window_ids, persist_note_window_visible, prepare_note_window_record, retain_note_window_restore_intent};
    use crate::storage;
    use rusqlite::Connection;
    use std::path::Path;

    fn add_hidden_note_window(connection: &Connection) {
        connection.execute(
            "INSERT INTO notes (id, title, created_at, updated_at) VALUES ('visibility-note', 'Visibility note', 1, 1)",
            [],
        ).expect("note should be inserted");
        connection.execute(
            "INSERT INTO note_windows (id, note_id, is_hidden, updated_at) VALUES ('visibility-window', 'visibility-note', 1, 1)",
            [],
        ).expect("hidden window state should be inserted");
    }

    #[test]
    fn note_visibility_is_persisted_only_after_native_show_succeeds() {
        let connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        add_hidden_note_window(&connection);

        let before: bool = connection.query_row(
            "SELECT is_hidden FROM note_windows WHERE note_id = 'visibility-note'",
            [],
            |row| row.get(0),
        ).expect("initial visibility should be readable");
        assert!(before);

        persist_note_window_visible(&connection, "visibility-note")
            .expect("visible state should persist after successful show");

        let after: bool = connection.query_row(
            "SELECT is_hidden FROM note_windows WHERE note_id = 'visibility-note'",
            [],
            |row| row.get(0),
        ).expect("updated visibility should be readable");
        assert!(!after);
    }

    #[test]
    fn failed_startup_restore_preserves_visible_preference_for_next_launch() {
        let mut connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        connection.execute(
            "INSERT INTO notes (id, title, created_at, updated_at) VALUES ('visibility-note', 'Visibility note', 1, 1)",
            [],
        ).expect("note should be inserted");
        connection.execute(
            "INSERT INTO note_windows (id, note_id, is_hidden, updated_at) VALUES ('visibility-window', 'visibility-note', 0, 1)",
            [],
        ).expect("visible window state should be inserted");

        prepare_note_window_record(&mut connection, "visibility-note", 10)
            .expect("restore preparation should hide the window before native recreation");
        assert!(list_visible_note_window_ids(&connection).unwrap().is_empty());

        retain_note_window_restore_intent(&connection, "visibility-note")
            .expect("failed restore should preserve visibility preference");

        assert_eq!(
            list_visible_note_window_ids(&connection).unwrap(),
            vec!["visibility-note".to_string()],
            "next application launch must retry the failed visible window",
        );
    }

    #[test]
    fn failed_visibility_persistence_keeps_note_marked_hidden() {
        let connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        add_hidden_note_window(&connection);
        connection.execute_batch(
            "CREATE TRIGGER fail_note_visibility_update
             BEFORE UPDATE OF is_hidden ON note_windows
             BEGIN SELECT RAISE(ABORT, 'forced visibility failure'); END;",
        ).expect("failure trigger should be installed");

        assert!(persist_note_window_visible(&connection, "visibility-note").is_err());

        let hidden: bool = connection.query_row(
            "SELECT is_hidden FROM note_windows WHERE note_id = 'visibility-note'",
            [],
            |row| row.get(0),
        ).expect("visibility should remain readable");
        assert!(hidden);
    }
}


#[cfg(test)]
mod app_diagnostic_log_tests {
    use super::append_app_diagnostic;
    use std::path::PathBuf;

    fn temporary_log_directory() -> PathBuf {
        std::env::temp_dir().join(format!("tick-note-diagnostics-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn app_diagnostics_append_component_and_message() {
        let directory = temporary_log_directory();

        append_app_diagnostic(&directory, "note-window-restore", "note-123 failed to reopen")
            .expect("diagnostic should be written");

        let content = std::fs::read_to_string(directory.join("app-diagnostics.log"))
            .expect("diagnostic file should be readable");
        assert!(content.contains("[note-window-restore] note-123 failed to reopen"));
        std::fs::remove_dir_all(directory).expect("temporary directory should be removed");
    }

    #[test]
    fn app_diagnostics_rotate_after_one_megabyte() {
        let directory = temporary_log_directory();
        std::fs::create_dir_all(&directory).expect("temporary directory should be created");
        std::fs::write(directory.join("app-diagnostics.log"), vec![b'x'; 1_048_577])
            .expect("large log should be created");

        append_app_diagnostic(&directory, "test", "after rotation")
            .expect("diagnostic should be written after rotation");

        let rotated = std::fs::metadata(directory.join("app-diagnostics.log.1"))
            .expect("rotated log should exist");
        assert_eq!(rotated.len(), 1_048_577);
        let current = std::fs::read_to_string(directory.join("app-diagnostics.log"))
            .expect("current log should be readable");
        assert!(current.contains("[test] after rotation"));
        std::fs::remove_dir_all(directory).expect("temporary directory should be removed");
    }
}


#[cfg(test)]
mod autostart_registry_error_tests {
    use super::handle_autostart_delete_result;
    use std::io::{Error, ErrorKind};

    #[test]
    fn deleting_missing_autostart_value_is_idempotent_success() {
        assert!(handle_autostart_delete_result(Err(Error::from(ErrorKind::NotFound))).is_ok());
    }

    #[test]
    fn deleting_autostart_value_propagates_permission_errors() {
        let result = handle_autostart_delete_result(Err(Error::from(ErrorKind::PermissionDenied)));
        let error = result.expect_err("permission failure must be reported");
        assert!(error.contains("Failed to remove Tick Note startup entry"));
    }

    #[test]
    fn successful_autostart_value_deletion_remains_successful() {
        assert!(handle_autostart_delete_result(Ok(())).is_ok());
    }
}


#[cfg(test)]
mod note_restore_transaction_tests {
    use super::restore_note_record;
    use crate::storage;
    use rusqlite::Connection;
    use std::path::Path;

    fn add_deleted_note(connection: &Connection) {
        connection.execute(
            "INSERT INTO notes (id, title, created_at, updated_at, deleted_at) VALUES ('restore-note', 'Restore note', 1, 2, 10)",
            [],
        ).expect("deleted note should be inserted");
        connection.execute(
            "INSERT INTO note_windows (id, note_id, is_hidden, updated_at) VALUES ('restore-window', 'restore-note', 0, 2)",
            [],
        ).expect("previous visible window state should be inserted");
    }

    #[test]
    fn restore_note_rolls_back_note_and_window_when_window_update_fails() {
        let mut connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        add_deleted_note(&connection);
        connection.execute_batch(
            "CREATE TRIGGER fail_restore_window_update
             BEFORE UPDATE OF is_hidden ON note_windows
             BEGIN SELECT RAISE(ABORT, 'forced window-state failure'); END;",
        ).expect("failure trigger should be installed");

        let error = restore_note_record(&mut connection, "restore-note", 20)
            .expect_err("window-state failure must fail the restore");
        assert!(error.contains("forced window-state failure"));

        let state: (Option<i64>, bool) = connection.query_row(
            "SELECT n.deleted_at, w.is_hidden
             FROM notes n JOIN note_windows w ON w.note_id = n.id
             WHERE n.id = 'restore-note'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).expect("note and window state should remain readable");
        assert_eq!(state, (Some(10), false), "both writes must roll back");
    }

    #[test]
    fn restore_note_commits_note_and_hidden_window_together() {
        let mut connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        add_deleted_note(&connection);

        restore_note_record(&mut connection, "restore-note", 20)
            .expect("note and window should restore together");

        let state: (Option<i64>, bool, i64) = connection.query_row(
            "SELECT n.deleted_at, w.is_hidden, n.updated_at
             FROM notes n JOIN note_windows w ON w.note_id = n.id
             WHERE n.id = 'restore-note'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).expect("restored note state should be readable");
        assert_eq!(state, (None, true, 20));
    }

    #[test]
    fn restore_note_rejects_missing_window_state_without_restoring_note() {
        let mut connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        connection.execute(
            "INSERT INTO notes (id, title, created_at, updated_at, deleted_at) VALUES ('orphan-note', 'Orphan note', 1, 2, 10)",
            [],
        ).expect("deleted note should be inserted without a window");

        let error = restore_note_record(&mut connection, "orphan-note", 20)
            .expect_err("missing window state must not report success");
        assert!(error.contains("便签窗口状态不存在"));

        let deleted_at: Option<i64> = connection.query_row(
            "SELECT deleted_at FROM notes WHERE id = 'orphan-note'",
            [],
            |row| row.get(0),
        ).expect("note state should remain readable");
        assert_eq!(deleted_at, Some(10));
    }
}


#[cfg(test)]
mod note_window_prepare_transaction_tests {
    use super::prepare_note_window_record;
    use crate::storage;
    use rusqlite::Connection;
    use std::path::Path;

    #[test]
    fn note_window_insert_failure_rolls_back_new_note() {
        let mut connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        connection.execute_batch(
            "CREATE TRIGGER fail_note_window_insert
             BEFORE INSERT ON note_windows
             BEGIN SELECT RAISE(ABORT, 'forced note-window insert failure'); END;",
        ).expect("failure trigger should be installed");

        let error = prepare_note_window_record(&mut connection, "atomic-note", 20)
            .expect_err("window insert failure must fail preparation");
        assert!(error.contains("forced note-window insert failure"));
        assert_eq!(count(&connection, "notes"), 0, "new note must roll back");
        assert_eq!(count(&connection, "note_windows"), 0, "window state must remain absent");
    }

    #[test]
    fn note_window_initial_state_failure_rolls_back_new_note_and_window() {
        let mut connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        connection.execute_batch(
            "CREATE TRIGGER fail_note_window_initial_update
             BEFORE UPDATE OF is_hidden ON note_windows
             BEGIN SELECT RAISE(ABORT, 'forced initial hidden-state failure'); END;",
        ).expect("failure trigger should be installed");

        let error = prepare_note_window_record(&mut connection, "atomic-note", 20)
            .expect_err("initial hidden-state failure must fail preparation");
        assert!(error.contains("forced initial hidden-state failure"));
        assert_eq!(count(&connection, "notes"), 0, "new note must roll back");
        assert_eq!(count(&connection, "note_windows"), 0, "new window state must roll back");
    }

    #[test]
    fn note_window_preparation_commits_note_and_hidden_window_together() {
        let mut connection = storage::open(Path::new(":memory:")).expect("schema should initialize");
        let state = prepare_note_window_record(&mut connection, "atomic-note", 20)
            .expect("note and hidden window state should be prepared");

        assert_eq!(state.2, 360.0);
        assert_eq!(state.3, 300.0);
        assert!(state.4, "new notes should preserve the default pin state");
        assert_eq!(count(&connection, "notes"), 1);
        assert_eq!(count(&connection, "note_windows"), 1);
        let hidden: bool = connection.query_row(
            "SELECT is_hidden FROM note_windows WHERE note_id = 'atomic-note'",
            [],
            |row| row.get(0),
        ).expect("hidden state should be readable");
        assert!(hidden);
    }

    fn count(connection: &Connection, table: &str) -> i64 {
        connection.query_row(
            &format!("SELECT COUNT(*) FROM {table}"),
            [],
            |row| row.get(0),
        ).expect("row count should be readable")
    }
}


#[cfg(test)]
mod reminder_popup_restore_tests {
    use super::is_reminder_popup_window;

    #[test]
    fn restore_identifies_reminder_popup_windows_without_matching_other_surfaces() {
        assert!(is_reminder_popup_window("reminder-reminder-1-execution-1"));
        assert!(!is_reminder_popup_window("note-note-1"));
        assert!(!is_reminder_popup_window("manager"));
        assert!(!is_reminder_popup_window("reminder"));
    }
}

#[cfg(test)]
mod backup_restore_visibility_guard_tests {
    use super::ensure_note_windows_hidden;

    #[test]
    fn backup_restore_allows_only_confirmed_hidden_windows() {
        assert!(ensure_note_windows_hidden([Ok(false), Ok(false)]).is_ok());
        assert!(ensure_note_windows_hidden(std::iter::empty()).is_ok());
    }

    #[test]
    fn backup_restore_rejects_any_visible_window() {
        let error = ensure_note_windows_hidden([Ok(false), Ok(true), Ok(false)])
            .expect_err("visible note windows must block restore");
        assert!(error.contains("请先隐藏所有桌面便签"));
    }

    #[test]
    fn backup_restore_aborts_when_visibility_cannot_be_determined() {
        let error = ensure_note_windows_hidden([
            Ok(false),
            Err("native visibility query failed".to_string()),
        ]).expect_err("visibility query failure must block restore");
        assert!(error.contains("无法确认桌面便签窗口是否全部隐藏"));
        assert!(error.contains("native visibility query failed"));
    }
}


#[cfg(test)]
mod tray_bulk_visibility_guard_tests {
    use super::determine_bulk_note_visibility;

    #[test]
    fn bulk_toggle_hides_when_any_window_is_confirmed_visible() {
        assert_eq!(
            determine_bulk_note_visibility([Ok(false), Ok(true), Ok(false)]),
            Ok(true),
        );
    }

    #[test]
    fn bulk_toggle_shows_when_all_windows_are_confirmed_hidden() {
        assert_eq!(
            determine_bulk_note_visibility([Ok(false), Ok(false)]),
            Ok(false),
        );
        assert_eq!(determine_bulk_note_visibility(std::iter::empty()), Ok(false));
    }

    #[test]
    fn bulk_toggle_aborts_when_any_visibility_query_fails() {
        let error = determine_bulk_note_visibility([
            Ok(false),
            Err("native visibility query failed".to_string()),
            Ok(true),
        ]).expect_err("unknown visibility must abort the bulk toggle");
        assert!(error.contains("无法确认全部便签窗口的可见状态"));
        assert!(error.contains("native visibility query failed"));
    }
}


#[cfg(test)]
mod autostart_registry_read_tests {
    use super::handle_autostart_registry_read;
    use std::io::{Error, ErrorKind};

    #[test]
    fn readable_startup_value_is_enabled() {
        let result = handle_autostart_registry_read(Ok(()), |_| Ok("tick-note --background".to_string()));
        assert_eq!(result.expect("read should succeed"), true);
    }

    #[test]
    fn missing_run_key_is_disabled() {
        let result = handle_autostart_registry_read::<()>(
            Err(Error::new(ErrorKind::NotFound, "Run key missing")),
            |_| Ok("unused".to_string()),
        );
        assert_eq!(result.expect("missing key is a normal disabled state"), false);
    }

    #[test]
    fn denied_run_key_read_is_reported() {
        let result = handle_autostart_registry_read::<()>(
            Err(Error::new(ErrorKind::PermissionDenied, "access denied")),
            |_| Ok("unused".to_string()),
        );
        assert!(result.expect_err("access denial must not look disabled").contains("Failed to open"));
    }

    #[test]
    fn missing_startup_value_is_disabled() {
        let result = handle_autostart_registry_read(Ok(()), |_| {
            Err(Error::new(ErrorKind::NotFound, "Tick Note value missing"))
        });
        assert_eq!(result.expect("missing value is a normal disabled state"), false);
    }

    #[test]
    fn denied_startup_value_read_is_reported() {
        let result = handle_autostart_registry_read(Ok(()), |_| {
            Err(Error::new(ErrorKind::PermissionDenied, "access denied"))
        });
        assert!(result.expect_err("access denial must not look disabled").contains("Failed to read"));
    }
}


#[cfg(test)]
mod startup_initialization_error_tests {
    use super::startup_initialization_error;
    use std::io::ErrorKind;

    #[test]
    fn startup_initialization_errors_keep_context_and_original_message() {
        let error = startup_initialization_error(
            "Unable to initialize Tick Note database",
            "database is locked",
        );

        assert_eq!(error.kind(), ErrorKind::Other);
        assert_eq!(
            error.to_string(),
            "Unable to initialize Tick Note database: database is locked"
        );
    }
}

#[cfg(test)]
mod reminder_delivery_result_transaction_tests {
    use super::{persist_inactive_reminder_suppression, persist_reminder_delivery_result};
    use crate::storage;
    use rusqlite::params;
    use std::path::Path;

    fn add_pending_execution(connection: &rusqlite::Connection) {
        connection.execute(
            "INSERT INTO tasks (id, title, status, created_at, updated_at) VALUES ('atomic-task', 'Atomic task', 'todo', 1, 1)",
            [],
        ).unwrap();
        connection.execute(
            "INSERT INTO reminders (id, task_id, kind, trigger_at, lead_minutes, timezone, is_enabled, next_fire_at, created_at, updated_at) VALUES ('atomic-reminder', 'atomic-task', 'at_time', 100, 0, 'local', 1, 100, 1, 1)",
            [],
        ).unwrap();
        connection.execute(
            "INSERT INTO reminder_executions (id, reminder_id, occurrence_key, scheduled_at, fired_at, delivery_status) VALUES ('atomic-execution', 'atomic-reminder', '100', 100, 100, 'pending')",
            [],
        ).unwrap();
        connection.execute(
            "INSERT INTO reminder_delivery_state (execution_id, attempt_count, next_attempt_at, updated_at) VALUES ('atomic-execution', 1, 200, 1)",
            [],
        ).unwrap();
        connection.execute(
            "INSERT INTO reminder_snoozes (id, source_execution_id, snoozed_execution_id, scheduled_at, status, created_at) VALUES ('atomic-snooze', 'atomic-execution', 'atomic-execution', 300, 'pending', 1)",
            [],
        ).unwrap();
    }

    #[test]
    fn delivery_result_rolls_back_execution_and_delivery_state_when_snooze_update_fails() {
        let mut connection = storage::open(Path::new(":memory:")).unwrap();
        add_pending_execution(&connection);
        connection.execute_batch(
            "CREATE TRIGGER fail_atomic_snooze_delivery
             BEFORE UPDATE OF status ON reminder_snoozes
             BEGIN SELECT RAISE(ABORT, 'forced snooze update failure'); END;",
        ).unwrap();

        assert!(persist_reminder_delivery_result(
            &mut connection, "atomic-execution", "delivered", None, 400, Some("delivered")
        ).is_err());

        let state: (String, Option<String>, Option<String>, i64) = connection.query_row(
            "SELECT e.delivery_status, e.error_code, s.last_error, s.updated_at
             FROM reminder_executions e JOIN reminder_delivery_state s ON s.execution_id = e.id
             WHERE e.id = 'atomic-execution'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        ).unwrap();
        assert_eq!(state, ("pending".to_string(), None, None, 1));
        let snooze: String = connection.query_row(
            "SELECT status FROM reminder_snoozes WHERE id = 'atomic-snooze'", [], |row| row.get(0)
        ).unwrap();
        assert_eq!(snooze, "pending");
    }

    #[test]
    fn inactive_suppression_rolls_back_all_state_when_snooze_cancellation_fails() {
        let mut connection = storage::open(Path::new(":memory:")).unwrap();
        add_pending_execution(&connection);
        connection.execute_batch(
            "CREATE TRIGGER fail_atomic_snooze_cancel
             BEFORE UPDATE OF status ON reminder_snoozes
             BEGIN SELECT RAISE(ABORT, 'forced snooze cancellation failure'); END;",
        ).unwrap();

        assert!(persist_inactive_reminder_suppression(
            &mut connection, "atomic-execution", 400
        ).is_err());

        let state: (String, Option<i64>) = connection.query_row(
            "SELECT e.delivery_status, s.next_attempt_at
             FROM reminder_executions e JOIN reminder_delivery_state s ON s.execution_id = e.id
             WHERE e.id = 'atomic-execution'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).unwrap();
        assert_eq!(state, ("pending".to_string(), Some(200)));
        let snooze: String = connection.query_row(
            "SELECT status FROM reminder_snoozes WHERE id = 'atomic-snooze'", [], |row| row.get(0)
        ).unwrap();
        assert_eq!(snooze, "pending");
    }
}


#[cfg(test)]
mod task_note_link_validation_tests {
    use super::ensure_active_note_for_task;
    use crate::storage;
    use rusqlite::params;
    use std::path::Path;

    fn insert_note(connection: &rusqlite::Connection, id: &str) {
        connection.execute(
            "INSERT INTO notes (id, title, created_at, updated_at) VALUES (?1, 'Test note', 1, 1)",
            params![id],
        ).unwrap();
    }

    #[test]
    fn task_creation_accepts_only_active_notes() {
        let connection = storage::open(Path::new(":memory:")).unwrap();
        insert_note(&connection, "active-note");
        insert_note(&connection, "deleted-note");
        insert_note(&connection, "archived-note");
        connection.execute(
            "UPDATE notes SET deleted_at = 2 WHERE id = 'deleted-note'", []
        ).unwrap();
        connection.execute(
            "UPDATE notes SET archived_at = 2 WHERE id = 'archived-note'", []
        ).unwrap();

        assert!(ensure_active_note_for_task(&connection, "active-note").is_ok());
        assert!(ensure_active_note_for_task(&connection, "deleted-note").is_err());
        assert!(ensure_active_note_for_task(&connection, "archived-note").is_err());
        assert!(ensure_active_note_for_task(&connection, "missing-note").is_err());
    }

    #[test]
    fn inactive_note_validation_failure_leaves_task_and_event_tables_unchanged() {
        let connection = storage::open(Path::new(":memory:")).unwrap();
        insert_note(&connection, "deleted-note");
        connection.execute(
            "UPDATE notes SET deleted_at = 2 WHERE id = 'deleted-note'", []
        ).unwrap();

        let mut connection = connection;
        let tx = connection.transaction().unwrap();
        let validation = ensure_active_note_for_task(&tx, "deleted-note");
        assert!(validation.is_err());
        drop(tx);

        let tasks: i64 = connection.query_row(
            "SELECT COUNT(*) FROM tasks", [], |row| row.get(0)
        ).unwrap();
        let events: i64 = connection.query_row(
            "SELECT COUNT(*) FROM task_events", [], |row| row.get(0)
        ).unwrap();
        assert_eq!(tasks, 0);
        assert_eq!(events, 0);
    }
}




#[cfg(test)]
mod multiple_task_reminder_schedule_tests {
    use super::update_task_reminder_schedule;
    use crate::storage;
    use rusqlite::params;
    use std::path::Path;

    fn seeded_connection() -> rusqlite::Connection {
        let connection = storage::open(Path::new(":memory:")).unwrap();
        connection.execute(
            "INSERT INTO tasks (id, title, status, due_at, created_at, updated_at)
             VALUES ('task', 'Task', 'todo', 500, 1, 1)",
            [],
        ).unwrap();
        for (id, lead, enabled) in [("first", 10_i64, 1_i64), ("second", 30, 0)] {
            connection.execute(
                "INSERT INTO reminders (id, task_id, kind, trigger_at, lead_minutes, is_enabled, next_fire_at, created_at, updated_at)
                 VALUES (?1, 'task', 'before_due', 500, ?2, ?3, ?4, 1, 1)",
                params![id, lead, enabled, 500 - lead * 60],
            ).unwrap();
            let execution_id = format!("{id}-execution");
            let snooze_id = format!("{id}-snooze");
            connection.execute(
                "INSERT INTO reminder_executions (id, reminder_id, occurrence_key, scheduled_at, fired_at, delivery_status)
                 VALUES (?1, ?2, 'old', 500, 500, 'pending')",
                params![execution_id, id],
            ).unwrap();
            connection.execute(
                "INSERT INTO reminder_delivery_state (execution_id, attempt_count, next_attempt_at, updated_at)
                 VALUES (?1, 1, 500, 1)",
                params![execution_id],
            ).unwrap();
            connection.execute(
                "INSERT INTO reminder_snoozes (id, source_execution_id, snoozed_execution_id, scheduled_at, status, created_at)
                 VALUES (?1, ?2, ?2, 600, 'pending', 1)",
                params![snooze_id, execution_id],
            ).unwrap();
        }
        connection
    }

    #[test]
    fn due_date_change_resynchronizes_every_reminder_and_cancels_old_deliveries() {
        let mut connection = seeded_connection();
        let tx = connection.transaction().unwrap();
        update_task_reminder_schedule(&tx, "task", Some(500), Some(900), "todo", 200).unwrap();
        tx.commit().unwrap();

        let schedules: Vec<(String, i64, i64, bool)> = {
            let mut statement = connection.prepare(
                "SELECT id, trigger_at, next_fire_at, is_enabled FROM reminders WHERE task_id = 'task' ORDER BY id",
            ).unwrap();
            statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
                .unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap()
        };
        assert_eq!(schedules, vec![
            ("first".to_string(), 900, 300, true),
            ("second".to_string(), 900, -900, false),
        ]);

        let deliveries: Vec<(String, String, Option<i64>, String)> = {
            let mut statement = connection.prepare(
                "SELECT e.id, e.delivery_status, s.next_attempt_at, z.status
                 FROM reminder_executions e
                 JOIN reminder_delivery_state s ON s.execution_id = e.id
                 JOIN reminder_snoozes z ON z.snoozed_execution_id = e.id
                 ORDER BY e.id",
            ).unwrap();
            statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
                .unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap()
        };
        assert_eq!(deliveries, vec![
            ("first-execution".to_string(), "skipped".to_string(), None, "cancelled".to_string()),
            ("second-execution".to_string(), "skipped".to_string(), None, "cancelled".to_string()),
        ]);
    }

    #[test]
    fn clearing_then_setting_due_date_refreshes_paused_reminder_schedule_without_enabling_it() {
        let mut connection = seeded_connection();
        {
            let tx = connection.transaction().unwrap();
            update_task_reminder_schedule(&tx, "task", Some(500), None, "todo", 200).unwrap();
            tx.commit().unwrap();
        }
        let disabled_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM reminders WHERE task_id = 'task' AND is_enabled = 0",
            [], |row| row.get(0),
        ).unwrap();
        assert_eq!(disabled_count, 2, "clearing the due date disables all reminders");

        {
            let tx = connection.transaction().unwrap();
            update_task_reminder_schedule(&tx, "task", None, Some(2000), "todo", 300).unwrap();
            tx.commit().unwrap();
        }

        let schedules: Vec<(String, i64, i64, bool)> = {
            let mut statement = connection.prepare(
                "SELECT id, trigger_at, next_fire_at, is_enabled FROM reminders WHERE task_id = 'task' ORDER BY id",
            ).unwrap();
            statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
                .unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap()
        };
        assert_eq!(schedules, vec![
            ("first".to_string(), 2000, 1400, false),
            ("second".to_string(), 2000, 200, false),
        ]);
    }

    #[test]
    fn unchanged_task_due_date_preserves_advanced_sibling_schedules_and_deliveries() {
        let mut connection = seeded_connection();
        connection.execute(
            "UPDATE reminders SET next_fire_at = CASE id WHEN 'first' THEN 1500 ELSE 2500 END",
            [],
        ).unwrap();
        let tx = connection.transaction().unwrap();
        update_task_reminder_schedule(&tx, "task", Some(500), Some(500), "todo", 200).unwrap();
        tx.commit().unwrap();

        let schedules: Vec<(String, i64)> = {
            let mut statement = connection.prepare(
                "SELECT id, next_fire_at FROM reminders WHERE task_id = 'task' ORDER BY id",
            ).unwrap();
            statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap()
        };
        assert_eq!(schedules, vec![
            ("first".to_string(), 1500),
            ("second".to_string(), 2500),
        ]);

        let statuses: Vec<(String, String)> = {
            let mut statement = connection.prepare(
                "SELECT r.id, e.delivery_status FROM reminders r
                 JOIN reminder_executions e ON e.reminder_id = r.id ORDER BY r.id",
            ).unwrap();
            statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap()
        };
        assert_eq!(statuses, vec![
            ("first".to_string(), "pending".to_string()),
            ("second".to_string(), "pending".to_string()),
        ]);
    }
}



#[cfg(test)]
mod recurring_reminder_restore_tests {
    use super::restore_task_record;
    use crate::storage;
    use rusqlite::params;
    use std::path::Path;

    #[test]
    fn restore_advances_overdue_recurring_reminders_but_preserves_pause_and_expires_one_shots() {
        let mut connection = storage::open(Path::new(":memory:")).unwrap();
        let now = super::now_unix();
        connection.execute(
            "INSERT INTO tasks (id, title, status, deleted_at, created_at, updated_at)
             VALUES ('task', 'Task', 'todo', ?1, 1, 1)",
            params![now - 1],
        ).unwrap();

        for (id, rule, trigger_at, enabled) in [
            ("daily", Some("daily"), now - 10 * 86_400, 1_i64),
            ("weekly", Some("weekly"), now - 30 * 86_400, 1),
            ("monthly", Some("monthly"), now - 120 * 86_400, 1),
            ("paused", Some("daily"), now - 10 * 86_400, 0),
            ("paused-weekly", Some("weekly"), now - 30 * 86_400, 0),
            ("paused-monthly", Some("monthly"), now - 120 * 86_400, 0),
            ("one-shot", None, now - 10 * 86_400, 1),
        ] {
            connection.execute(
                "INSERT INTO reminders (id, task_id, kind, trigger_at, lead_minutes, recurrence_rule, is_enabled, next_fire_at, created_at, updated_at)
                 VALUES (?1, 'task', 'at_time', ?2, 0, ?3, ?4, ?2, 1, 1)",
                params![id, trigger_at, rule, enabled],
            ).unwrap();
        }

        {
            let tx = connection.transaction().unwrap();
            restore_task_record(&tx, "task", now).unwrap();
            tx.commit().unwrap();
        }

        let states: Vec<(String, bool, Option<i64>)> = {
            let mut statement = connection.prepare(
                "SELECT id, is_enabled, next_fire_at FROM reminders ORDER BY id",
            ).unwrap();
            statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                .unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap()
        };
        for (id, enabled, next_fire_at) in states {
            match id.as_str() {
                "daily" | "weekly" | "monthly" => {
                    assert!(enabled, "{id} recurring reminder should remain enabled");
                    assert!(next_fire_at.unwrap() > now, "{id} should advance to a future occurrence");
                }
                "paused" | "paused-weekly" | "paused-monthly" => {
                    assert!(!enabled, "manually paused recurring reminder {id} should stay paused");
                    assert!(
                        next_fire_at.unwrap() > now,
                        "paused recurring reminder {id} should advance while remaining disabled"
                    );
                }
                "one-shot" => assert!(!enabled, "expired one-shot reminder should be disabled"),
                _ => unreachable!(),
            }
        }
    }
}


#[cfg(test)]
mod atomic_task_reminder_creation_tests {
    use super::create_task_with_reminder_record;
    use crate::storage;
    use std::path::Path;

    #[test]
    fn creates_task_and_reminder_together() {
        let mut connection = storage::open(Path::new(":memory:")).unwrap();
        let task_id = create_task_with_reminder_record(
            &mut connection, "Plan release", Some(2_000), 2, None, 15, Some("weekly"), 1_000,
        ).unwrap();
        let task: (String, Option<i64>) = connection.query_row(
            "SELECT title, due_at FROM tasks WHERE id = ?1", [&task_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).unwrap();
        let reminder: (String, i64, Option<String>, Option<i64>, bool) = connection.query_row(
            "SELECT task_id, lead_minutes, recurrence_rule, next_fire_at, is_enabled FROM reminders WHERE task_id = ?1",
            [&task_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        ).unwrap();
        assert_eq!(task, ("Plan release".to_string(), Some(2_000)));
        assert_eq!(reminder, (task_id, 15, Some("weekly".to_string()), Some(1_100), true));
    }

    #[test]
    fn creates_task_without_reminder_when_no_due_date_is_selected() {
        let mut connection = storage::open(Path::new(":memory:")).unwrap();
        let task_id = create_task_with_reminder_record(
            &mut connection, "Capture idea", None, 2, None, 0, None, 1_000,
        ).unwrap();
        let task_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM tasks WHERE id = ?1", [&task_id], |row| row.get(0),
        ).unwrap();
        let reminder_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM reminders WHERE task_id = ?1", [&task_id], |row| row.get(0),
        ).unwrap();
        assert_eq!(task_count, 1);
        assert_eq!(reminder_count, 0);
    }

    #[test]
    fn reminder_insert_failure_rolls_back_the_task() {
        let mut connection = storage::open(Path::new(":memory:")).unwrap();
        connection.execute_batch(
            "CREATE TRIGGER reject_reminder BEFORE INSERT ON reminders
             BEGIN SELECT RAISE(ABORT, 'forced reminder failure'); END;",
        ).unwrap();

        assert!(create_task_with_reminder_record(
            &mut connection, "Atomic rollback", Some(2_000), 2, None, 0, None, 1_000,
        ).is_err());
        let task_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM tasks WHERE title = 'Atomic rollback'", [], |row| row.get(0),
        ).unwrap();
        let event_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM task_events WHERE task_id IN (SELECT id FROM tasks WHERE title = 'Atomic rollback')",
            [], |row| row.get(0),
        ).unwrap();
        assert_eq!(task_count, 0);
        assert_eq!(event_count, 0);
    }

    #[test]
    fn invalid_reminder_options_do_not_leave_a_partial_task() {
        let mut connection = storage::open(Path::new(":memory:")).unwrap();
        assert!(create_task_with_reminder_record(
            &mut connection, "Broken setup", Some(2_000), 2, None, 0, Some("yearly"), 1_000,
        ).is_err());
        let task_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM tasks WHERE title = 'Broken setup'", [], |row| row.get(0),
        ).unwrap();
        let reminder_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM reminders r JOIN tasks t ON t.id = r.task_id WHERE t.title = 'Broken setup'",
            [], |row| row.get(0),
        ).unwrap();
        assert_eq!(task_count, 0);
        assert_eq!(reminder_count, 0);
    }
}


#[cfg(test)]
mod reminder_popup_execution_validation_tests {
    use super::validate_reminder_execution_for_task;
    use crate::storage;
    use rusqlite::Connection;
    use std::path::Path;

    fn seeded_connection() -> Connection {
        let connection = storage::open(Path::new(":memory:"))
            .expect("in-memory app database should initialize");
        connection.execute(
            "INSERT INTO tasks (id, title, created_at, updated_at)
             VALUES ('task-a', 'Reminder task', 1, 1)",
            [],
        ).expect("task should be inserted");
        connection.execute(
            "INSERT INTO reminders
             (id, task_id, kind, trigger_at, is_enabled, next_fire_at, created_at, updated_at)
             VALUES ('reminder-a', 'task-a', 'due_time', 100, 1, 100, 1, 1)",
            [],
        ).expect("reminder should be inserted");
        connection.execute(
            "INSERT INTO reminder_executions
             (id, reminder_id, occurrence_key, scheduled_at, fired_at, delivery_status)
             VALUES ('execution-a', 'reminder-a', 'once', 100, 100, 'delivered')",
            [],
        ).expect("execution should be inserted");
        connection
    }

    #[test]
    fn matching_active_execution_is_accepted() {
        let connection = seeded_connection();
        assert!(validate_reminder_execution_for_task(&connection, "task-a", "execution-a").is_ok());
    }

    #[test]
    fn mismatched_task_or_unknown_execution_is_rejected() {
        let connection = seeded_connection();
        assert!(validate_reminder_execution_for_task(&connection, "another-task", "execution-a").is_err());
        assert!(validate_reminder_execution_for_task(&connection, "task-a", "missing-execution").is_err());
    }

    #[test]
    fn skipped_execution_is_rejected() {
        let connection = seeded_connection();
        connection.execute(
            "UPDATE reminder_executions SET delivery_status = 'skipped' WHERE id = 'execution-a'",
            [],
        ).expect("execution should be skipped");
        assert!(validate_reminder_execution_for_task(&connection, "task-a", "execution-a").is_err());
    }

    #[test]
    fn old_execution_cannot_target_recreated_task_with_same_id() {
        let connection = seeded_connection();
        connection.execute("DELETE FROM tasks WHERE id = 'task-a'", [])
            .expect("old task should be removed");
        connection.execute(
            "INSERT INTO tasks (id, title, created_at, updated_at)
             VALUES ('task-a', 'Restored replacement task', 2, 2)",
            [],
        ).expect("replacement task should be inserted");
        connection.execute(
            "INSERT INTO reminders
             (id, task_id, kind, trigger_at, is_enabled, next_fire_at, created_at, updated_at)
             VALUES ('reminder-b', 'task-a', 'due_time', 200, 1, 200, 2, 2)",
            [],
        ).expect("replacement reminder should be inserted");
        connection.execute(
            "INSERT INTO reminder_executions
             (id, reminder_id, occurrence_key, scheduled_at, fired_at, delivery_status)
             VALUES ('execution-b', 'reminder-b', 'once', 200, 200, 'delivered')",
            [],
        ).expect("replacement execution should be inserted");

        assert!(validate_reminder_execution_for_task(&connection, "task-a", "execution-a").is_err());
        assert!(validate_reminder_execution_for_task(&connection, "task-a", "execution-b").is_ok());
    }
}
