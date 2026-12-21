//! "Trazer do Echo": copia para o computador as músicas que estão só no aparelho
//! (Artista/Álbum/arquivo, com .lrc e capa) e as põe na biblioteca.
use crate::util::*;
use crate::AppState;
use rusqlite::params;
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::{Emitter, State};

#[derive(Serialize, Clone)]
struct Progress {
    done: usize,
    total: usize,
    current: String,
}

fn import_root(state: &AppState) -> Res<PathBuf> {
    let conn = state.db.lock().unwrap();
    if let Some(p) = crate::db::get_setting(&conn, "import_folder") {
        return Ok(PathBuf::from(p));
    }
    let folders: Vec<String> = crate::db::get_setting(&conn, "library_folders")
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    folders.first().map(|f| Path::new(f).join("Do Echo")).ok_or("Adicione uma pasta de músicas antes.".into())
}

#[tauri::command]
pub fn set_import_folder(state: State<AppState>, folder: String) -> Res<()> {
    let conn = state.db.lock().unwrap();
    crate::db::set_setting(&conn, "import_folder", &folder).map_err(err)
}

#[tauri::command]
pub async fn import_from_device<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: State<'_, AppState>, rels: Vec<String>) -> Res<usize> {
    let root = import_root(&state)?;
    let rows: Vec<(String, String, String, String)> = {
        let conn = state.db.lock().unwrap();
        rels.iter()
            .filter_map(|r| {
                conn.query_row(
                    "SELECT abs_path, album_artist, album, rel FROM device_tracks WHERE rel=?1",
                    params![r],
                    |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?)),
                )
                .ok()
            })
            .collect()
    };
    let total = rows.len();
    let app2 = app.clone();
    let copied = tauri::async_runtime::spawn_blocking(move || -> Res<usize> {
        let mut n = 0;
        for (i, (abs, aa, album, rel)) in rows.into_iter().enumerate() {
            let _ = app2.emit("import-progress", Progress { done: i, total, current: rel.clone() });
            let src = Path::new(&abs);
            let dir = root.join(safe_name(&aa, 60)).join(safe_name(&album, 80));
            std::fs::create_dir_all(&dir).map_err(err)?;
            let name = src.file_name().ok_or("arquivo sem nome")?;
            let dest = dir.join(name);
            if !dest.exists() {
                std::fs::copy(src, &dest).map_err(|e| format!("{rel}: {e}"))?;
            }
            if let Some(l) = crate::library::lrc_path(src) {
                let _ = std::fs::copy(&l, dest.with_extension("lrc"));
            }
            if let Some(c) = src.parent().and_then(crate::library::folder_cover) {
                let to = dir.join(c.file_name().unwrap());
                if !to.exists() {
                    let _ = std::fs::copy(&c, to);
                }
            }
            n += 1;
        }
        let _ = app2.emit("import-progress", Progress { done: total, total, current: String::new() });
        Ok(n)
    })
    .await
    .map_err(err)??;
    // a pasta de importação precisa estar na biblioteca
    let root = import_root(&state)?;
    let mut folders = crate::library::library_folders(&state);
    let r = root.to_string_lossy().to_string();
    if !folders.iter().any(|f| r.starts_with(f.as_str())) {
        folders.push(r);
        let conn = state.db.lock().unwrap();
        crate::db::set_setting(&conn, "library_folders", &serde_json::to_string(&folders).map_err(err)?).map_err(err)?;
    }
    Ok(copied)
}
