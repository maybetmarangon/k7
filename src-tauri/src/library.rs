use crate::util::*;
use crate::AppState;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::tag::{Accessor, ItemKey};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use tauri::{Emitter, State};
use walkdir::WalkDir;

#[derive(Serialize, Clone)]
pub struct Track {
    pub id: i64,
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album_artist: String,
    pub album: String,
    pub album_key: String,
    pub genre: String,
    pub year: i64,
    pub disc: i64,
    pub number: i64,
    pub duration_ms: i64,
    pub size: i64,
    pub format: String,
    pub device_ok: bool,
    pub on_device: bool,
    /// 0 = sem letra, 1 = embutida no arquivo, 2 = arquivo .lrc, 3 = as duas
    pub lyrics: i64,
    /// nota de 0 a 5 estrelas
    pub rating: i64,
    pub has_rg: bool,
    /// vezes tocada (Echo + K7, pelo histórico de reproduções)
    pub plays: i64,
}

pub const TRACK_SELECT: &str =
    "SELECT t.*, EXISTS(SELECT 1 FROM device_tracks d WHERE d.track_id=t.id) AS on_device,
            (SELECT COUNT(*) FROM scrobbles s WHERE lower(s.artist)=lower(t.artist) AND lower(s.title)=lower(t.title)) AS plays
     FROM tracks t";

#[derive(Serialize)]
pub struct Album {
    pub album_key: String,
    pub album: String,
    pub album_artist: String,
    pub year: i64,
    pub genre: String,
    pub tracks: i64,
    pub duration_ms: i64,
    pub size: i64,
    pub cover: Option<String>,
    pub device_ok: bool,
    pub selected: bool,
    pub on_device: i64,
    pub favorite: bool,
}

#[derive(Serialize, Clone)]
struct ScanProgress {
    done: usize,
    total: usize,
    current: String,
}

pub fn album_key(album_artist: &str, album: &str) -> String {
    format!("{}\u{1f}{}", album_artist.to_lowercase().trim(), album.to_lowercase().trim())
}

pub fn row_to_track(r: &rusqlite::Row) -> rusqlite::Result<Track> {
    Ok(Track {
        id: r.get("id")?,
        path: r.get("path")?,
        title: r.get("title")?,
        artist: r.get("artist")?,
        album_artist: r.get("album_artist")?,
        album: r.get("album")?,
        album_key: r.get("album_key")?,
        genre: r.get("genre")?,
        year: r.get("year")?,
        disc: r.get("disc")?,
        number: r.get("number")?,
        duration_ms: r.get("duration_ms")?,
        size: r.get("size")?,
        format: r.get("format")?,
        device_ok: r.get::<_, i64>("device_ok")? != 0,
        on_device: r.get::<_, Option<i64>>("on_device").ok().flatten().unwrap_or(0) != 0,
        lyrics: r.get::<_, i64>("lyrics").unwrap_or(0),
        rating: r.get::<_, i64>("rating").unwrap_or(0),
        has_rg: r.get::<_, i64>("has_rg").unwrap_or(0) != 0,
        plays: r.get::<_, i64>("plays").unwrap_or(0),
    })
}

pub fn library_folders(state: &AppState) -> Vec<String> {
    let conn = state.db.lock().unwrap();
    crate::db::get_setting(&conn, "library_folders")
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

#[tauri::command]
pub fn get_library_folders(state: State<AppState>) -> Vec<String> {
    library_folders(&state)
}

#[tauri::command]
pub fn set_library_folders(state: State<AppState>, folders: Vec<String>) -> Res<()> {
    let conn = state.db.lock().unwrap();
    crate::db::set_setting(&conn, "library_folders", &serde_json::to_string(&folders).map_err(err)?)
        .map_err(err)
}

pub(crate) struct Parsed {
    pub(crate) title: String,
    pub(crate) artist: String,
    pub(crate) album_artist: String,
    pub(crate) album: String,
    pub(crate) genre: String,
    pub(crate) year: i64,
    pub(crate) disc: i64,
    pub(crate) number: i64,
    pub(crate) duration_ms: i64,
    pub(crate) picture: Option<Vec<u8>>,
    pub(crate) lyrics: i64,
    pub(crate) rg: bool,
}

fn parse_year(s: &str) -> i64 {
    s.chars().take(4).collect::<String>().parse().unwrap_or(0)
}

pub(crate) fn read_tags(path: &Path) -> Parsed {
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let parent = path.parent();
    let folder_album = parent
        .and_then(|p| p.file_name())
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut p = Parsed {
        title: stem,
        artist: String::new(),
        album_artist: String::new(),
        album: folder_album,
        genre: String::new(),
        year: 0,
        disc: 0,
        number: 0,
        duration_ms: 0,
        picture: None,
        lyrics: if lrc_path(path).is_some() { 2 } else { 0 },
        rg: false,
    };
    if let Ok(f) = lofty::read_from_path(path) {
        p.duration_ms = f.properties().duration().as_millis() as i64;
        if let Some(tag) = f.primary_tag().or_else(|| f.first_tag()) {
            if let Some(v) = tag.title() { if !v.trim().is_empty() { p.title = v.trim().to_string(); } }
            if let Some(v) = tag.artist() { p.artist = v.trim().to_string(); }
            if let Some(v) = tag.album() { if !v.trim().is_empty() { p.album = v.trim().to_string(); } }
            if let Some(v) = tag.genre() { p.genre = v.trim().to_string(); }
            if let Some(v) = tag.get_string(&ItemKey::AlbumArtist) { p.album_artist = v.trim().to_string(); }
            let year = tag
                .get_string(&ItemKey::Year)
                .or_else(|| tag.get_string(&ItemKey::RecordingDate))
                .or_else(|| tag.get_string(&ItemKey::OriginalReleaseDate));
            if let Some(y) = year { p.year = parse_year(y); }
            p.number = tag.track().unwrap_or(0) as i64;
            p.disc = tag.disk().unwrap_or(0) as i64;
            p.rg = tag.get_string(&ItemKey::ReplayGainTrackGain).is_some();
            if tag.get_string(&ItemKey::Lyrics).map(|l| !l.trim().is_empty()).unwrap_or(false) {
                p.lyrics |= 1;
            }
            if let Some(pic) = tag.pictures().first() {
                p.picture = Some(pic.data().to_vec());
            }
        }
    }
    if p.artist.is_empty() { p.artist = "Artista desconhecido".into(); }
    if p.album_artist.is_empty() { p.album_artist = p.artist.clone(); }
    p
}

/// Arquivo .lrc com o mesmo nome da música (01 Faixa.flac -> 01 Faixa.lrc), como o EchoPod lê.
pub fn lrc_path(audio: &Path) -> Option<PathBuf> {
    for ext in ["lrc", "LRC", "Lrc"] {
        let p = audio.with_extension(ext);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

const COVER_NAMES: &[&str] = &["cover", "folder", "front", "albumart"];

pub fn folder_cover(dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    for e in entries.flatten() {
        let path = e.path();
        let stem = path.file_stem()?.to_string_lossy().to_lowercase();
        let ext = path.extension().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
        if COVER_NAMES.contains(&stem.as_str()) && matches!(ext.as_str(), "jpg" | "jpeg" | "png") {
            return Some(path);
        }
    }
    None
}

pub(crate) fn write_thumb(bytes: &[u8], out: &Path) -> bool {
    match image::load_from_memory(bytes) {
        Ok(img) => {
            let t = img.thumbnail(320, 320).to_rgb8();
            t.save_with_format(out, image::ImageFormat::Jpeg).is_ok()
        }
        Err(_) => false,
    }
}

#[tauri::command]
pub async fn scan_library<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: State<'_, AppState>) -> Res<usize> {
    let folders = library_folders(&state);
    let db = state.db.clone();
    let covers_dir = state.data_dir.join("covers");
    let _ = std::fs::create_dir_all(&covers_dir);
    tauri::async_runtime::spawn_blocking(move || -> Res<usize> {
        let mut files: Vec<PathBuf> = Vec::new();
        for f in &folders {
            for e in WalkDir::new(f).follow_links(true).into_iter().flatten() {
                if !e.file_type().is_file() { continue; }
                let ext = e.path().extension().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
                if AUDIO_EXTS.contains(&ext.as_str()) {
                    files.push(e.path().to_path_buf());
                }
            }
        }
        let total = files.len();
        let known: HashMap<String, (i64, i64)> = {
            let conn = db.lock().unwrap();
            let mut st = conn.prepare("SELECT path,size,mtime FROM tracks").map_err(err)?;
            let rows = st
                .query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?))))
                .map_err(err)?;
            rows.flatten().collect()
        };
        let mut seen: HashSet<String> = HashSet::new();
        let mut album_pics: HashMap<String, Vec<u8>> = HashMap::new();
        let mut album_folder_cover: HashMap<String, PathBuf> = HashMap::new();
        let mut batch: Vec<(String, Parsed, i64, i64, String, Option<String>)> = Vec::new();

        let flush = |batch: &mut Vec<(String, Parsed, i64, i64, String, Option<String>)>| -> Res<()> {
            if batch.is_empty() { return Ok(()); }
            let mut conn = db.lock().unwrap();
            let tx = conn.transaction().map_err(err)?;
            for (path, p, size, mtime, ext, fc) in batch.drain(..) {
                let key = album_key(&p.album_artist, &p.album);
                tx.execute(
                    "INSERT INTO tracks(path,title,artist,album_artist,album,album_key,genre,year,disc,number,duration_ms,size,mtime,format,device_ok,folder_cover,lyrics,has_rg,added)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,strftime('%s','now'))
                     ON CONFLICT(path) DO UPDATE SET title=excluded.title,artist=excluded.artist,album_artist=excluded.album_artist,
                       album=excluded.album,album_key=excluded.album_key,genre=excluded.genre,year=excluded.year,disc=excluded.disc,
                       number=excluded.number,duration_ms=excluded.duration_ms,size=excluded.size,mtime=excluded.mtime,
                       format=excluded.format,device_ok=excluded.device_ok,folder_cover=excluded.folder_cover,lyrics=excluded.lyrics,has_rg=excluded.has_rg",
                    params![path, p.title, p.artist, p.album_artist, p.album, key, p.genre, p.year, p.disc, p.number,
                            p.duration_ms, size, mtime, ext, device_supports(&ext) as i64, fc, p.lyrics, p.rg as i64],
                ).map_err(err)?;
            }
            tx.commit().map_err(err)
        };

        for (i, file) in files.iter().enumerate() {
            let path_s = file.to_string_lossy().to_string();
            seen.insert(path_s.clone());
            let size = std::fs::metadata(file).map(|m| m.len() as i64).unwrap_or(0);
            let mtime = mtime_secs(file);
            if i % 25 == 0 {
                let _ = app.emit("scan-progress", ScanProgress { done: i, total, current: path_s.clone() });
            }
            if known.get(&path_s) == Some(&(size, mtime)) { continue; }
            let p = read_tags(file);
            let key = album_key(&p.album_artist, &p.album);
            let ext = file.extension().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
            let fc = file.parent().and_then(folder_cover);
            if let Some(c) = &fc { album_folder_cover.entry(key.clone()).or_insert(c.clone()); }
            if let Some(pic) = &p.picture { album_pics.entry(key.clone()).or_insert_with(|| pic.clone()); }
            batch.push((path_s, p, size, mtime, ext, fc.map(|c| c.to_string_lossy().to_string())));
            if batch.len() >= 200 { flush(&mut batch)?; }
        }
        flush(&mut batch)?;

        // remove o que sumiu do disco
        {
            let conn = db.lock().unwrap();
            let gone: Vec<String> = known.keys().filter(|k| !seen.contains(*k)).cloned().collect();
            for g in gone {
                conn.execute("DELETE FROM tracks WHERE path=?1", params![g]).map_err(err)?;
            }
            conn.execute("DELETE FROM albums WHERE album_key NOT IN (SELECT DISTINCT album_key FROM tracks)", []).map_err(err)?;
        }

        // .lrc criado ou apagado depois (o arquivo de áudio não mudou)
        {
            let mut conn = db.lock().unwrap();
            let rows: Vec<(i64, String, i64)> = {
                let mut st = conn.prepare("SELECT id,path,lyrics FROM tracks").map_err(err)?;
                let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(err)?.flatten().collect();
                v
            };
            let tx = conn.transaction().map_err(err)?;
            for (id, path, lyr) in rows {
                let want = (lyr & 1) | if lrc_path(Path::new(&path)).is_some() { 2 } else { 0 };
                if want != lyr {
                    tx.execute("UPDATE tracks SET lyrics=?2 WHERE id=?1", params![id, want]).map_err(err)?;
                }
            }
            tx.commit().map_err(err)?;
        }

        // capas
        let keys: HashSet<String> = album_pics.keys().chain(album_folder_cover.keys()).cloned().collect();
        for key in keys {
            let out = covers_dir.join(format!("{:08x}.jpg", fnv1a(key.as_bytes())));
            let ok = if let Some(fc) = album_folder_cover.get(&key) {
                std::fs::read(fc).map(|b| write_thumb(&b, &out)).unwrap_or(false)
            } else { false } || album_pics.get(&key).map(|b| write_thumb(b, &out)).unwrap_or(false);
            if ok {
                let conn = db.lock().unwrap();
                conn.execute(
                    "INSERT INTO albums(album_key,cover) VALUES(?1,?2) ON CONFLICT(album_key) DO UPDATE SET cover=excluded.cover",
                    params![key, out.to_string_lossy()],
                ).map_err(err)?;
            }
        }
        let _ = app.emit("scan-progress", ScanProgress { done: total, total, current: String::new() });
        Ok(total)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
pub fn list_albums(state: State<AppState>) -> Res<Vec<Album>> {
    let conn = state.db.lock().unwrap();
    let mut st = conn
        .prepare(
            "SELECT t.album_key, MIN(t.album) album, MIN(t.album_artist) aa, MAX(t.year) y, MIN(t.genre) g,
                    COUNT(*) n, SUM(t.duration_ms) d, SUM(t.size) s, a.cover, MIN(t.device_ok) ok,
                    (SELECT 1 FROM sync_albums sa WHERE sa.album_key=t.album_key) sel,
                    (SELECT COUNT(DISTINCT d.track_id) FROM device_tracks d JOIN tracks t2 ON t2.id=d.track_id WHERE t2.album_key=t.album_key) dev,
                    EXISTS(SELECT 1 FROM favorites f WHERE f.album_key=t.album_key) fav
             FROM tracks t LEFT JOIN albums a ON a.album_key=t.album_key
             GROUP BY t.album_key ORDER BY lower(aa), y, lower(album)",
        )
        .map_err(err)?;
    let rows = st
        .query_map([], |r| {
            Ok(Album {
                album_key: r.get(0)?,
                album: r.get(1)?,
                album_artist: r.get(2)?,
                year: r.get(3)?,
                genre: r.get(4)?,
                tracks: r.get(5)?,
                duration_ms: r.get(6)?,
                size: r.get(7)?,
                cover: r.get(8)?,
                device_ok: r.get::<_, i64>(9)? != 0,
                selected: r.get::<_, Option<i64>>(10)?.is_some(),
                on_device: r.get(11)?,
                favorite: r.get::<_, i64>(12)? != 0,
            })
        })
        .map_err(err)?;
    Ok(rows.flatten().collect())
}

#[tauri::command]
pub fn list_tracks(state: State<AppState>, album_key: Option<String>, query: Option<String>) -> Res<Vec<Track>> {
    let conn = state.db.lock().unwrap();
    let order = "ORDER BY lower(album_artist), year, lower(album), disc, number, lower(title)";
    let out: Vec<Track> = if let Some(k) = album_key {
        let mut st = conn.prepare(&format!("{TRACK_SELECT} WHERE album_key=?1 {order}")).map_err(err)?;
        let v = st.query_map(params![k], row_to_track).map_err(err)?.flatten().collect();
        v
    } else if let Some(q) = query.filter(|q| !q.trim().is_empty()) {
        let like = format!("%{}%", q.trim());
        let mut st = conn
            .prepare(&format!(
                "{TRACK_SELECT} WHERE title LIKE ?1 OR artist LIKE ?1 OR album LIKE ?1 OR album_artist LIKE ?1 {order} LIMIT 2000"
            ))
            .map_err(err)?;
        let v = st.query_map(params![like], row_to_track).map_err(err)?.flatten().collect();
        v
    } else {
        let mut st = conn.prepare(&format!("{TRACK_SELECT} {order}")).map_err(err)?;
        let v = st.query_map([], row_to_track).map_err(err)?.flatten().collect();
        v
    };
    Ok(out)
}

#[tauri::command]
pub fn album_cover(state: State<AppState>, album_key: String) -> Option<String> {
    let conn = state.db.lock().unwrap();
    conn.query_row("SELECT cover FROM albums WHERE album_key=?1", params![album_key], |r| r.get(0))
        .optional()
        .ok()
        .flatten()
        .flatten()
}
