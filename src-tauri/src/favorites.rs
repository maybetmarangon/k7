//! Notas (estrelas) e álbuns favoritos. Os favoritos vão e voltam do Echo pelo
//! /.echo/favorites.bin do EchoPod: EMFV, u16 versão 1, u16 quantidade, u32 chaves, FNV-1a.
//! A chave do álbum é FNV-1a(artista do álbum + 0x1F + título), como no firmware.
use crate::util::*;
use crate::AppState;
use rusqlite::params;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use tauri::State;

const MAX: usize = 256;

pub fn echo_key(album_artist: &str, album: &str) -> u32 {
    let mut b = album_artist.as_bytes().to_vec();
    b.push(0x1F);
    b.extend_from_slice(album.as_bytes());
    fnv1a(&b)
}

fn read_keys(card: &Path) -> Option<Vec<u32>> {
    let d = std::fs::read(card.join(".echo").join("favorites.bin")).ok()?;
    if d.len() < 8 || &d[..4] != b"EMFV" || u16::from_le_bytes([d[4], d[5]]) != 1 {
        return None;
    }
    let n = u16::from_le_bytes([d[6], d[7]]) as usize;
    let end = 8 + n * 4;
    if n > MAX || d.len() < end + 4 || fnv1a(&d[..end]) != u32::from_le_bytes([d[end], d[end + 1], d[end + 2], d[end + 3]]) {
        return None;
    }
    Some((0..n).map(|i| u32::from_le_bytes([d[8 + i * 4], d[9 + i * 4], d[10 + i * 4], d[11 + i * 4]])).collect())
}

fn write_keys(card: &Path, keys: &[u32]) -> std::io::Result<()> {
    let mut b = Vec::new();
    b.extend_from_slice(b"EMFV");
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&(keys.len() as u16).to_le_bytes());
    for k in keys {
        b.extend_from_slice(&k.to_le_bytes());
    }
    let sum = fnv1a(&b);
    b.extend_from_slice(&sum.to_le_bytes());
    let tmp = card.join(".echo").join("favorites.k7tmp");
    std::fs::write(&tmp, &b)?;
    std::fs::rename(tmp, card.join(".echo").join("favorites.bin"))
}

/// Junta os favoritos do Echo com os do K7 (nos dois sentidos). Devolve (trazidos, enviados).
pub fn merge_with_card(state: &AppState, card: &Path, push: bool) -> (usize, usize) {
    if !card.join(".echo").is_dir() {
        return (0, 0);
    }
    let device = read_keys(card).unwrap_or_default();
    let conn = state.db.lock().unwrap();
    // chave do Echo -> chave do K7
    let mut map: HashMap<u32, String> = HashMap::new();
    if let Ok(mut st) = conn.prepare("SELECT album_key, MIN(album_artist), MIN(album) FROM tracks GROUP BY album_key") {
        if let Ok(rows) = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))) {
            for (k, aa, al) in rows.flatten() {
                map.insert(echo_key(&aa, &al), k);
            }
        }
    }
    let mut pulled = 0;
    for k in &device {
        if let Some(key) = map.get(k) {
            pulled += conn.execute("INSERT OR IGNORE INTO favorites(album_key,since) VALUES(?1,?2)", params![key, now()]).unwrap_or(0);
        }
    }
    if !push {
        return (pulled, 0);
    }
    let mine: HashSet<String> = conn
        .prepare("SELECT album_key FROM favorites ORDER BY since")
        .and_then(|mut st| st.query_map([], |r| r.get(0)).map(|r| r.flatten().collect()))
        .unwrap_or_default();
    let reverse: HashMap<&String, u32> = map.iter().map(|(e, k)| (k, *e)).collect();
    let mut keys: Vec<u32> = device.clone();
    let before = keys.len();
    for k in &mine {
        if let Some(e) = reverse.get(k) {
            if !keys.contains(e) && keys.len() < MAX {
                keys.push(*e);
            }
        }
    }
    let pushed = keys.len() - before;
    if pushed > 0 {
        let _ = write_keys(card, &keys);
    }
    (pulled, pushed)
}

#[tauri::command]
pub fn set_favorite(state: State<AppState>, album_key: String, on: bool) -> Res<()> {
    let conn = state.db.lock().unwrap();
    if on {
        conn.execute("INSERT OR IGNORE INTO favorites(album_key,since) VALUES(?1,?2)", params![album_key, now()])
    } else {
        conn.execute("DELETE FROM favorites WHERE album_key=?1", params![album_key])
    }
    .map_err(err)?;
    Ok(())
}

#[tauri::command]
pub fn set_rating(state: State<AppState>, ids: Vec<i64>, rating: i64) -> Res<()> {
    let conn = state.db.lock().unwrap();
    for id in ids {
        conn.execute("UPDATE tracks SET rating=?2 WHERE id=?1", params![id, rating.clamp(0, 5)]).map_err(err)?;
    }
    Ok(())
}
