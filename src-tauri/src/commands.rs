//! Tauri commands. The webview never supplies local file paths: files are picked in
//! native dialogs opened from Rust, or arrive through the window's drag-and-drop event.

use std::path::PathBuf;
use std::sync::Arc;

use rubberduck_core::{Backend, Entry, as_dir, normalize};
use rubberduck_s3::{S3Backend, S3Config};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, DragDropEvent, Emitter, Manager, Window, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tokio::sync::Mutex;

use crate::connections::{self, Saved, Store};

struct Active {
    backend: Arc<dyn Backend>,
    cwd: String,
}

#[derive(Default)]
pub struct AppState {
    active: Mutex<Option<Active>>,
}

type Res<T> = Result<T, String>;

fn store(app: &AppHandle) -> Res<Store> {
    Ok(Store::new(
        &app.path().app_config_dir().map_err(|e| e.to_string())?,
    ))
}

async fn current(state: &AppState) -> Res<(Arc<dyn Backend>, String)> {
    let guard = state.active.lock().await;
    let a = guard.as_ref().ok_or("not connected")?;
    Ok((a.backend.clone(), a.cwd.clone()))
}

/// Runs a native dialog off the async workers' hot path.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Res<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())
}

#[derive(Deserialize)]
pub struct NewConnection {
    name: String,
    #[serde(flatten)]
    cfg: S3Config,
    /// Required when creating; when editing, empty means "keep the stored secret".
    #[serde(default)]
    secret_access_key: String,
}

#[tauri::command]
pub fn list_connections(app: AppHandle) -> Res<Vec<Saved>> {
    store(&app)?.load()
}

#[tauri::command]
pub fn save_connection(app: AppHandle, input: NewConnection) -> Res<Saved> {
    input.cfg.validate().map_err(|e| e.to_string())?;
    if input.name.trim().is_empty() {
        return Err("name is empty".into());
    }
    if input.secret_access_key.is_empty() {
        return Err("secret key is empty".into());
    }
    let store = store(&app)?;
    let mut all = store.load()?;
    let saved = Saved {
        id: uuid::Uuid::new_v4().to_string(),
        name: input.name.trim().into(),
        cfg: input.cfg,
    };
    connections::set_secret(&saved.id, &input.secret_access_key)?;
    all.push(saved.clone());
    if let Err(e) = store.save_all(&all) {
        connections::delete_secret(&saved.id);
        return Err(e);
    }
    Ok(saved)
}

#[tauri::command]
pub fn update_connection(app: AppHandle, id: String, input: NewConnection) -> Res<Saved> {
    input.cfg.validate().map_err(|e| e.to_string())?;
    if input.name.trim().is_empty() {
        return Err("name is empty".into());
    }
    let store = store(&app)?;
    let mut all = store.load()?;
    let saved = all
        .iter_mut()
        .find(|c| c.id == id)
        .ok_or("unknown connection")?;
    saved.name = input.name.trim().into();
    saved.cfg = input.cfg;
    let updated = saved.clone();
    store.save_all(&all)?;
    if !input.secret_access_key.is_empty() {
        connections::set_secret(&id, &input.secret_access_key)?;
    }
    Ok(updated)
}

#[tauri::command]
pub fn delete_connection(app: AppHandle, id: String) -> Res<()> {
    let store = store(&app)?;
    let mut all = store.load()?;
    all.retain(|c| c.id != id);
    store.save_all(&all)?;
    connections::delete_secret(&id);
    Ok(())
}

#[tauri::command]
pub async fn connect(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    id: String,
) -> Res<Vec<Entry>> {
    let saved = store(&app)?
        .load()?
        .into_iter()
        .find(|c| c.id == id)
        .ok_or("unknown connection")?;
    let secret = connections::get_secret(&saved.id)?;
    let backend: Arc<dyn Backend> =
        Arc::new(S3Backend::connect(&saved.cfg, &secret).map_err(|e| e.to_string())?);
    // List the root first so a wrong endpoint or key fails here, not on the first click.
    let entries = backend.list("").await.map_err(|e| e.to_string())?;
    *state.active.lock().await = Some(Active {
        backend,
        cwd: String::new(),
    });
    Ok(entries)
}

#[tauri::command]
pub async fn disconnect(state: tauri::State<'_, AppState>) -> Res<()> {
    *state.active.lock().await = None;
    Ok(())
}

#[tauri::command]
pub async fn list(state: tauri::State<'_, AppState>, dir: String) -> Res<Vec<Entry>> {
    let dir = as_dir(&dir).map_err(|e| e.to_string())?;
    let (backend, _) = current(&state).await?;
    let entries = backend.list(&dir).await.map_err(|e| e.to_string())?;
    if let Some(a) = state.active.lock().await.as_mut() {
        a.cwd = dir;
    }
    Ok(entries)
}

async fn upload_paths(state: &AppState, paths: Vec<PathBuf>) -> Res<(usize, usize)> {
    let (backend, cwd) = current(state).await?;
    let (mut done, mut skipped) = (0, 0);
    for p in paths {
        let Some(name) = p
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|_| p.is_file())
        else {
            skipped += 1; // folders are not supported yet
            continue;
        };
        backend
            .upload(&p, &format!("{cwd}{name}"))
            .await
            .map_err(|e| format!("{name}: {e}"))?;
        done += 1;
    }
    Ok((done, skipped))
}

#[tauri::command]
pub async fn upload_files(app: AppHandle, state: tauri::State<'_, AppState>) -> Res<usize> {
    current(&state).await?;
    let picked = blocking(move || app.dialog().file().blocking_pick_files()).await?;
    let paths = picked
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| p.into_path().ok())
        .collect();
    Ok(upload_paths(&state, paths).await?.0)
}

/// Returns false if the user cancelled the save dialog.
#[tauri::command]
pub async fn download(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    path: String,
) -> Res<bool> {
    let key = normalize(&path).map_err(|e| e.to_string())?;
    let (backend, _) = current(&state).await?;
    let name = key.rsplit('/').next().unwrap_or("download").to_string();
    let dest =
        blocking(move || app.dialog().file().set_file_name(name).blocking_save_file()).await?;
    let Some(dest) = dest.and_then(|p| p.into_path().ok()) else {
        return Ok(false);
    };
    backend
        .download(&key, &dest)
        .await
        .map_err(|e| e.to_string())?;
    Ok(true)
}

/// Asks for confirmation in a native dialog, then deletes. Returns false if declined.
#[tauri::command]
pub async fn remove(app: AppHandle, state: tauri::State<'_, AppState>, path: String) -> Res<bool> {
    let key = normalize(&path).map_err(|e| e.to_string())?;
    let (backend, _) = current(&state).await?;
    let what = if key.ends_with('/') {
        "this folder and everything in it"
    } else {
        "this file"
    };
    let msg = format!("Delete {what}?\n\n{key}");
    let ok = blocking(move || {
        app.dialog()
            .message(msg)
            .title("Delete")
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom(
                "Delete".into(),
                "Cancel".into(),
            ))
            .blocking_show()
    })
    .await?;
    if !ok {
        return Ok(false);
    }
    backend.delete(&key).await.map_err(|e| e.to_string())?;
    Ok(true)
}

#[tauri::command]
pub async fn make_dir(state: tauri::State<'_, AppState>, name: String) -> Res<()> {
    let name = name.trim();
    if name.is_empty() || name.contains('/') {
        return Err("folder name must not be empty or contain '/'".into());
    }
    let (backend, cwd) = current(&state).await?;
    backend
        .mkdir(&format!("{cwd}{name}/"))
        .await
        .map_err(|e| e.to_string())
}

#[derive(Serialize, Clone)]
struct Dropped {
    uploaded: usize,
    skipped: usize,
    error: Option<String>,
}

pub fn on_window_event(window: &Window, event: &WindowEvent) {
    if let WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) = event {
        let (window, paths) = (window.clone(), paths.clone());
        tauri::async_runtime::spawn(async move {
            let state = window.state::<AppState>();
            let result = upload_paths(&state, paths).await;
            let payload = match result {
                Ok((uploaded, skipped)) => Dropped {
                    uploaded,
                    skipped,
                    error: None,
                },
                Err(e) => Dropped {
                    uploaded: 0,
                    skipped: 0,
                    error: Some(e),
                },
            };
            let _ = window.emit("drop-finished", payload);
        });
    }
}
