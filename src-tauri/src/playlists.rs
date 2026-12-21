use crate::library::{row_to_track, Track};
use crate::util::*;
use crate::AppState;
use rusqlite::params;
use serde::Serialize;
use tauri::State;

#[derive(Serialize)]
pub struct Playlist {
    pub id: i64,
    pub name: String,
    pub tracks: i64,
    pub duration_ms: i64,
    pub selected: bool,
    pub smart: bool,
}

#[tauri::command]
pub fn list_playlists(state: State<AppState>) -> Res<Vec<Playlist>> {
    let conn = state.db.lock().unwrap();
    let mut st = conn
        .prepare(
            "SELECT p.id, p.name, COUNT(t.id), COALESCE(SUM(t.duration_ms),0),
                    (SELECT 1 FROM sync_playlists s WHERE s.playlist_id=p.id), p.rules IS NOT NULL
             FROM playlists p LEFT JOIN playlist_items i ON i.playlist_id=p.id
             LEFT JOIN tracks t ON t.id=i.track_id
             GROUP BY p.id ORDER BY lower(p.name)",
        )
        .map_err(err)?;
    let v = st
        .query_map([], |r| {
            Ok(Playlist {
                id: r.get(0)?,
                name: r.get(1)?,
                tracks: r.get(2)?,
                duration_ms: r.get(3)?,
                selected: r.get::<_, Option<i64>>(4)?.is_some(),
                smart: r.get::<_, i64>(5)? != 0,
            })
        })
        .map_err(err)?
        .flatten()
        .collect();
    // as inteligentes: contagem calculada pelas regras
    let mut v: Vec<Playlist> = v;
    for p in v.iter_mut().filter(|p| p.smart) {
        if let Some(r) = rules_of(&conn, p.id) {
            let ids = smart_ids(&conn, &r).unwrap_or_default();
            p.tracks = ids.len() as i64;
            p.duration_ms = ids
                .iter()
                .map(|id| conn.query_row("SELECT duration_ms FROM tracks WHERE id=?1", params![id], |r| r.get::<_, i64>(0)).unwrap_or(0))
                .sum();
        }
    }
    Ok(v)
}

#[tauri::command]
pub fn create_playlist(state: State<AppState>, name: String) -> Res<i64> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Dê um nome à playlist.".into());
    }
    let conn = state.db.lock().unwrap();
    conn.execute("INSERT INTO playlists(name,created) VALUES(?1,?2)", params![name, now()])
        .map_err(|_| "Já existe uma playlist com esse nome.".to_string())?;
    Ok(conn.last_insert_rowid())
}

#[tauri::command]
pub fn rename_playlist(state: State<AppState>, id: i64, name: String) -> Res<()> {
    let conn = state.db.lock().unwrap();
    conn.execute("UPDATE playlists SET name=?2 WHERE id=?1", params![id, name.trim()])
        .map_err(|_| "Já existe uma playlist com esse nome.".to_string())?;
    Ok(())
}

#[tauri::command]
pub fn delete_playlist(state: State<AppState>, id: i64) -> Res<()> {
    let conn = state.db.lock().unwrap();
    conn.execute("DELETE FROM playlists WHERE id=?1", params![id]).map_err(err)?;
    Ok(())
}

#[tauri::command]
pub fn playlist_tracks(state: State<AppState>, id: i64) -> Res<Vec<Track>> {
    let conn = state.db.lock().unwrap();
    if let Some(r) = rules_of(&conn, id) {
        let ids = smart_ids(&conn, &r)?;
        let mut out = Vec::new();
        let sql = format!("{} WHERE t.id=?1", crate::library::TRACK_SELECT);
        for tid in ids {
            if let Ok(t) = conn.query_row(&sql, params![tid], row_to_track) {
                out.push(t);
            }
        }
        return Ok(out);
    }
    let mut st = conn
        .prepare("SELECT t.*, EXISTS(SELECT 1 FROM device_tracks d WHERE d.track_id=t.id) AS on_device,
                (SELECT COUNT(*) FROM scrobbles s WHERE lower(s.artist)=lower(t.artist) AND lower(s.title)=lower(t.title)) AS plays
         FROM playlist_items i JOIN tracks t ON t.id=i.track_id WHERE i.playlist_id=?1 ORDER BY i.pos")
        .map_err(err)?;
    let v = st.query_map(params![id], row_to_track).map_err(err)?.flatten().collect();
    Ok(v)
}

#[tauri::command]
pub fn add_to_playlist(state: State<AppState>, id: i64, track_ids: Vec<i64>) -> Res<()> {
    let mut conn = state.db.lock().unwrap();
    if rules_of(&conn, id).is_some() {
        return Err("Esta é uma playlist inteligente: as músicas entram pelas regras.".into());
    }
    let tx = conn.transaction().map_err(err)?;
    let start: i64 = tx
        .query_row("SELECT COALESCE(MAX(pos),-1)+1 FROM playlist_items WHERE playlist_id=?1", params![id], |r| r.get(0))
        .map_err(err)?;
    for (i, t) in track_ids.iter().enumerate() {
        tx.execute(
            "INSERT INTO playlist_items(playlist_id,track_id,pos) VALUES(?1,?2,?3)",
            params![id, t, start + i as i64],
        )
        .map_err(err)?;
    }
    tx.commit().map_err(err)
}

/// Regrava a ordem da playlist inteira (usado para remover e reordenar).
#[tauri::command]
pub fn set_playlist_order(state: State<AppState>, id: i64, track_ids: Vec<i64>) -> Res<()> {
    let mut conn = state.db.lock().unwrap();
    let tx = conn.transaction().map_err(err)?;
    tx.execute("DELETE FROM playlist_items WHERE playlist_id=?1", params![id]).map_err(err)?;
    for (i, t) in track_ids.iter().enumerate() {
        tx.execute(
            "INSERT INTO playlist_items(playlist_id,track_id,pos) VALUES(?1,?2,?3)",
            params![id, t, i as i64],
        )
        .map_err(err)?;
    }
    tx.commit().map_err(err)
}

// ---------- playlists inteligentes ----------

#[derive(Serialize, serde::Deserialize, Clone)]
pub struct Condition {
    pub field: String,
    pub op: String,
    #[serde(default)]
    pub value: String,
}

#[derive(Serialize, serde::Deserialize, Clone)]
pub struct Rules {
    /// "all" (todas as condições) ou "any" (qualquer uma)
    #[serde(rename = "match")]
    pub match_: String,
    pub conditions: Vec<Condition>,
    #[serde(default)]
    pub limit: Option<i64>,
    /// random | plays | added | year | artist | last_played
    #[serde(default)]
    pub order: String,
}

const PLAYS: &str = "(SELECT COUNT(*) FROM scrobbles s WHERE lower(s.artist)=lower(t.artist) AND lower(s.title)=lower(t.title))";
const LAST: &str = "(SELECT MAX(s.ts) FROM scrobbles s WHERE lower(s.artist)=lower(t.artist) AND lower(s.title)=lower(t.title))";

fn cond_sql(c: &Condition, args: &mut Vec<rusqlite::types::Value>) -> Option<String> {
    use rusqlite::types::Value as V;
    let text_col = match c.field.as_str() {
        "artist" => Some("t.artist"),
        "album_artist" => Some("t.album_artist"),
        "album" => Some("t.album"),
        "title" => Some("t.title"),
        "genre" => Some("t.genre"),
        "format" => Some("t.format"),
        _ => None,
    };
    if let Some(col) = text_col {
        let v = c.value.trim().to_lowercase();
        let (sql, val) = match c.op.as_str() {
            "contains" => (format!("lower({col}) LIKE ?"), format!("%{v}%")),
            "not_contains" => (format!("lower({col}) NOT LIKE ?"), format!("%{v}%")),
            "is" => (format!("lower({col}) = ?"), v),
            "is_not" => (format!("lower({col}) <> ?"), v),
            "starts" => (format!("lower({col}) LIKE ?"), format!("{v}%")),
            _ => return None,
        };
        args.push(V::Text(val));
        return Some(sql);
    }
    let num_col = match c.field.as_str() {
        "year" => "t.year".to_string(),
        "plays" => PLAYS.to_string(),
        "added_days" => "((strftime('%s','now') - t.added) / 86400)".to_string(),
        "last_played_days" => format!("((strftime('%s','now') - COALESCE({LAST}, 0)) / 86400)"),
        "duration_min" => "(t.duration_ms / 60000.0)".to_string(),
        "on_device" => return Some(format!("{}EXISTS(SELECT 1 FROM device_tracks d WHERE d.track_id=t.id)", if c.op == "is_false" { "NOT " } else { "" })),
        "has_lyrics" => return Some(format!("t.lyrics {} 0", if c.op == "is_false" { "=" } else { ">" })),
        "favorite" => return Some(format!("{}EXISTS(SELECT 1 FROM favorites f WHERE f.album_key=t.album_key)", if c.op == "is_false" { "NOT " } else { "" })),
        "rating" => "t.rating".to_string(),
        _ => return None,
    };
    let n: f64 = c.value.trim().replace(',', ".").parse().ok()?;
    let op = match c.op.as_str() {
        "gt" => ">",
        "lt" => "<",
        "eq" => "=",
        "gte" => ">=",
        "lte" => "<=",
        _ => return None,
    };
    args.push(V::Real(n));
    Some(format!("{num_col} {op} ?"))
}

pub fn smart_ids(conn: &rusqlite::Connection, rules: &Rules) -> Res<Vec<i64>> {
    let mut args = Vec::new();
    let parts: Vec<String> = rules.conditions.iter().filter_map(|c| cond_sql(c, &mut args)).collect();
    let joiner = if rules.match_ == "any" { " OR " } else { " AND " };
    let where_ = if parts.is_empty() { "1".to_string() } else { parts.join(joiner) };
    // "aleatório" muda uma vez por dia, para não recopiar tudo a cada sincronização
    let day = now() / 86400;
    let order = match rules.order.as_str() {
        "random" => format!("((t.id * 2654435761 + {day} * 40503) % 1000003)"),
        "plays" => format!("{PLAYS} DESC, lower(t.artist)"),
        "last_played" => format!("COALESCE({LAST},0) DESC"),
        "added" => "t.added DESC".to_string(),
        "year" => "t.year DESC, lower(t.album), t.disc, t.number".to_string(),
        _ => "lower(t.album_artist), t.year, lower(t.album), t.disc, t.number".to_string(),
    };
    let limit = rules.limit.filter(|l| *l > 0).map(|l| format!(" LIMIT {l}")).unwrap_or_default();
    let sql = format!("SELECT t.id FROM tracks t WHERE device_ok=1 AND ({where_}) ORDER BY {order}{limit}");
    let mut st = conn.prepare(&sql).map_err(err)?;
    let v = st
        .query_map(rusqlite::params_from_iter(args.iter()), |r| r.get(0))
        .map_err(err)?
        .flatten()
        .collect();
    Ok(v)
}

pub fn rules_of(conn: &rusqlite::Connection, id: i64) -> Option<Rules> {
    conn.query_row("SELECT rules FROM playlists WHERE id=?1", params![id], |r| r.get::<_, Option<String>>(0))
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
}

#[tauri::command]
pub fn save_smart_playlist(state: State<AppState>, id: Option<i64>, name: String, rules: Rules) -> Res<i64> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Dê um nome à playlist.".into());
    }
    let conn = state.db.lock().unwrap();
    let json = serde_json::to_string(&rules).map_err(err)?;
    match id {
        Some(id) => {
            conn.execute("UPDATE playlists SET name=?2, rules=?3 WHERE id=?1", params![id, name, json])
                .map_err(|_| "Já existe uma playlist com esse nome.".to_string())?;
            Ok(id)
        }
        None => {
            conn.execute("INSERT INTO playlists(name,created,rules) VALUES(?1,?2,?3)", params![name, now(), json])
                .map_err(|_| "Já existe uma playlist com esse nome.".to_string())?;
            Ok(conn.last_insert_rowid())
        }
    }
}

#[tauri::command]
pub fn get_smart_rules(state: State<AppState>, id: i64) -> Option<Rules> {
    let conn = state.db.lock().unwrap();
    rules_of(&conn, id)
}

/// Prévia: quantas músicas e quanto tempo as regras pegam agora.
#[tauri::command]
pub fn preview_smart(state: State<AppState>, rules: Rules) -> Res<(usize, i64)> {
    let conn = state.db.lock().unwrap();
    let ids = smart_ids(&conn, &rules)?;
    let mut ms = 0i64;
    for id in &ids {
        ms += conn.query_row("SELECT duration_ms FROM tracks WHERE id=?1", params![id], |r| r.get::<_, i64>(0)).unwrap_or(0);
    }
    Ok((ids.len(), ms))
}
