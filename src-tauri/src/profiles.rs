//! Perfis por player: cada Echo ganha um id em /.k7/device.json e o K7 lembra
//! a seleção (álbuns, playlists, podcasts, livros) de cada um.
use crate::util::*;
use crate::AppState;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tauri::State;

#[derive(Serialize, Deserialize, Clone)]
pub struct Profile {
    pub id: i64,
    pub name: String,
    pub device_uuid: Option<String>,
    pub model: String,
    pub active: bool,
    pub albums: i64,
}

#[derive(Serialize, Deserialize)]
struct DeviceFile {
    uuid: String,
    #[serde(default)]
    name: String,
}

fn card_uuid(card: &Path) -> Option<String> {
    let s = std::fs::read_to_string(card.join(".k7").join("device.json")).ok()?;
    serde_json::from_str::<DeviceFile>(&s).ok().map(|d| d.uuid)
}

pub fn active(conn: &rusqlite::Connection) -> i64 {
    crate::db::get_setting(conn, "active_profile").and_then(|v| v.parse().ok()).unwrap_or(1)
}

fn set_active(conn: &rusqlite::Connection, id: i64) {
    let _ = crate::db::set_setting(conn, "active_profile", &id.to_string());
}

/// Chamado ao detectar o cartão: ativa o perfil daquele player (criando um se for novo).
pub fn follow_card(state: &AppState, card: &Path, model: &str) {
    let Some(uuid) = card_uuid(card) else { return };
    let conn = state.db.lock().unwrap();
    let found: Option<i64> = conn
        .query_row("SELECT id FROM profiles WHERE device_uuid=?1", params![uuid], |r| r.get(0))
        .optional()
        .ok()
        .flatten();
    let id = match found {
        Some(id) => id,
        None => {
            let n: i64 = conn.query_row("SELECT COUNT(*) FROM profiles", [], |r| r.get(0)).unwrap_or(1);
            let _ = conn.execute(
                "INSERT INTO profiles(name,device_uuid,model,created) VALUES(?1,?2,?3,?4)",
                params![format!("{} {}", if model.is_empty() { "Player" } else { model }, n + 1), uuid, model, now()],
            );
            conn.last_insert_rowid()
        }
    };
    if active(&conn) != id {
        set_active(&conn, id);
    }
}

/// Chamado ao sincronizar: grava o id do player no cartão (se ainda não tiver).
/// Cartão novo num perfil que já tem player? Cria um perfil novo para ele.
pub fn bind_card(state: &AppState, card: &Path, model: &str) -> Res<i64> {
    if card_uuid(card).is_some() {
        follow_card(state, card, model);
        let conn = state.db.lock().unwrap();
        return Ok(active(&conn));
    }
    let conn = state.db.lock().unwrap();
    let cur = active(&conn);
    let cur_uuid: Option<String> = conn
        .query_row("SELECT device_uuid FROM profiles WHERE id=?1", params![cur], |r| r.get(0))
        .optional()
        .map_err(err)?
        .flatten();
    let uuid = uuid::Uuid::new_v4().to_string();
    let id = if cur_uuid.is_none() {
        conn.execute("UPDATE profiles SET device_uuid=?2, model=?3 WHERE id=?1", params![cur, uuid, model]).map_err(err)?;
        cur
    } else {
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM profiles", [], |r| r.get(0)).unwrap_or(1);
        conn.execute(
            "INSERT INTO profiles(name,device_uuid,model,created) VALUES(?1,?2,?3,?4)",
            params![format!("{} {}", if model.is_empty() { "Player" } else { model }, n + 1), uuid, model, now()],
        )
        .map_err(err)?;
        let id = conn.last_insert_rowid();
        set_active(&conn, id);
        id
    };
    let name: String = conn.query_row("SELECT name FROM profiles WHERE id=?1", params![id], |r| r.get(0)).unwrap_or_default();
    let dir = card.join(".k7");
    std::fs::create_dir_all(&dir).map_err(err)?;
    std::fs::write(dir.join("device.json"), serde_json::to_vec_pretty(&DeviceFile { uuid, name }).unwrap()).map_err(err)?;
    Ok(id)
}

#[tauri::command]
pub fn list_profiles(state: State<AppState>) -> Res<Vec<Profile>> {
    let conn = state.db.lock().unwrap();
    let act = active(&conn);
    let mut st = conn
        .prepare("SELECT p.id,p.name,p.device_uuid,p.model,(SELECT COUNT(*) FROM sync_albums_p s WHERE s.profile_id=p.id) FROM profiles p ORDER BY p.id")
        .map_err(err)?;
    let v = st
        .query_map([], |r| {
            Ok(Profile { id: r.get(0)?, name: r.get(1)?, device_uuid: r.get(2)?, model: r.get(3)?, active: r.get::<_, i64>(0)? == act, albums: r.get(4)? })
        })
        .map_err(err)?
        .flatten()
        .collect();
    Ok(v)
}

#[tauri::command]
pub fn switch_profile(state: State<AppState>, id: i64) -> Res<()> {
    let conn = state.db.lock().unwrap();
    set_active(&conn, id);
    Ok(())
}

#[tauri::command]
pub fn rename_profile(state: State<AppState>, id: i64, name: String) -> Res<()> {
    let conn = state.db.lock().unwrap();
    conn.execute("UPDATE profiles SET name=?2 WHERE id=?1", params![id, name.trim()]).map_err(err)?;
    Ok(())
}

/// Novo perfil, copiando a seleção do atual (útil para um segundo player parecido).
#[tauri::command]
pub fn create_profile(state: State<AppState>, name: String, copy_current: bool) -> Res<i64> {
    let conn = state.db.lock().unwrap();
    let cur = active(&conn);
    conn.execute("INSERT INTO profiles(name,created) VALUES(?1,?2)", params![name.trim(), now()]).map_err(err)?;
    let id = conn.last_insert_rowid();
    if copy_current {
        for (t, c) in [("sync_albums_p", "album_key"), ("sync_playlists_p", "playlist_id"), ("sync_podcasts_p", "podcast_id"), ("sync_books_p", "book_id")] {
            conn.execute(&format!("INSERT OR IGNORE INTO {t}(profile_id,{c}) SELECT ?1,{c} FROM {t} WHERE profile_id=?2"), params![id, cur]).map_err(err)?;
        }
    }
    Ok(id)
}

#[tauri::command]
pub fn delete_profile(state: State<AppState>, id: i64) -> Res<()> {
    let conn = state.db.lock().unwrap();
    let n: i64 = conn.query_row("SELECT COUNT(*) FROM profiles", [], |r| r.get(0)).map_err(err)?;
    if n <= 1 {
        return Err("É preciso ter pelo menos um perfil.".into());
    }
    for t in ["sync_albums_p", "sync_playlists_p", "sync_podcasts_p", "sync_books_p"] {
        conn.execute(&format!("DELETE FROM {t} WHERE profile_id=?1"), params![id]).map_err(err)?;
    }
    conn.execute("DELETE FROM profiles WHERE id=?1", params![id]).map_err(err)?;
    if active(&conn) == id {
        let first: i64 = conn.query_row("SELECT MIN(id) FROM profiles", [], |r| r.get(0)).map_err(err)?;
        set_active(&conn, first);
    }
    Ok(())
}
