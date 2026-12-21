use crate::util::*;
use crate::AppState;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use tauri::{Emitter, State};
use tauri_plugin_shell::ShellExt;
use unicode_normalization::UnicodeNormalization;

const MANIFEST_DIR: &str = ".k7";
const MANIFEST: &str = "manifest.json";

#[derive(Serialize, Deserialize, Default)]
struct Manifest {
    version: u32,
    files: BTreeMap<String, ManifestEntry>,
}

#[derive(Serialize, Deserialize, Clone)]
struct ManifestEntry {
    src: String,
    size: i64,
    mtime: i64,
    #[serde(default)]
    kind: String,
}

#[derive(Clone)]
enum Source {
    File { path: String, size: i64, mtime: i64 },
    Text(String),
}

#[derive(Clone)]
struct Wanted {
    source: Source,
    kind: &'static str,
}

#[derive(Serialize)]
pub struct SyncPlan {
    pub copy_files: usize,
    pub copy_bytes: u64,
    pub delete_files: usize,
    pub delete_bytes: u64,
    pub keep_files: usize,
    pub playlists: usize,
    pub episodes: usize,
    pub book_files: usize,
    pub skipped_unsupported: usize,
    pub free_bytes: u64,
    pub fits: bool,
    pub card: Option<String>,
    pub played_from_device: usize,
}

#[derive(Serialize, Clone)]
struct SyncProgress {
    phase: String,
    done: usize,
    total: usize,
    current: String,
}

#[derive(Serialize)]
pub struct SyncResult {
    pub copied: usize,
    pub deleted: usize,
    pub errors: Vec<String>,
    pub echo_sync: String,
    pub echo_sync_ok: bool,
}

// ---------- seleção ----------

#[tauri::command]
pub fn set_sync_album(state: State<AppState>, album_key: String, on: bool) -> Res<()> {
    let conn = state.db.lock().unwrap();
    if on {
        conn.execute("INSERT OR IGNORE INTO sync_albums(album_key) VALUES(?1)", params![album_key])
    } else {
        conn.execute("DELETE FROM sync_albums WHERE album_key=?1", params![album_key])
    }
    .map_err(err)?;
    Ok(())
}

#[tauri::command]
pub fn set_sync_all_albums(state: State<AppState>, on: bool) -> Res<()> {
    let conn = state.db.lock().unwrap();
    if on {
        conn.execute("INSERT OR IGNORE INTO sync_albums(album_key) SELECT DISTINCT album_key FROM tracks", [])
    } else {
        conn.execute("DELETE FROM sync_albums", [])
    }
    .map_err(err)?;
    Ok(())
}

/// Marca para o Echo os álbuns que ainda não estão (inteiros) no aparelho.
#[tauri::command]
pub fn set_sync_missing_albums(state: State<AppState>) -> Res<usize> {
    let conn = state.db.lock().unwrap();
    // (os gatilhos da view não entram na contagem do SQLite, então contamos antes)
    let before: i64 = conn.query_row("SELECT COUNT(*) FROM sync_albums", [], |r| r.get(0)).map_err(err)?;
    conn.execute(
        "INSERT OR IGNORE INTO sync_albums(album_key)
         SELECT t.album_key FROM tracks t
         GROUP BY t.album_key
         HAVING SUM(t.device_ok) > 0 AND SUM(CASE WHEN t.device_ok=1 AND EXISTS(SELECT 1 FROM device_tracks d WHERE d.track_id=t.id) THEN 1 ELSE 0 END) < SUM(t.device_ok)",
        [],
    )
    .map_err(err)?;
    let after: i64 = conn.query_row("SELECT COUNT(*) FROM sync_albums", [], |r| r.get(0)).map_err(err)?;
    Ok((after - before).max(0) as usize)
}

#[tauri::command]
pub fn set_sync_playlist(state: State<AppState>, id: i64, on: bool) -> Res<()> {
    let conn = state.db.lock().unwrap();
    if on {
        conn.execute("INSERT OR IGNORE INTO sync_playlists(playlist_id) VALUES(?1)", params![id])
    } else {
        conn.execute("DELETE FROM sync_playlists WHERE playlist_id=?1", params![id])
    }
    .map_err(err)?;
    Ok(())
}

#[tauri::command]
pub fn set_sync_podcast(state: State<AppState>, id: i64, on: bool) -> Res<()> {
    let conn = state.db.lock().unwrap();
    if on {
        conn.execute("INSERT OR IGNORE INTO sync_podcasts(podcast_id) VALUES(?1)", params![id])
    } else {
        conn.execute("DELETE FROM sync_podcasts WHERE podcast_id=?1", params![id])
    }
    .map_err(err)?;
    Ok(())
}

// ---------- manifesto ----------

fn read_manifest(card: &Path) -> Manifest {
    std::fs::read_to_string(card.join(MANIFEST_DIR).join(MANIFEST))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn write_manifest(card: &Path, m: &Manifest) -> Res<()> {
    let dir = card.join(MANIFEST_DIR);
    std::fs::create_dir_all(&dir).map_err(err)?;
    let tmp = dir.join("manifest.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(m).map_err(err)?).map_err(err)?;
    std::fs::rename(&tmp, dir.join(MANIFEST)).map_err(err)
}

// ---------- marcadores do EchoPod (podcasts ouvidos no aparelho) ----------

pub(crate) struct Bookmark {
    pub key: u32,
    pub track_key: u32,
    pub position_ms: u32,
    pub chapter: u16,
    pub finished: bool,
}

pub(crate) fn read_bookmarks(card: &Path) -> Vec<Bookmark> {
    let Ok(data) = std::fs::read(card.join(".echo").join("bookmarks.bin")) else { return vec![] };
    const HEADER: usize = 12; // <4sHHI
    const RECORD: usize = 16; // <IIIHBB
    if data.len() < HEADER || &data[0..4] != b"EMBK" {
        return vec![];
    }
    let version = u16::from_le_bytes([data[4], data[5]]);
    let count = u16::from_le_bytes([data[6], data[7]]) as usize;
    let end = HEADER + count * RECORD;
    if version != 1 || count > 128 || data.len() < end + 4 {
        return vec![];
    }
    let stored = u32::from_le_bytes([data[end], data[end + 1], data[end + 2], data[end + 3]]);
    if fnv1a(&data[..end]) != stored {
        return vec![];
    }
    (0..count)
        .map(|i| {
            let o = HEADER + i * RECORD;
            let u = |a: usize| u32::from_le_bytes([data[a], data[a + 1], data[a + 2], data[a + 3]]);
            Bookmark { key: u(o), track_key: u(o + 4), position_ms: u(o + 8), chapter: u16::from_le_bytes([data[o + 12], data[o + 13]]), finished: data[o + 14] & 1 != 0 }
        })
        .collect()
}

/// Lê o que foi ouvido no Echo e marca os episódios no PC. Devolve quantos foram marcados como ouvidos.
fn pull_played(state: &AppState, card: &Path, manifest: &Manifest) -> usize {
    let marks = read_bookmarks(card);
    if marks.is_empty() {
        return 0;
    }
    let mut by_hash: HashMap<u32, &ManifestEntry> = HashMap::new();
    for (rel, e) in &manifest.files {
        if e.kind != "podcast" {
            continue;
        }
        for spelling in [rel.nfc().collect::<String>(), rel.nfd().collect::<String>()] {
            by_hash.insert(fnv1a(spelling.as_bytes()), e);
        }
    }
    let conn = state.db.lock().unwrap();
    let mut played = 0;
    for m in marks {
        let Some(e) = by_hash.get(&m.track_key).or_else(|| by_hash.get(&m.key)) else { continue };
        if m.finished {
            played += conn
                .execute("UPDATE episodes SET played=1, position_ms=0 WHERE local_path=?1 AND played=0", params![e.src])
                .unwrap_or(0);
        } else {
            let _ = conn.execute(
                "UPDATE episodes SET position_ms=?2 WHERE local_path=?1 AND played=0",
                params![e.src, m.position_ms as i64],
            );
        }
    }
    played
}

// ---------- o que deve estar no cartão ----------

struct Desired {
    files: BTreeMap<String, Wanted>,
    skipped_unsupported: usize,
    playlists: usize,
    episodes: usize,
    book_files: usize,
}

fn unique(rel: String, taken: &mut HashSet<String>) -> String {
    if taken.insert(rel.to_lowercase()) {
        return rel;
    }
    let (stem, ext) = match rel.rfind('.') {
        Some(i) => (rel[..i].to_string(), rel[i..].to_string()),
        None => (rel.clone(), String::new()),
    };
    for n in 2.. {
        let cand = format!("{stem} ({n}){ext}");
        if taken.insert(cand.to_lowercase()) {
            return cand;
        }
    }
    unreachable!()
}

fn desired(state: &AppState, card: Option<&Path>) -> Res<Desired> {
    let conn = state.db.lock().unwrap();
    struct T {
        id: i64,
        path: String,
        title: String,
        aa: String,
        album: String,
        key: String,
        disc: i64,
        number: i64,
        size: i64,
        mtime: i64,
        format: String,
        ok: bool,
        cover: Option<String>,
        lyrics: i64,
    }
    // músicas das playlists inteligentes marcadas
    let mut smart_lists: HashMap<i64, Vec<i64>> = HashMap::new();
    {
        let mut st = conn.prepare("SELECT p.id FROM playlists p JOIN sync_playlists s ON s.playlist_id=p.id WHERE p.rules IS NOT NULL").map_err(err)?;
        let ids: Vec<i64> = st.query_map([], |r| r.get(0)).map_err(err)?.flatten().collect();
        for id in ids {
            if let Some(r) = crate::playlists::rules_of(&conn, id) {
                smart_lists.insert(id, crate::playlists::smart_ids(&conn, &r)?);
            }
        }
    }
    let extra: Vec<String> = smart_lists.values().flatten().map(|i| i.to_string()).collect();
    let sql = format!("SELECT id,path,title,album_artist,album,album_key,disc,number,size,mtime,format,device_ok,folder_cover,lyrics FROM tracks
               WHERE album_key IN (SELECT album_key FROM sync_albums)
                  OR id IN (SELECT track_id FROM playlist_items WHERE playlist_id IN (SELECT playlist_id FROM sync_playlists))
                  OR id IN ({})
               ORDER BY album_key, disc, number, title", if extra.is_empty() { "0".into() } else { extra.join(",") });
    let mut st = conn.prepare(&sql).map_err(err)?;
    let tracks: Vec<T> = st
        .query_map([], |r| {
            Ok(T {
                id: r.get(0)?,
                path: r.get(1)?,
                title: r.get(2)?,
                aa: r.get(3)?,
                album: r.get(4)?,
                key: r.get(5)?,
                disc: r.get(6)?,
                number: r.get(7)?,
                size: r.get(8)?,
                mtime: r.get(9)?,
                format: r.get(10)?,
                ok: r.get::<_, i64>(11)? != 0,
                cover: r.get(12)?,
                lyrics: r.get(13)?,
            })
        })
        .map_err(err)?
        .flatten()
        .collect();

    let mut multi_disc: HashMap<String, i64> = HashMap::new();
    for t in &tracks {
        let e = multi_disc.entry(t.key.clone()).or_insert(0);
        *e = (*e).max(t.disc);
    }

    let mut files = BTreeMap::new();
    let mut taken = HashSet::new();
    let mut track_dest: HashMap<i64, String> = HashMap::new();
    let mut skipped = 0;
    let mut covers_done = HashSet::new();
    for t in &tracks {
        if !t.ok {
            skipped += 1;
            continue;
        }
        let dir = format!("Music/{}/{}", safe_name(&t.aa, 60), safe_name(&t.album, 80));
        let num = if multi_disc.get(&t.key).copied().unwrap_or(0) > 1 {
            format!("{}-{:02} ", t.disc.max(1), t.number)
        } else if t.number > 0 {
            format!("{:02} ", t.number)
        } else {
            String::new()
        };
        let rel = unique(format!("{dir}/{num}{}.{}", safe_name(&t.title, 90), t.format), &mut taken);
        track_dest.insert(t.id, rel.clone());
        let lrc_rel = format!("{}.lrc", &rel[..rel.rfind('.').unwrap_or(rel.len())]);
        files.insert(
            rel,
            Wanted { source: Source::File { path: t.path.clone(), size: t.size, mtime: t.mtime }, kind: "music" },
        );
        // letra: o EchoPod só lê .lrc ao lado da música; letra embutida vira .lrc no cartão
        if t.lyrics > 0 {
            let src = crate::library::lrc_path(Path::new(&t.path));
            if let Some(l) = src {
                let size = std::fs::metadata(&l).map(|m| m.len() as i64).unwrap_or(0);
                files.insert(lrc_rel, Wanted { source: Source::File { path: l.to_string_lossy().to_string(), size, mtime: mtime_secs(&l) }, kind: "lyrics" });
            } else if let Some(text) = crate::tags::embedded_lyrics(Path::new(&t.path)) {
                files.insert(lrc_rel, Wanted { source: Source::Text(text), kind: "lyrics" });
            }
        }
        if let Some(c) = &t.cover {
            if covers_done.insert(dir.clone()) {
                let p = Path::new(c);
                let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_else(|| "jpg".into());
                let size = std::fs::metadata(p).map(|m| m.len() as i64).unwrap_or(0);
                let rel = unique(format!("{dir}/cover.{ext}"), &mut taken);
                files.insert(rel, Wanted { source: Source::File { path: c.clone(), size, mtime: mtime_secs(p) }, kind: "cover" });
            }
        }
    }

    // playlists M3U8 — caminhos relativos à raiz do cartão, como o EchoPod resolve
    let mut st = conn
        .prepare("SELECT p.id,p.name FROM playlists p JOIN sync_playlists s ON s.playlist_id=p.id")
        .map_err(err)?;
    let pls: Vec<(i64, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(err)?.flatten().collect();
    let mut playlists = 0;
    for (id, name) in pls {
        let items: Vec<(i64, String, String, i64)> = if let Some(ids) = smart_lists.get(&id) {
            ids.iter()
                .filter_map(|tid| conn.query_row("SELECT id,title,artist,duration_ms FROM tracks WHERE id=?1", params![tid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).ok())
                .collect()
        } else {
            let mut st = conn
                .prepare("SELECT i.track_id,t.title,t.artist,t.duration_ms FROM playlist_items i JOIN tracks t ON t.id=i.track_id WHERE i.playlist_id=?1 ORDER BY i.pos")
                .map_err(err)?;
            let v = st
                .query_map(params![id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .map_err(err)?
                .flatten()
                .collect();
            v
        };
        let mut text = String::from("#EXTM3U\n");
        for (tid, title, artist, dur) in items {
            if let Some(dest) = track_dest.get(&tid) {
                text.push_str(&format!("#EXTINF:{},{} - {}\n{}\n", dur / 1000, artist, title, dest));
            }
        }
        let rel = unique(format!("Playlists/{}.m3u8", safe_name(&name, 60)), &mut taken);
        files.insert(rel, Wanted { source: Source::Text(text), kind: "playlist" });
        playlists += 1;
    }

    // podcasts — pasta "Podcasts" na raiz vai para a estante de Podcasts do EchoPod
    let mut st = conn
        .prepare(
            "SELECT p.id,p.title,p.keep FROM podcasts p JOIN sync_podcasts s ON s.podcast_id=p.id",
        )
        .map_err(err)?;
    let pods: Vec<(i64, String, i64)> =
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(err)?.flatten().collect();
    let mut episodes = 0;
    for (pid, title, keep) in pods {
        let mut st = conn
            .prepare(
                "SELECT local_path FROM episodes WHERE podcast_id=?1 AND played=0 AND local_path IS NOT NULL
                 ORDER BY published DESC LIMIT ?2",
            )
            .map_err(err)?;
        let eps: Vec<String> = st.query_map(params![pid, keep], |r| r.get(0)).map_err(err)?.flatten().collect();
        for path in eps {
            let p = Path::new(&path);
            if !p.is_file() {
                continue;
            }
            let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            if !device_supports(&ext) {
                skipped += 1;
                continue;
            }
            let name = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let rel = unique(format!("Podcasts/{}/{}", safe_name(&title, 60), nfc(&name)), &mut taken);
            let size = std::fs::metadata(p).map(|m| m.len() as i64).unwrap_or(0);
            let mtime = mtime_secs(p);
            files.insert(rel, Wanted { source: Source::File { path: path.clone(), size, mtime }, kind: "podcast" });
            episodes += 1;
        }
    }
    // audiolivros — pasta Audiobook(s)/Autor/Livro na raiz do cartão
    let ab_root = card.and_then(crate::audiobooks::card_folder).unwrap_or_else(|| "Audiobook".to_string());
    let mut st = conn
        .prepare("SELECT b.id,b.author,b.title,b.dir FROM audiobooks b JOIN sync_books s ON s.book_id=b.id")
        .map_err(err)?;
    let books: Vec<(i64, String, String, String)> =
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(err)?.flatten().collect();
    let mut book_files = 0;
    for (_, author, title, dir) in books {
        let base = format!("{ab_root}/{}/{}", safe_name(&author, 60), safe_name(&title, 80));
        for f in crate::audiobooks::book_files(Path::new(&dir)) {
            let ext = f.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            if !device_supports(&ext) && ext != "m4b" {
                skipped += 1;
                continue;
            }
            let name = f.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let rel = unique(format!("{base}/{}", safe_name(&name, 120)), &mut taken);
            let size = std::fs::metadata(&f).map(|m| m.len() as i64).unwrap_or(0);
            let mtime = mtime_secs(&f);
            files.insert(rel, Wanted { source: Source::File { path: f.to_string_lossy().to_string(), size, mtime }, kind: "audiobook" });
            book_files += 1;
        }
        if let Some(c) = crate::library::folder_cover(Path::new(&dir)) {
            let ext = c.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_else(|| "jpg".into());
            let size = std::fs::metadata(&c).map(|m| m.len() as i64).unwrap_or(0);
            let rel = unique(format!("{base}/cover.{ext}"), &mut taken);
            files.insert(rel, Wanted { source: Source::File { path: c.to_string_lossy().to_string(), size, mtime: mtime_secs(&c) }, kind: "cover" });
        }
    }
    Ok(Desired { files, skipped_unsupported: skipped, playlists, episodes, book_files })
}

struct Diff {
    copy: Vec<(String, Wanted)>,
    delete: Vec<String>,
    keep: usize,
    copy_bytes: u64,
    delete_bytes: u64,
}

fn diff(card: &Path, manifest: &Manifest, want: &Desired) -> Diff {
    let mut copy = Vec::new();
    let mut keep = 0;
    let mut copy_bytes = 0u64;
    for (rel, w) in &want.files {
        let dest = card.join(rel);
        let same = match (&w.source, manifest.files.get(rel)) {
            (Source::File { path, size, mtime }, Some(m)) => {
                &m.src == path && m.size == *size && m.mtime == *mtime && dest.is_file()
            }
            (Source::Text(t), Some(_)) => std::fs::read_to_string(&dest).map(|s| &s == t).unwrap_or(false),
            _ => false,
        };
        if same {
            keep += 1;
        } else {
            copy_bytes += match &w.source {
                Source::File { size, .. } => *size as u64,
                Source::Text(t) => t.len() as u64,
            };
            copy.push((rel.clone(), w.clone()));
        }
    }
    let mut delete = Vec::new();
    let mut delete_bytes = 0u64;
    for rel in manifest.files.keys() {
        if !want.files.contains_key(rel) {
            delete_bytes += std::fs::metadata(card.join(rel)).map(|m| m.len()).unwrap_or(0);
            delete.push(rel.clone());
        }
    }
    Diff { copy, delete, keep, copy_bytes, delete_bytes }
}

fn card_root(state: &AppState) -> Res<PathBuf> {
    crate::device::detect(state)
        .card
        .map(|c| PathBuf::from(c.root))
        .ok_or_else(|| "Não encontrei o cartão do Echo Mini. Conecte o aparelho em modo Armazenamento (Settings → USB mode → Storage).".into())
}

#[tauri::command]
pub fn plan_sync(state: State<AppState>) -> Res<SyncPlan> {
    let card = crate::device::detect(&state).card;
    let want = desired(&state, card.as_ref().map(|c| Path::new(&c.root)))?;
    let Some(card) = card else {
        return Ok(SyncPlan {
            copy_files: want.files.len(),
            copy_bytes: 0,
            delete_files: 0,
            delete_bytes: 0,
            keep_files: 0,
            playlists: want.playlists,
            episodes: want.episodes,
            book_files: want.book_files,
            skipped_unsupported: want.skipped_unsupported,
            free_bytes: 0,
            fits: false,
            card: None,
            played_from_device: 0,
        });
    };
    let root = PathBuf::from(&card.root);
    let manifest = read_manifest(&root);
    let played = pull_played(&state, &root, &manifest);
    let want = if played > 0 { desired(&state, Some(&root))? } else { want };
    let d = diff(&root, &manifest, &want);
    let available = card.free + d.delete_bytes;
    Ok(SyncPlan {
        copy_files: d.copy.len(),
        copy_bytes: d.copy_bytes,
        delete_files: d.delete.len(),
        delete_bytes: d.delete_bytes,
        keep_files: d.keep,
        playlists: want.playlists,
        episodes: want.episodes,
        book_files: want.book_files,
        skipped_unsupported: want.skipped_unsupported,
        free_bytes: card.free,
        fits: d.copy_bytes + 8 * 1024 * 1024 < available,
        card: Some(card.root),
        played_from_device: played,
    })
}

fn remove_empty_dirs(dir: &Path, stop: &Path) {
    let mut d = dir.to_path_buf();
    while d.starts_with(stop) && d != stop {
        if std::fs::remove_dir(&d).is_err() {
            break;
        }
        match d.parent() {
            Some(p) => d = p.to_path_buf(),
            None => break,
        }
    }
}

#[tauri::command]
pub async fn run_sync<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: State<'_, AppState>) -> Res<SyncResult> {
    if state.syncing.swap(true, Ordering::SeqCst) {
        return Err("Já existe uma sincronização em andamento.".into());
    }
    let result = do_sync(&app, &state).await;
    state.syncing.store(false, Ordering::SeqCst);
    result
}

async fn do_sync<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &AppState) -> Res<SyncResult> {
    let card = card_root(state)?;
    // o Echo grava o .scrobbler.log ao conectar: guarda as reproduções antes de mexer no cartão
    {
        let model = crate::device::detect(state).model.unwrap_or_default();
        crate::profiles::bind_card(state, &card, &model)?;
    }
    let _ = crate::lastfm::import_log(state, &card);
    crate::audiobooks::refresh_progress(state, &card);
    let mut manifest = read_manifest(&card);
    manifest.version = 1;
    pull_played(state, &card, &manifest);
    let want = desired(state, Some(&card))?;
    let d = diff(&card, &manifest, &want);
    let total = d.copy.len() + d.delete.len();
    let emit = |phase: &str, done: usize, current: &str| {
        let _ = app.emit(
            "sync-progress",
            SyncProgress { phase: phase.into(), done, total, current: current.into() },
        );
    };
    let mut errors = Vec::new();
    let mut done = 0;

    let card2 = card.clone();
    let copy = d.copy.clone();
    let delete = d.delete.clone();
    let app2 = app.clone();
    // o trabalho de disco roda fora da thread da interface
    let (copied, deleted, entries, errs) = tauri::async_runtime::spawn_blocking(move || {
        let emit = |phase: &str, done: usize, current: &str| {
            let _ = app2.emit(
                "sync-progress",
                SyncProgress { phase: phase.into(), done, total, current: current.into() },
            );
        };
        let mut errs = Vec::new();
        let mut deleted = Vec::new();
        let mut copied = 0usize;
        let mut entries: Vec<(String, ManifestEntry)> = Vec::new();
        let mut n = 0;
        for rel in &delete {
            n += 1;
            emit("Removendo", n, rel);
            let p = card2.join(rel);
            match std::fs::remove_file(&p) {
                Ok(_) => {
                    deleted.push(rel.clone());
                    if let Some(parent) = p.parent() {
                        remove_empty_dirs(parent, &card2);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => deleted.push(rel.clone()),
                Err(e) => errs.push(format!("{rel}: {e}")),
            }
        }
        for (rel, w) in &copy {
            n += 1;
            emit("Copiando", n, rel);
            let dest = card2.join(rel);
            if let Some(parent) = dest.parent() {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    errs.push(format!("{rel}: {e}"));
                    continue;
                }
            }
            let tmp = dest.with_extension("k7tmp");
            let res = match &w.source {
                Source::File { path, .. } => std::fs::copy(path, &tmp).map(|_| ()),
                Source::Text(t) => std::fs::write(&tmp, t.as_bytes()),
            }
            .and_then(|_| {
                let _ = std::fs::remove_file(&dest);
                std::fs::rename(&tmp, &dest)
            });
            match res {
                Ok(_) => {
                    copied += 1;
                    let entry = match &w.source {
                        Source::File { path, size, mtime } => {
                            ManifestEntry { src: path.clone(), size: *size, mtime: *mtime, kind: w.kind.into() }
                        }
                        Source::Text(t) => ManifestEntry { src: String::new(), size: t.len() as i64, mtime: 0, kind: w.kind.into() },
                    };
                    entries.push((rel.clone(), entry));
                }
                Err(e) => {
                    let _ = std::fs::remove_file(&tmp);
                    let msg = if e.raw_os_error() == Some(28) || e.raw_os_error() == Some(112) {
                        "o cartão ficou sem espaço".to_string()
                    } else {
                        e.to_string()
                    };
                    errs.push(format!("{rel}: {msg}"));
                    if msg.contains("sem espaço") {
                        break;
                    }
                }
            }
        }
        (copied, deleted, entries, errs)
    })
    .await
    .map_err(err)?;
    done += copied + deleted.len();
    errors.extend(errs);
    for rel in &deleted {
        manifest.files.remove(rel);
    }
    for (rel, e) in entries {
        manifest.files.insert(rel, e);
    }
    write_manifest(&card, &manifest)?;

    // monta a biblioteca do EchoPod no PC, para o player já ligar pronto
    emit("Gerando a biblioteca do EchoPod", done, "echo-sync");
    let (echo_sync, echo_sync_ok) = run_echo_sync(app, state, &card).await;
    // atualiza o retrato do aparelho (seção "No aparelho" e marcas na biblioteca)
    emit("Lendo o que ficou no aparelho", total, "");
    let internal = crate::device::detect(state).internal.map(|i| PathBuf::from(i.root));
    let (app3, db3, card3) = (app.clone(), state.db.clone(), card.clone());
    let _ = tauri::async_runtime::spawn_blocking(move || {
        crate::device_scan::scan_blocking(&app3, &db3, &card3, internal.as_deref())
    })
    .await;
    {
        let push = {
            let conn = state.db.lock().unwrap();
            crate::db::get_setting(&conn, "favorites_to_echo").as_deref() != Some("0")
        };
        crate::favorites::merge_with_card(state, &card, push);
    }
        let (auto, connected) = {
        let conn = state.db.lock().unwrap();
        (
            crate::db::get_setting(&conn, "lastfm_auto").as_deref() != Some("0"),
            crate::db::get_setting(&conn, "lastfm_session").map(|v| !v.is_empty()).unwrap_or(false),
        )
    };
    {
        if auto && connected {
            emit("Enviando scrobbles ao Last.fm", total, "");
            crate::lastfm::submit(state).await;
        }
    }
    emit("Pronto", total, "");
    Ok(SyncResult { copied, deleted: deleted.len(), errors, echo_sync, echo_sync_ok })
}

async fn run_echo_sync<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &AppState, card: &Path) -> (String, bool) {
    let info = crate::device::detect(state);
    let mut args = vec![card.to_string_lossy().to_string(), "--yes".into()];
    if let Some(i) = info.internal {
        args.push("--internal".into());
        args.push(i.root);
    }
    let cmd = match app.shell().sidecar("echo-sync") {
        Ok(c) => c.args(args),
        Err(e) => return (format!("echo-sync não está disponível ({e}). O Echo vai reindexar sozinho ao ser desconectado."), false),
    };
    match cmd.output().await {
        Ok(out) => {
            let mut text = String::from_utf8_lossy(&out.stdout).to_string();
            let errtext = String::from_utf8_lossy(&out.stderr);
            if !errtext.trim().is_empty() {
                text.push('\n');
                text.push_str(&errtext);
            }
            (text.trim().to_string(), out.status.success())
        }
        Err(e) => (format!("Não consegui rodar o echo-sync ({e}). O Echo vai reindexar sozinho ao ser desconectado."), false),
    }
}

/// Lista o que o K7 gerencia no cartão (para a tela do aparelho).
#[derive(Serialize)]
pub struct DeviceContent {
    pub music: usize,
    pub podcasts: usize,
    pub playlists: usize,
    pub bytes: u64,
}

#[tauri::command]
pub fn device_content(state: State<AppState>) -> Res<DeviceContent> {
    let card = card_root(&state)?;
    let m = read_manifest(&card);
    let mut c = DeviceContent { music: 0, podcasts: 0, playlists: 0, bytes: 0 };
    for e in m.files.values() {
        c.bytes += e.size.max(0) as u64;
        match e.kind.as_str() {
            "music" => c.music += 1,
            "podcast" | "audiobook" => c.podcasts += 1,
            "playlist" => c.playlists += 1,
            _ => {}
        }
    }
    Ok(c)
}
