//! Tags e capas pelo MusicBrainz (base aberta) e Cover Art Archive.
//! Regras da API: User-Agent com nome/versão/contato e no máximo 1 pedido por segundo.
use crate::tags::TagEdit;
use crate::util::*;
use crate::AppState;
use rusqlite::params;
use serde::Serialize;
use std::time::Duration;
use tauri::State;

const WS: &str = "https://musicbrainz.org/ws/2";
const UA: &str = concat!("K7/", env!("CARGO_PKG_VERSION"), " ( https://k7.tmarangon.com )");

fn client() -> reqwest::Client {
    reqwest::Client::builder().user_agent(UA).timeout(Duration::from_secs(25)).build().unwrap()
}

async fn get(url: &str, q: &[(&str, String)]) -> Res<serde_json::Value> {
    for _ in 0..3 {
        let r = client().get(url).query(q).send().await.map_err(|e| format!("Sem conexão com o MusicBrainz: {e}"))?;
        match r.status().as_u16() {
            200 => return r.json().await.map_err(err),
            503 => tokio::time::sleep(Duration::from_millis(1500)).await,
            404 => return Err("Não encontrado no MusicBrainz.".into()),
            s => return Err(format!("O MusicBrainz respondeu {s}")),
        }
    }
    Err("O MusicBrainz está ocupado; tente de novo em instantes.".into())
}

fn credit(v: &serde_json::Value) -> String {
    v["artist-credit"]
        .as_array()
        .map(|a| a.iter().map(|c| format!("{}{}", c["name"].as_str().unwrap_or(""), c["joinphrase"].as_str().unwrap_or(""))).collect::<String>())
        .unwrap_or_default()
}

#[derive(Serialize)]
pub struct Release {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub date: String,
    pub country: String,
    pub tracks: i64,
    pub label: String,
    pub format: String,
    pub score: i64,
}

fn esc_q(s: &str) -> String {
    s.replace('\\', " ").replace('"', " ")
}

/// Procura lançamentos parecidos com o álbum (título + artista).
#[tauri::command]
pub async fn mb_search(state: State<'_, AppState>, album_key: String) -> Res<Vec<Release>> {
    let (album, artist, n): (String, String, i64) = {
        let conn = state.db.lock().unwrap();
        conn.query_row(
            "SELECT MIN(album), MIN(album_artist), COUNT(*) FROM tracks WHERE album_key=?1",
            params![album_key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(err)?
    };
    let query = format!("release:\"{}\" AND artist:\"{}\"", esc_q(&album), esc_q(&artist));
    let v = get(&format!("{WS}/release"), &[("query", query), ("fmt", "json".into()), ("limit", "12".into())]).await?;
    let mut list: Vec<Release> = v["releases"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|r| Release {
            id: r["id"].as_str().unwrap_or("").into(),
            title: r["title"].as_str().unwrap_or("").into(),
            artist: credit(r),
            date: r["date"].as_str().unwrap_or("").into(),
            country: r["country"].as_str().unwrap_or("").into(),
            tracks: r["track-count"].as_i64().unwrap_or(0),
            label: r["label-info"].as_array().and_then(|a| a.first()).and_then(|l| l["label"]["name"].as_str()).unwrap_or("").into(),
            format: r["media"].as_array().and_then(|a| a.first()).and_then(|m| m["format"].as_str()).unwrap_or("").into(),
            score: r["score"].as_i64().unwrap_or(0),
        })
        .collect();
    // mesma quantidade de faixas sobe na lista
    list.sort_by_key(|r| (r.tracks != n, -r.score));
    Ok(list)
}

#[derive(Serialize, Default)]
pub struct MbApplied {
    pub tracks: usize,
    pub unmatched: usize,
    pub cover: bool,
}

/// Aplica o lançamento escolhido: álbum, artista do álbum, ano, gênero, título e número
/// de cada faixa (casando por disco+número, ou pela ordem) e, se quiser, a capa.
#[tauri::command]
pub async fn mb_apply(state: State<'_, AppState>, album_key: String, release_id: String, with_cover: bool, with_titles: bool) -> Res<MbApplied> {
    let v = get(&format!("{WS}/release/{release_id}"), &[("inc", "recordings+artist-credits+genres+release-groups".into()), ("fmt", "json".into())]).await?;
    let album = v["title"].as_str().unwrap_or("").to_string();
    let artist = credit(&v);
    let year: String = v["date"].as_str().unwrap_or("").chars().take(4).collect();
    let genre = v["genres"]
        .as_array()
        .and_then(|g| g.iter().max_by_key(|x| x["count"].as_i64().unwrap_or(0)))
        .or_else(|| v["release-group"]["genres"].as_array().and_then(|g| g.first()))
        .and_then(|g| g["name"].as_str())
        .map(|g| {
            let mut c = g.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        });
    struct MbTrack {
        disc: i64,
        number: i64,
        title: String,
    }
    let mut mb: Vec<MbTrack> = Vec::new();
    for (di, m) in v["media"].as_array().cloned().unwrap_or_default().iter().enumerate() {
        for t in m["tracks"].as_array().cloned().unwrap_or_default() {
            mb.push(MbTrack {
                disc: m["position"].as_i64().unwrap_or(di as i64 + 1),
                number: t["position"].as_i64().unwrap_or(0),
                title: t["title"].as_str().unwrap_or("").to_string(),
            });
        }
    }
    let multi_disc = mb.iter().any(|t| t.disc > 1);
    let local: Vec<(i64, i64, i64)> = {
        let conn = state.db.lock().unwrap();
        let mut st = conn.prepare("SELECT id,disc,number FROM tracks WHERE album_key=?1 ORDER BY disc, number, path").map_err(err)?;
        let v = st.query_map(params![album_key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(err)?.flatten().collect();
        v
    };
    let mut out = MbApplied::default();
    for (i, (id, disc, number)) in local.iter().enumerate() {
        let hit = mb
            .iter()
            .find(|t| *number > 0 && t.number == *number && (t.disc == (*disc).max(1) || !multi_disc))
            .or_else(|| if local.len() == mb.len() { mb.get(i) } else { None });
        let mut e = TagEdit {
            album: Some(album.clone()),
            album_artist: Some(artist.clone()),
            year: (!year.is_empty()).then(|| year.clone()),
            genre: genre.clone(),
            ..Default::default()
        };
        match hit {
            Some(t) => {
                if with_titles {
                    e.title = Some(t.title.clone());
                }
                e.number = Some(t.number.to_string());
                if multi_disc {
                    e.disc = Some(t.disc.to_string());
                }
            }
            None => out.unmatched += 1,
        }
        crate::tags::save_tags(state.clone(), vec![*id], e)?;
        out.tracks += 1;
    }
    if with_cover {
        // Cover Art Archive: capa da frente em 1200 px (redireciona para o archive.org)
        if let Ok(r) = client().get(format!("https://coverartarchive.org/release/{release_id}/front-1200")).send().await {
            if r.status().is_success() {
                if let Ok(bytes) = r.bytes().await {
                    let tmp = state.data_dir.join("mb-cover.jpg");
                    if std::fs::write(&tmp, &bytes).is_ok() {
                        let new_key = {
                            let conn = state.db.lock().unwrap();
                            conn.query_row("SELECT album_key FROM tracks WHERE id=?1", params![local[0].0], |r| r.get::<_, String>(0)).unwrap_or_default()
                        };
                        let ids: Vec<i64> = {
                            let conn = state.db.lock().unwrap();
                            let mut st = conn.prepare("SELECT id FROM tracks WHERE album_key=?1").map_err(err)?;
                            let v = st.query_map(params![new_key], |r| r.get(0)).map_err(err)?.flatten().collect();
                            v
                        };
                        out.cover = crate::tags::set_cover(state.clone(), ids, Some(tmp.to_string_lossy().to_string())).is_ok();
                        let _ = std::fs::remove_file(tmp);
                    }
                }
            }
        }
    }
    Ok(out)
}
