//! Escaner do aparelho: descobre tudo o que está no Echo (copiado pelo K7 ou não),
//! liga cada arquivo à música correspondente da biblioteca e alimenta a seção "No aparelho".
use crate::library::read_tags;
use crate::util::*;
use crate::AppState;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{Emitter, State};
use walkdir::WalkDir;

pub const INTERNAL_PREFIX: &str = ":internal/";
const SPOKEN: &[&str] = &["podcasts", "podcast", "audiobooks", "audiobook"];
const SKIP_DIRS: &[&str] = &["system volume information", "$recycle.bin", "themes"];

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct DeviceScanSummary {
    pub files: usize,
    pub music: usize,
    pub spoken: usize,
    pub matched: usize,
    pub unmatched: usize,
    pub bytes: u64,
    pub scanned_at: i64,
}

#[derive(Serialize, Clone)]
struct Progress {
    done: usize,
    total: usize,
}

fn norm(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn collect(root: &Path, prefix: &str, out: &mut Vec<(String, PathBuf)>) {
    let walker = WalkDir::new(root).into_iter().filter_entry(|e| {
        if e.depth() == 0 {
            return true;
        }
        let name = e.file_name().to_string_lossy().to_lowercase();
        !(name.starts_with('.') || (e.file_type().is_dir() && e.depth() == 1 && SKIP_DIRS.contains(&name.as_str())))
    });
    for e in walker.flatten() {
        if !e.file_type().is_file() {
            continue;
        }
        let ext = e.path().extension().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !AUDIO_EXTS.contains(&ext.as_str()) && ext != "dsf" && ext != "dff" {
            continue;
        }
        if let Ok(rel) = e.path().strip_prefix(root) {
            let rel = rel.to_string_lossy().replace('\\', "/");
            out.push((nfc(&format!("{prefix}{rel}")), e.path().to_path_buf()));
        }
    }
}

/// Faz a varredura (bloqueante). Usada pelo botão e ao fim de cada sincronização.
pub fn scan_blocking<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    db: &Arc<Mutex<rusqlite::Connection>>,
    card: &Path,
    internal: Option<&Path>,
) -> Res<DeviceScanSummary> {
    let mut files = Vec::new();
    collect(card, "", &mut files);
    if let Some(i) = internal {
        collect(i, INTERNAL_PREFIX, &mut files);
    }
    let total = files.len();
    let card_s = card.to_string_lossy().to_string();
    let cached: HashMap<String, (i64, i64)> = {
        let conn = db.lock().unwrap();
        // outro cartão? começa do zero
        if crate::db::get_setting(&conn, "device_scan_root").as_deref() != Some(card_s.as_str()) {
            conn.execute("DELETE FROM device_tracks", []).map_err(err)?;
            crate::db::set_setting(&conn, "device_scan_root", &card_s).map_err(err)?;
        }
        let mut st = conn.prepare("SELECT rel,size,mtime FROM device_tracks").map_err(err)?;
        let v = st
            .query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?))))
            .map_err(err)?
            .flatten()
            .collect();
        v
    };

    let mut seen = HashSet::new();
    let mut batch = Vec::new();
    for (i, (rel, path)) in files.iter().enumerate() {
        if i % 20 == 0 {
            let _ = app.emit("device-scan-progress", Progress { done: i, total });
        }
        seen.insert(rel.clone());
        let size = std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0);
        let mtime = mtime_secs(path);
        if cached.get(rel) == Some(&(size, mtime)) {
            continue;
        }
        batch.push((rel.clone(), path.clone(), size, mtime, read_tags(path)));
    }
    {
        let mut conn = db.lock().unwrap();
        let tx = conn.transaction().map_err(err)?;
        for (rel, path, size, mtime, t) in batch {
            let first = rel.trim_start_matches(INTERNAL_PREFIX).split('/').next().unwrap_or("").to_lowercase();
            let kind = if !rel.starts_with(INTERNAL_PREFIX) && SPOKEN.contains(&first.as_str()) && rel.contains('/') {
                if first.starts_with("audiobook") { "audiobook" } else { "podcast" }
            } else {
                "music"
            };
            let drive = if rel.starts_with(INTERNAL_PREFIX) { "internal" } else { "card" };
            let ext = path.extension().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
            tx.execute(
                "INSERT INTO device_tracks(rel,drive,abs_path,size,mtime,title,artist,album_artist,album,genre,year,disc,number,duration_ms,format,kind)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)
                 ON CONFLICT(rel) DO UPDATE SET drive=excluded.drive,abs_path=excluded.abs_path,size=excluded.size,mtime=excluded.mtime,
                   title=excluded.title,artist=excluded.artist,album_artist=excluded.album_artist,album=excluded.album,genre=excluded.genre,
                   year=excluded.year,disc=excluded.disc,number=excluded.number,duration_ms=excluded.duration_ms,format=excluded.format,kind=excluded.kind",
                params![rel, drive, path.to_string_lossy(), size, mtime, t.title, t.artist, t.album_artist, t.album, t.genre,
                        t.year, t.disc, t.number, t.duration_ms, ext, kind],
            )
            .map_err(err)?;
        }
        // o que sumiu do aparelho
        let gone: Vec<String> = cached.keys().filter(|k| !seen.contains(*k)).cloned().collect();
        for g in gone {
            tx.execute("DELETE FROM device_tracks WHERE rel=?1", params![g]).map_err(err)?;
        }
        tx.commit().map_err(err)?;
    }
    let summary = link_to_library(db)?;
    let _ = app.emit("device-scan-progress", Progress { done: total, total });
    Ok(summary)
}

/// Liga cada arquivo do aparelho a uma música da biblioteca:
/// primeiro pelo manifesto do K7 (exato), depois por artista + título (+ duração parecida).
pub fn link_to_library(db: &Arc<Mutex<rusqlite::Connection>>) -> Res<DeviceScanSummary> {
    let conn = db.lock().unwrap();
    let card: String = crate::db::get_setting(&conn, "device_scan_root").unwrap_or_default();
    let manifest_src: HashMap<String, String> = std::fs::read_to_string(Path::new(&card).join(".k7").join("manifest.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("files").and_then(|f| f.as_object().cloned()))
        .map(|m| {
            m.into_iter()
                .filter_map(|(k, v)| v.get("src").and_then(|s| s.as_str()).map(|s| (nfc(&k), s.to_string())))
                .collect()
        })
        .unwrap_or_default();
    let mut by_path: HashMap<String, i64> = HashMap::new();
    let mut by_name: HashMap<String, Vec<(i64, i64, String)>> = HashMap::new();
    {
        let mut st = conn.prepare("SELECT id,path,artist,album_artist,title,duration_ms,album FROM tracks").map_err(err)?;
        let rows = st
            .query_map([], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?, r.get::<_, i64>(5)?, r.get::<_, String>(6)?))
            })
            .map_err(err)?;
        for (id, path, artist, aa, title, dur, album) in rows.flatten() {
            by_path.insert(path, id);
            by_name.entry(format!("{}|{}", norm(&artist), norm(&title))).or_default().push((id, dur, norm(&album)));
            if aa != artist {
                by_name.entry(format!("{}|{}", norm(&aa), norm(&title))).or_default().push((id, dur, norm(&album)));
            }
        }
    }
    let mut st = conn
        .prepare("SELECT rel,artist,album_artist,title,duration_ms,album,kind,size FROM device_tracks")
        .map_err(err)?;
    let rows: Vec<(String, String, String, String, i64, String, String, i64)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))
        .map_err(err)?
        .flatten()
        .collect();
    drop(st);
    let mut s = DeviceScanSummary { scanned_at: now(), ..Default::default() };
    for (rel, artist, aa, title, dur, album, kind, size) in rows {
        s.files += 1;
        s.bytes += size.max(0) as u64;
        if kind != "music" {
            s.spoken += 1;
        } else {
            s.music += 1;
        }
        let managed = manifest_src.contains_key(&rel);
        let mut id = manifest_src.get(&rel).and_then(|src| by_path.get(src)).copied();
        if id.is_none() && kind == "music" {
            let mut cands: Vec<&(i64, i64, String)> = Vec::new();
            for k in [format!("{}|{}", norm(&artist), norm(&title)), format!("{}|{}", norm(&aa), norm(&title))] {
                if let Some(v) = by_name.get(&k) {
                    cands.extend(v.iter());
                }
            }
            let album_n = norm(&album);
            id = cands
                .iter()
                .filter(|(_, d, _)| dur == 0 || *d == 0 || (d - dur).abs() <= 3000)
                .min_by_key(|(_, d, a)| (if *a == album_n { 0 } else { 1 }, (d - dur).abs()))
                .map(|(i, _, _)| *i);
        }
        if id.is_some() {
            s.matched += 1;
        } else if kind == "music" {
            s.unmatched += 1;
        }
        conn.execute(
            "UPDATE device_tracks SET track_id=?2, managed=?3 WHERE rel=?1",
            params![rel, id, managed as i64],
        )
        .map_err(err)?;
    }
    let _ = crate::db::set_setting(&conn, "device_scan_summary", &serde_json::to_string(&s).unwrap_or_default());
    Ok(s)
}

#[tauri::command]
pub async fn scan_device<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: State<'_, AppState>) -> Res<DeviceScanSummary> {
    let info = crate::device::detect(&state);
    let card = info.card.ok_or("Conecte o Echo Mini para escanear.")?;
    let internal = info.internal.map(|i| PathBuf::from(i.root));
    // reproduções e favoritos do Echo entram já ao escanear
    let _ = crate::lastfm::import_log(&state, Path::new(&card.root));
    crate::favorites::merge_with_card(&state, Path::new(&card.root), false);
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || scan_blocking(&app, &db, Path::new(&card.root), internal.as_deref()))
        .await
        .map_err(err)?
}

#[tauri::command]
pub fn device_scan_summary(state: State<AppState>) -> Option<DeviceScanSummary> {
    let conn = state.db.lock().unwrap();
    crate::db::get_setting(&conn, "device_scan_summary").and_then(|s| serde_json::from_str(&s).ok())
}

#[derive(Serialize)]
pub struct DeviceTrack {
    pub rel: String,
    pub abs_path: String,
    pub drive: String,
    pub title: String,
    pub artist: String,
    pub album_artist: String,
    pub album: String,
    pub year: i64,
    pub disc: i64,
    pub number: i64,
    pub duration_ms: i64,
    pub size: i64,
    pub format: String,
    pub managed: bool,
    pub track_id: Option<i64>,
    pub folder: String,
}

#[tauri::command]
pub fn device_tracks(state: State<AppState>, kind: String) -> Res<Vec<DeviceTrack>> {
    let conn = state.db.lock().unwrap();
    let mut st = conn
        .prepare(
            "SELECT rel,abs_path,drive,title,artist,album_artist,album,year,disc,number,duration_ms,size,format,managed,track_id
             FROM device_tracks WHERE kind=?1
             ORDER BY lower(album_artist), year, lower(album), disc, number, lower(title), rel",
        )
        .map_err(err)?;
    let v = st
        .query_map(params![kind], |r| {
            let rel: String = r.get(0)?;
            let folder = rel.rsplit_once('/').map(|(a, _)| a.to_string()).unwrap_or_default();
            Ok(DeviceTrack {
                rel,
                abs_path: r.get(1)?,
                drive: r.get(2)?,
                title: r.get(3)?,
                artist: r.get(4)?,
                album_artist: r.get(5)?,
                album: r.get(6)?,
                year: r.get(7)?,
                disc: r.get(8)?,
                number: r.get(9)?,
                duration_ms: r.get(10)?,
                size: r.get(11)?,
                format: r.get(12)?,
                managed: r.get::<_, i64>(13)? != 0,
                track_id: r.get(14)?,
                folder,
            })
        })
        .map_err(err)?
        .flatten()
        .collect();
    Ok(v)
}

#[derive(Serialize)]
pub struct DeviceAlbum {
    pub album: String,
    pub album_artist: String,
    pub year: i64,
    pub tracks: i64,
    pub size: i64,
    pub duration_ms: i64,
    pub cover: Option<String>,
    pub in_library: i64,
}

#[tauri::command]
pub fn device_albums(state: State<AppState>) -> Res<Vec<DeviceAlbum>> {
    let conn = state.db.lock().unwrap();
    let mut st = conn
        .prepare(
            "SELECT MIN(d.album), MIN(d.album_artist), MAX(d.year), COUNT(*), SUM(d.size), SUM(d.duration_ms),
                    (SELECT a.cover FROM device_tracks d2 JOIN tracks t ON t.id=d2.track_id JOIN albums a ON a.album_key=t.album_key
                      WHERE lower(d2.album)=lower(d.album) AND lower(d2.album_artist)=lower(d.album_artist) LIMIT 1),
                    COUNT(d.track_id), MIN(d.abs_path)
             FROM device_tracks d WHERE d.kind='music'
             GROUP BY lower(d.album_artist), lower(d.album) ORDER BY lower(MIN(d.album_artist)), MAX(d.year), lower(MIN(d.album))",
        )
        .map_err(err)?;
    let v = st
        .query_map([], |r| {
            let cover: Option<String> = r.get(6)?;
            let first: String = r.get(8)?;
            Ok(DeviceAlbum {
                album: r.get(0)?,
                album_artist: r.get(1)?,
                year: r.get(2)?,
                tracks: r.get(3)?,
                size: r.get(4)?,
                duration_ms: r.get(5)?,
                cover: cover.or_else(|| {
                    Path::new(&first)
                        .parent()
                        .and_then(crate::library::folder_cover)
                        .map(|p| p.to_string_lossy().to_string())
                }),
                in_library: r.get(7)?,
            })
        })
        .map_err(err)?
        .flatten()
        .collect();
    Ok(v)
}

#[derive(Serialize)]
pub struct DevicePlaylist {
    pub name: String,
    pub rel: String,
    pub entries: usize,
    pub managed: bool,
}

#[tauri::command]
pub fn device_playlists(state: State<AppState>) -> Res<Vec<DevicePlaylist>> {
    let card = crate::device::detect(&state).card.ok_or("Conecte o Echo Mini.")?;
    let root = PathBuf::from(&card.root);
    let k7_dir = root.join("Playlists");
    let manifest = std::fs::read_to_string(root.join(".k7").join("manifest.json")).unwrap_or_default();
    let mut v = Vec::new();
    let walker = WalkDir::new(&root).max_depth(6).into_iter().filter_entry(|e| {
        e.depth() == 0 || !e.file_name().to_string_lossy().starts_with('.')
    });
    for e in walker.flatten() {
        let p = e.path();
        let ext = p.extension().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !e.file_type().is_file() || (ext != "m3u" && ext != "m3u8") {
            continue;
        }
        let text = std::fs::read(p).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
        let entries = text.lines().filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#')).count();
        let rel = p.strip_prefix(&root).unwrap_or(p).to_string_lossy().replace('\\', "/");
        v.push(DevicePlaylist {
            name: p.file_stem().unwrap().to_string_lossy().to_string(),
            managed: p.starts_with(&k7_dir) && manifest.contains(&format!("\"{rel}\"")),
            rel,
            entries,
        });
    }
    v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(v)
}

/// Faixas de uma playlist do aparelho, na ordem do arquivo (as que existirem).
#[tauri::command]
pub fn device_playlist_tracks(state: State<AppState>, rel: String) -> Res<Vec<DeviceTrack>> {
    let card = crate::device::detect(&state).card.ok_or("Conecte o Echo Mini.")?;
    let root = PathBuf::from(&card.root);
    let p = root.join(&rel);
    let text = std::fs::read(&p).map(|b| String::from_utf8_lossy(&b).to_string()).map_err(err)?;
    let folder = rel.rsplit_once('/').map(|(a, _)| a.to_string()).unwrap_or_default();
    let all = device_tracks(state, "music".into())?;
    let mut by_rel: HashMap<String, usize> = HashMap::new();
    for (i, t) in all.iter().enumerate() {
        by_rel.insert(t.rel.to_lowercase(), i);
    }
    let mut out: Vec<usize> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let e = line.replace('\\', "/");
        let cands = [format!("{folder}/{e}"), e.clone(), e.trim_start_matches('/').to_string()];
        for c in cands {
            let c = clean_rel(&c).to_lowercase();
            if let Some(&i) = by_rel.get(&nfc(&c)) {
                out.push(i);
                break;
            }
        }
    }
    Ok(out.into_iter().map(|i| clone_dt(&all[i])).collect())
}

fn clone_dt(t: &DeviceTrack) -> DeviceTrack {
    DeviceTrack {
        rel: t.rel.clone(),
        abs_path: t.abs_path.clone(),
        drive: t.drive.clone(),
        title: t.title.clone(),
        artist: t.artist.clone(),
        album_artist: t.album_artist.clone(),
        album: t.album.clone(),
        year: t.year,
        disc: t.disc,
        number: t.number,
        duration_ms: t.duration_ms,
        size: t.size,
        format: t.format.clone(),
        managed: t.managed,
        track_id: t.track_id,
        folder: t.folder.clone(),
    }
}

fn clean_rel(p: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

// ---------- ejetar ----------

fn run(cmd: &str, args: &[&str]) -> Result<(), String> {
    let mut c = std::process::Command::new(cmd);
    c.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // sem janela de console
    }
    let out = c.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn eject_one(root: &str) -> Result<(), String> {
    if cfg!(windows) {
        let letter: String = root.chars().take(2).collect(); // "E:"
        let script = format!(
            "$s=New-Object -ComObject Shell.Application; $d=$s.Namespace(17).ParseName('{letter}'); if($d){{$d.InvokeVerb('Eject')}}; Start-Sleep -Milliseconds 1500"
        );
        run("powershell", &["-NoProfile", "-NonInteractive", "-Command", &script])
    } else if cfg!(target_os = "macos") {
        run("diskutil", &["eject", root])
    } else {
        run("gio", &["mount", "-e", root]).or_else(|_| run("umount", &[root]))
    }
}

#[tauri::command]
pub async fn eject_device(state: State<'_, AppState>) -> Res<String> {
    if state.syncing.load(std::sync::atomic::Ordering::SeqCst) {
        return Err("Espere a sincronização terminar para ejetar.".into());
    }
    let info = crate::device::detect(&state);
    let mut roots: Vec<String> = Vec::new();
    if let Some(c) = &info.card {
        roots.push(c.root.clone());
    }
    if let Some(i) = &info.internal {
        roots.push(i.root.clone());
    }
    if roots.is_empty() {
        return Err("O Echo Mini não está conectado.".into());
    }
    let errors: Vec<String> = tauri::async_runtime::spawn_blocking(move || {
        roots.iter().filter_map(|r| eject_one(r).err().map(|e| format!("{r}: {e}"))).collect()
    })
    .await
    .map_err(err)?;
    std::thread::sleep(std::time::Duration::from_millis(800));
    let still = crate::device::detect(&state);
    if still.card.is_none() && still.internal.is_none() {
        Ok("Pode desconectar o Echo Mini.".into())
    } else if errors.is_empty() {
        Err("O sistema ainda não liberou o aparelho. Feche janelas abertas nele e tente de novo.".into())
    } else {
        Err(format!("Não consegui ejetar: {}", errors.join("; ")))
    }
}
