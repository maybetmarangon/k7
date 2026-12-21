//! Busca de letras no LRCLIB (lrclib.net): base aberta, grátis, com letras sincronizadas.
//! Regras da API respeitadas: User-Agent com nome, versão e site do app; duração com
//! tolerância de ±2 s; pausa entre pedidos (~90 por minuto); 429 aguarda o Retry-After.
use crate::util::*;
use crate::AppState;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tauri::{Emitter, State};

const BASE: &str = "https://lrclib.net/api";
const UA: &str = concat!("K7/", env!("CARGO_PKG_VERSION"), " (https://k7.tmarangon.com)");

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LrcRecord {
    pub id: i64,
    #[serde(default)]
    pub track_name: String,
    #[serde(default)]
    pub artist_name: String,
    #[serde(default)]
    pub album_name: String,
    #[serde(default)]
    pub duration: f64,
    #[serde(default)]
    pub instrumental: bool,
    pub plain_lyrics: Option<String>,
    pub synced_lyrics: Option<String>,
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().user_agent(UA).timeout(Duration::from_secs(20)).build().unwrap()
}

async fn get_json<T: for<'de> Deserialize<'de>>(url: &str, query: &[(&str, String)]) -> Res<Option<T>> {
    for _ in 0..3 {
        let r = client().get(url).query(query).send().await.map_err(|e| format!("Sem conexão com o LRCLIB: {e}"))?;
        match r.status().as_u16() {
            200 => return r.json::<T>().await.map(Some).map_err(|e| format!("Resposta inválida do LRCLIB: {e}")),
            404 => return Ok(None),
            429 | 503 => {
                let wait = r.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).unwrap_or(5u64);
                tokio::time::sleep(Duration::from_secs(wait.min(60))).await;
            }
            s => return Err(format!("O LRCLIB respondeu {s}")),
        }
    }
    Err("O LRCLIB está ocupado. Tente de novo em alguns minutos.".into())
}

/// Busca livre (até 20 resultados). Usada na aba Letra para você escolher.
#[tauri::command]
pub async fn lrclib_search(title: String, artist: String, album: String) -> Res<Vec<LrcRecord>> {
    let mut q = vec![("track_name", title.clone())];
    if !artist.trim().is_empty() {
        q.push(("artist_name", artist));
    }
    if !album.trim().is_empty() {
        q.push(("album_name", album.clone()));
    }
    let mut v: Vec<LrcRecord> = get_json(&format!("{BASE}/search"), &q).await?.unwrap_or_default();
    if v.is_empty() && !album.trim().is_empty() {
        // sem álbum a busca fica mais solta
        q.retain(|(k, _)| *k != "album_name");
        v = get_json(&format!("{BASE}/search"), &q).await?.unwrap_or_default();
    }
    v.retain(|r| r.synced_lyrics.is_some() || r.plain_lyrics.is_some() || r.instrumental);
    // sincronizadas primeiro
    v.sort_by_key(|r| (r.synced_lyrics.is_none(), r.plain_lyrics.is_none()));
    Ok(v)
}

/// Procura a letra exata de uma música (artista + título + álbum + duração ±2 s).
async fn best_for(artist: &str, title: &str, album: &str, dur_s: i64) -> Res<Option<LrcRecord>> {
    let mut q = vec![("track_name", title.to_string()), ("artist_name", artist.to_string())];
    if !album.is_empty() {
        q.push(("album_name", album.to_string()));
    }
    if (1..=3600).contains(&dur_s) {
        q.push(("duration", dur_s.to_string()));
    }
    if let Some(r) = get_json::<LrcRecord>(&format!("{BASE}/get"), &q).await? {
        return Ok(Some(r));
    }
    // sem casar o álbum: busca e escolhe a de duração mais próxima (até 3 s)
    let list: Vec<LrcRecord> = get_json(&format!("{BASE}/search"), &q[..2]).await?.unwrap_or_default();
    Ok(list
        .into_iter()
        .filter(|r| r.synced_lyrics.is_some() || r.plain_lyrics.is_some())
        .filter(|r| dur_s == 0 || (r.duration - dur_s as f64).abs() <= 3.0)
        .min_by_key(|r| (r.synced_lyrics.is_none(), ((r.duration - dur_s as f64).abs() * 10.0) as i64)))
}

#[derive(Serialize, Clone)]
struct Progress {
    done: usize,
    total: usize,
    current: String,
}

#[derive(Serialize, Default)]
pub struct FetchResult {
    pub synced: usize,
    pub plain: usize,
    pub instrumental: usize,
    pub not_found: usize,
    pub errors: Vec<String>,
}

/// Busca e grava (.lrc ao lado da música) as letras que faltam nas músicas escolhidas.
#[tauri::command]
pub async fn lrclib_fetch_missing<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: State<'_, AppState>, ids: Vec<i64>, overwrite: bool) -> Res<FetchResult> {
    let rows: Vec<(i64, String, String, String, i64, i64)> = {
        let conn = state.db.lock().unwrap();
        let mut out = Vec::new();
        for id in &ids {
            if let Ok(r) = conn.query_row(
                "SELECT id,artist,title,album,duration_ms,lyrics FROM tracks WHERE id=?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            ) {
                out.push(r);
            }
        }
        out
    };
    let todo: Vec<_> = rows.into_iter().filter(|r| overwrite || r.5 == 0).collect();
    let total = todo.len();
    let mut res = FetchResult::default();
    for (i, (id, artist, title, album, dur, _)) in todo.into_iter().enumerate() {
        let _ = app.emit("lyrics-progress", Progress { done: i, total, current: format!("{artist} — {title}") });
        match best_for(&artist, &title, &album, dur / 1000).await {
            Ok(Some(r)) if r.instrumental => res.instrumental += 1,
            Ok(Some(r)) => {
                let (text, synced) = match (&r.synced_lyrics, &r.plain_lyrics) {
                    (Some(s), _) if !s.trim().is_empty() => (s.clone(), true),
                    (_, Some(p)) if !p.trim().is_empty() => (p.clone(), false),
                    _ => {
                        res.not_found += 1;
                        continue;
                    }
                };
                match crate::tags::write_lrc(&state, id, &text) {
                    Ok(_) => {
                        if synced { res.synced += 1 } else { res.plain += 1 }
                    }
                    Err(e) => res.errors.push(format!("{title}: {e}")),
                }
            }
            Ok(None) => res.not_found += 1,
            Err(e) => {
                res.errors.push(e);
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(700)).await;
    }
    let _ = app.emit("lyrics-progress", Progress { done: total, total, current: String::new() });
    Ok(res)
}

/// Grava como .lrc a letra escolhida na lista de resultados.
#[tauri::command]
pub fn lrclib_apply(state: State<AppState>, id: i64, text: String) -> Res<()> {
    crate::tags::write_lrc(&state, id, &text)
}
