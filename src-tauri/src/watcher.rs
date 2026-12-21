//! Vigia as pastas de música e de audiolivros: quando algo muda, avisa a interface
//! (que relê só o que mudou).
use crate::AppState;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};

pub fn start(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    let (enabled, folders) = {
        let conn = state.db.lock().unwrap();
        let on = crate::db::get_setting(&conn, "watch_folders").as_deref() != Some("0");
        let mut f: Vec<String> = crate::db::get_setting(&conn, "library_folders").and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        if let Some(a) = crate::db::get_setting(&conn, "audiobook_folder") {
            f.push(a);
        }
        (on, f)
    };
    let mut slot = state.watcher.lock().unwrap();
    *slot = None;
    if !enabled || folders.is_empty() {
        return;
    }
    let (tx, rx) = mpsc::channel();
    let Ok(mut w) = RecommendedWatcher::new(tx, notify::Config::default()) else { return };
    for f in &folders {
        let _ = w.watch(Path::new(f), RecursiveMode::Recursive);
    }
    *slot = Some(w);
    let handle = app.clone();
    std::thread::spawn(move || {
        // junta as mudanças por 4 s antes de avisar (copiar um álbum gera dezenas de eventos)
        let mut pending: Option<Instant> = None;
        loop {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(Ok(ev)) => {
                    let relevant = ev.paths.iter().any(|p| {
                        let n = p.to_string_lossy().to_lowercase();
                        !n.ends_with(".part") && !n.ends_with(".k7tmp") && !n.contains("/.") && !n.contains("\\.")
                    });
                    if relevant && !matches!(ev.kind, notify::EventKind::Access(_)) {
                        pending = Some(Instant::now());
                    }
                }
                Ok(Err(_)) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            if let Some(t) = pending {
                if t.elapsed() > Duration::from_secs(4) {
                    pending = None;
                    let _ = handle.emit("library-changed", ());
                }
            }
        }
    });
}

#[tauri::command]
pub fn set_watch(app: tauri::AppHandle, state: tauri::State<AppState>, enabled: bool) -> Result<(), String> {
    {
        let conn = state.db.lock().unwrap();
        crate::db::set_setting(&conn, "watch_folders", if enabled { "1" } else { "0" }).map_err(|e| e.to_string())?;
    }
    start(&app);
    Ok(())
}

#[tauri::command]
pub fn restart_watch(app: tauri::AppHandle) {
    start(&app);
}
