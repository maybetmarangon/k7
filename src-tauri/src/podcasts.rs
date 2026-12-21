use crate::util::*;
use crate::AppState;
use futures_util::StreamExt;
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use std::path::PathBuf;
use tauri::{Emitter, State};
use tokio::io::AsyncWriteExt;

const UA: &str = concat!("K7/", env!("CARGO_PKG_VERSION"), " (podcast companion do Echo Mini)");

#[derive(Serialize)]
pub struct Podcast {
    pub id: i64,
    pub title: String,
    pub author: String,
    pub description: String,
    pub image: Option<String>,
    pub feed_url: String,
    pub keep: i64,
    pub auto_download: bool,
    pub unplayed: i64,
    pub downloaded: i64,
    pub selected: bool,
}

#[derive(Serialize)]
pub struct Episode {
    pub id: i64,
    pub podcast_id: i64,
    pub title: String,
    pub published: i64,
    pub url: String,
    pub duration_ms: i64,
    pub size: i64,
    pub local_path: Option<String>,
    pub played: bool,
    pub position_ms: i64,
}

#[derive(Serialize, Clone)]
struct DownloadProgress {
    episode_id: i64,
    done: u64,
    total: u64,
}

pub fn client() -> reqwest::Client {
    reqwest::Client::builder().user_agent(UA).build().unwrap()
}

pub(crate) struct FeedEp {
    pub(crate) guid: String,
    pub(crate) title: String,
    pub(crate) published: i64,
    pub(crate) url: String,
    pub(crate) duration_ms: i64,
    pub(crate) size: i64,
}

pub(crate) struct FeedInfo {
    pub(crate) title: String,
    pub(crate) author: String,
    pub(crate) description: String,
    pub(crate) image: Option<String>,
    pub(crate) episodes: Vec<FeedEp>,
}

async fn fetch_feed(url: &str) -> Res<FeedInfo> {
    let body = client()
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Não consegui abrir o feed: {e}"))?
        .error_for_status()
        .map_err(|e| format!("O feed respondeu com erro: {e}"))?
        .bytes()
        .await
        .map_err(err)?;
    parse_feed(&body)
}

pub(crate) fn parse_feed(body: &[u8]) -> Res<FeedInfo> {
    let feed = feed_rs::parser::parse(body).map_err(|e| format!("Isso não parece um feed de podcast: {e}"))?;
    let mut episodes = Vec::new();
    for e in &feed.entries {
        let mut url = None;
        let mut size = 0i64;
        let mut duration_ms = 0i64;
        for m in &e.media {
            if let Some(d) = m.duration {
                duration_ms = d.as_millis() as i64;
            }
            for c in &m.content {
                let audio = c
                    .content_type
                    .as_ref()
                    .map(|t| t.ty() == "audio")
                    .unwrap_or(true);
                if url.is_none() && audio {
                    if let Some(u) = &c.url {
                        url = Some(u.to_string());
                        size = c.size.unwrap_or(0) as i64;
                    }
                }
            }
        }
        if url.is_none() {
            url = e
                .links
                .iter()
                .find(|l| l.rel.as_deref() == Some("enclosure"))
                .map(|l| l.href.clone());
        }
        let Some(url) = url else { continue };
        episodes.push(FeedEp {
            guid: if e.id.is_empty() { url.clone() } else { e.id.clone() },
            title: e.title.as_ref().map(|t| t.content.trim().to_string()).unwrap_or_else(|| "Episódio".into()),
            published: e.published.or(e.updated).map(|d| d.timestamp()).unwrap_or(0),
            url,
            duration_ms,
            size,
        });
    }
    Ok(FeedInfo {
        title: feed.title.map(|t| t.content.trim().to_string()).unwrap_or_else(|| "Podcast".into()),
        author: feed.authors.first().map(|a| a.name.clone()).unwrap_or_default(),
        description: feed.description.map(|d| d.content).unwrap_or_default(),
        image: feed.logo.map(|i| i.uri).or(feed.icon.map(|i| i.uri)),
        episodes,
    })
}

pub(crate) fn store_feed(state: &AppState, feed_url: &str, info: &FeedInfo) -> Res<i64> {
    let mut conn = state.db.lock().unwrap();
    let tx = conn.transaction().map_err(err)?;
    tx.execute(
        "INSERT INTO podcasts(feed_url,title,author,description,image,updated) VALUES(?1,?2,?3,?4,?5,?6)
         ON CONFLICT(feed_url) DO UPDATE SET title=excluded.title,author=excluded.author,
           description=excluded.description,image=excluded.image,updated=excluded.updated",
        params![feed_url, info.title, info.author, info.description, info.image, now()],
    )
    .map_err(err)?;
    let id: i64 = tx
        .query_row("SELECT id FROM podcasts WHERE feed_url=?1", params![feed_url], |r| r.get(0))
        .map_err(err)?;
    for ep in &info.episodes {
        tx.execute(
            "INSERT INTO episodes(podcast_id,guid,title,published,url,duration_ms,size) VALUES(?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(podcast_id,guid) DO UPDATE SET title=excluded.title,url=excluded.url,
               duration_ms=CASE WHEN excluded.duration_ms>0 THEN excluded.duration_ms ELSE episodes.duration_ms END",
            params![id, ep.guid, ep.title, ep.published, ep.url, ep.duration_ms, ep.size],
        )
        .map_err(err)?;
    }
    tx.commit().map_err(err)?;
    Ok(id)
}

#[tauri::command]
pub async fn subscribe_podcast<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: State<'_, AppState>, url: String) -> Res<i64> {
    let url = url.trim().to_string();
    let info = fetch_feed(&url).await?;
    let id = store_feed(&state, &url, &info)?;
    auto_download(&app, &state, id).await;
    Ok(id)
}

#[tauri::command]
pub async fn refresh_podcasts<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: State<'_, AppState>) -> Res<Vec<String>> {
    let feeds: Vec<(i64, String)> = {
        let conn = state.db.lock().unwrap();
        let mut st = conn.prepare("SELECT id,feed_url FROM podcasts").map_err(err)?;
        let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(err)?.flatten().collect();
        v
    };
    let mut problems = Vec::new();
    for (id, url) in feeds {
        match fetch_feed(&url).await {
            Ok(info) => {
                if let Err(e) = store_feed(&state, &url, &info) {
                    problems.push(e);
                }
                auto_download(&app, &state, id).await;
            }
            Err(e) => problems.push(format!("{url}: {e}")),
        }
    }
    Ok(problems)
}

/// Baixa os episódios mais recentes ainda não ouvidos, até o limite "manter" do podcast.
async fn auto_download<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &AppState, podcast_id: i64) {
    let ids: Vec<i64> = {
        let conn = state.db.lock().unwrap();
        let (keep, auto): (i64, i64) = match conn.query_row(
            "SELECT keep,auto_download FROM podcasts WHERE id=?1",
            params![podcast_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ) {
            Ok(v) => v,
            Err(_) => return,
        };
        if auto == 0 {
            return;
        }
        let mut st = match conn.prepare(
            "SELECT id FROM episodes WHERE podcast_id=?1 AND played=0 AND local_path IS NULL
             AND id IN (SELECT id FROM episodes WHERE podcast_id=?1 AND played=0 ORDER BY published DESC LIMIT ?2)",
        ) {
            Ok(s) => s,
            Err(_) => return,
        };
        let v = st
            .query_map(params![podcast_id, keep], |r| r.get(0))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default();
        v
    };
    for id in ids {
        let _ = download(app, state, id).await;
    }
}

fn episode_file(state: &AppState, podcast: &str, title: &str, published: i64, url: &str) -> PathBuf {
    let ext = url
        .split('?')
        .next()
        .and_then(|u| u.rsplit('.').next())
        .map(|e| e.to_lowercase())
        .filter(|e| AUDIO_EXTS.contains(&e.as_str()))
        .unwrap_or_else(|| "mp3".into());
    let date = chrono::DateTime::from_timestamp(published, 0)
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| "0000-00-00".into());
    state
        .data_dir
        .join("podcasts")
        .join(safe_name(podcast, 60))
        .join(format!("{} {}.{}", date, safe_name(title, 80), ext))
}

async fn download<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &AppState, episode_id: i64) -> Res<String> {
    let (url, title, published, podcast): (String, String, i64, String) = {
        let conn = state.db.lock().unwrap();
        conn.query_row(
            "SELECT e.url,e.title,e.published,p.title FROM episodes e JOIN podcasts p ON p.id=e.podcast_id WHERE e.id=?1",
            params![episode_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .map_err(err)?
    };
    let dest = episode_file(state, &podcast, &title, published, &url);
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(err)?;
    }
    let tmp = dest.with_extension("part");
    let resp = client().get(&url).send().await.map_err(err)?.error_for_status().map_err(err)?;
    let total = resp.content_length().unwrap_or(0);
    let mut file = tokio::fs::File::create(&tmp).await.map_err(err)?;
    let mut stream = resp.bytes_stream();
    let mut done: u64 = 0;
    let mut last_emit: u64 = 0;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(err)?;
        file.write_all(&chunk).await.map_err(err)?;
        done += chunk.len() as u64;
        if done - last_emit > 512 * 1024 {
            last_emit = done;
            let _ = app.emit("download-progress", DownloadProgress { episode_id, done, total });
        }
    }
    file.flush().await.map_err(err)?;
    drop(file);
    tokio::fs::rename(&tmp, &dest).await.map_err(err)?;
    let duration_ms = lofty::read_from_path(&dest)
        .map(|f| lofty::file::AudioFile::properties(&f).duration().as_millis() as i64)
        .unwrap_or(0);
    let path_s = dest.to_string_lossy().to_string();
    {
        let conn = state.db.lock().unwrap();
        conn.execute(
            "UPDATE episodes SET local_path=?2, size=?3,
               duration_ms=CASE WHEN ?4>0 THEN ?4 ELSE duration_ms END WHERE id=?1",
            params![episode_id, path_s, done as i64, duration_ms],
        )
        .map_err(err)?;
    }
    let _ = app.emit("download-progress", DownloadProgress { episode_id, done, total: done });
    Ok(path_s)
}

#[tauri::command]
pub async fn download_episode<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: State<'_, AppState>, id: i64) -> Res<String> {
    download(&app, &state, id).await
}

#[tauri::command]
pub fn delete_episode_download(state: State<AppState>, id: i64) -> Res<()> {
    let conn = state.db.lock().unwrap();
    let p: Option<String> = conn
        .query_row("SELECT local_path FROM episodes WHERE id=?1", params![id], |r| r.get(0))
        .optional()
        .map_err(err)?
        .flatten();
    if let Some(p) = p {
        let _ = std::fs::remove_file(p);
    }
    conn.execute("UPDATE episodes SET local_path=NULL WHERE id=?1", params![id]).map_err(err)?;
    Ok(())
}

#[tauri::command]
pub fn set_episode_played(state: State<AppState>, id: i64, played: bool) -> Res<()> {
    let conn = state.db.lock().unwrap();
    conn.execute("UPDATE episodes SET played=?2, position_ms=0 WHERE id=?1", params![id, played as i64])
        .map_err(err)?;
    Ok(())
}

#[tauri::command]
pub fn set_episode_position(state: State<AppState>, id: i64, position_ms: i64) -> Res<()> {
    let conn = state.db.lock().unwrap();
    conn.execute("UPDATE episodes SET position_ms=?2 WHERE id=?1", params![id, position_ms]).map_err(err)?;
    Ok(())
}

#[tauri::command]
pub fn set_podcast_options(state: State<AppState>, id: i64, keep: i64, auto_download: bool) -> Res<()> {
    let conn = state.db.lock().unwrap();
    conn.execute(
        "UPDATE podcasts SET keep=?2, auto_download=?3 WHERE id=?1",
        params![id, keep.clamp(1, 50), auto_download as i64],
    )
    .map_err(err)?;
    Ok(())
}

#[tauri::command]
pub fn unsubscribe_podcast(state: State<AppState>, id: i64) -> Res<()> {
    let conn = state.db.lock().unwrap();
    let mut st = conn
        .prepare("SELECT local_path FROM episodes WHERE podcast_id=?1 AND local_path IS NOT NULL")
        .map_err(err)?;
    let paths: Vec<String> = st.query_map(params![id], |r| r.get(0)).map_err(err)?.flatten().collect();
    for p in paths {
        let _ = std::fs::remove_file(p);
    }
    conn.execute("DELETE FROM podcasts WHERE id=?1", params![id]).map_err(err)?;
    Ok(())
}

#[tauri::command]
pub fn list_podcasts(state: State<AppState>) -> Res<Vec<Podcast>> {
    let conn = state.db.lock().unwrap();
    let mut st = conn
        .prepare(
            "SELECT p.id,p.title,p.author,p.description,p.image,p.feed_url,p.keep,p.auto_download,
               (SELECT COUNT(*) FROM episodes e WHERE e.podcast_id=p.id AND e.played=0),
               (SELECT COUNT(*) FROM episodes e WHERE e.podcast_id=p.id AND e.local_path IS NOT NULL),
               (SELECT 1 FROM sync_podcasts s WHERE s.podcast_id=p.id)
             FROM podcasts p ORDER BY lower(p.title)",
        )
        .map_err(err)?;
    let v = st
        .query_map([], |r| {
            Ok(Podcast {
                id: r.get(0)?,
                title: r.get(1)?,
                author: r.get(2)?,
                description: r.get(3)?,
                image: r.get(4)?,
                feed_url: r.get(5)?,
                keep: r.get(6)?,
                auto_download: r.get::<_, i64>(7)? != 0,
                unplayed: r.get(8)?,
                downloaded: r.get(9)?,
                selected: r.get::<_, Option<i64>>(10)?.is_some(),
            })
        })
        .map_err(err)?
        .flatten()
        .collect();
    Ok(v)
}

#[tauri::command]
pub fn list_episodes(state: State<AppState>, podcast_id: i64) -> Res<Vec<Episode>> {
    let conn = state.db.lock().unwrap();
    let mut st = conn
        .prepare(
            "SELECT id,podcast_id,title,published,url,duration_ms,size,local_path,played,position_ms
             FROM episodes WHERE podcast_id=?1 ORDER BY published DESC LIMIT 300",
        )
        .map_err(err)?;
    let v = st
        .query_map(params![podcast_id], |r| {
            Ok(Episode {
                id: r.get(0)?,
                podcast_id: r.get(1)?,
                title: r.get(2)?,
                published: r.get(3)?,
                url: r.get(4)?,
                duration_ms: r.get(5)?,
                size: r.get(6)?,
                local_path: r.get(7)?,
                played: r.get::<_, i64>(8)? != 0,
                position_ms: r.get(9)?,
            })
        })
        .map_err(err)?
        .flatten()
        .collect();
    Ok(v)
}
