//! Audiolivros: pasta do computador organizada em Autor/Livro, sincronizada para
//! Audiobook(s)/Autor/Livro no cartão — a estante Audiobooks do EchoPod.
use crate::util::*;
use crate::AppState;
use lofty::file::{AudioFile, TaggedFileExt};
use rusqlite::params;
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::{Emitter, State};

const BOOK_EXTS: &[&str] = &["mp3", "m4b", "m4a", "flac", "opus", "wav", "ogg", "aac"];

fn is_book_audio(p: &Path) -> bool {
    p.is_file()
        && p.extension()
            .map(|e| BOOK_EXTS.contains(&e.to_string_lossy().to_lowercase().as_str()))
            .unwrap_or(false)
}

/// Arquivos do livro em ordem de nome (os capítulos tocam nessa ordem no Echo).
/// `path` pode ser a pasta do livro ou um arquivo único (.m4b, .mp3).
pub fn book_files(path: &Path) -> Vec<PathBuf> {
    if path.is_file() {
        return vec![path.to_path_buf()];
    }
    let mut v: Vec<PathBuf> = walkdir::WalkDir::new(path)
        .max_depth(2)
        .into_iter()
        .flatten()
        .map(|e| e.path().to_path_buf())
        .filter(|p| is_book_audio(p))
        .collect();
    v.sort_by_key(|p| p.strip_prefix(path).unwrap_or(p).to_string_lossy().to_lowercase());
    v
}

/// Nome da pasta de audiolivros que já existe no cartão (Audiobook ou Audiobooks, qualquer caixa).
pub fn card_folder(card: &Path) -> Option<String> {
    std::fs::read_dir(card).ok()?.flatten().find_map(|e| {
        let n = e.file_name().to_string_lossy().to_string();
        let l = n.to_lowercase();
        (e.path().is_dir() && (l == "audiobook" || l == "audiobooks")).then_some(n)
    })
}

#[tauri::command]
pub fn get_audiobook_folder(state: State<AppState>) -> Option<String> {
    let conn = state.db.lock().unwrap();
    crate::db::get_setting(&conn, "audiobook_folder")
}

#[tauri::command]
pub fn set_audiobook_folder(state: State<AppState>, folder: String) -> Res<()> {
    let conn = state.db.lock().unwrap();
    crate::db::set_setting(&conn, "audiobook_folder", &folder).map_err(err)
}

struct Found {
    author: String,
    title: String,
    path: PathBuf,
}

fn tag_author(p: &Path) -> Option<String> {
    let t = crate::library::read_tags(p);
    Some(t.album_artist).filter(|a| a != "Artista desconhecido")
}

fn discover(root: &Path) -> Vec<Found> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(root) else { return out };
    let mut top: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    top.sort();
    for p in top {
        let name = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        if name.starts_with('.') {
            continue;
        }
        if is_book_audio(&p) {
            // livro de um arquivo só, sem pasta de autor
            let title = p.file_stem().unwrap().to_string_lossy().to_string();
            out.push(Found { author: tag_author(&p).unwrap_or_else(|| "Autor desconhecido".into()), title, path: p });
            continue;
        }
        if !p.is_dir() {
            continue;
        }
        let Ok(rd2) = std::fs::read_dir(&p) else { continue };
        let mut kids: Vec<PathBuf> = rd2.flatten().map(|e| e.path()).collect();
        kids.sort();
        let sub_books: Vec<&PathBuf> = kids
            .iter()
            .filter(|k| !k.file_name().unwrap().to_string_lossy().starts_with('.'))
            .filter(|k| (k.is_dir() && !book_files(k).is_empty()) || (is_book_audio(k) && k.extension().map(|e| e == "m4b").unwrap_or(false)))
            .collect();
        let loose_audio = kids.iter().any(|k| is_book_audio(k));
        if !sub_books.is_empty() {
            // Autor/Livro
            for b in sub_books {
                let title = if b.is_dir() {
                    b.file_name().unwrap().to_string_lossy().to_string()
                } else {
                    b.file_stem().unwrap().to_string_lossy().to_string()
                };
                out.push(Found { author: name.clone(), title, path: b.clone() });
            }
            // arquivos soltos na pasta do autor que não são .m4b: um livro com o nome do autor
            let loose: Vec<&PathBuf> = kids.iter().filter(|k| is_book_audio(k) && k.extension().map(|e| e != "m4b").unwrap_or(true)).collect();
            if !loose.is_empty() {
                let first = loose[0].clone();
                out.push(Found { author: tag_author(&first).unwrap_or_else(|| name.clone()), title: name.clone(), path: p.clone() });
            }
        } else if loose_audio {
            // pasta de livro direto na raiz (sem autor)
            let first = kids.iter().find(|k| is_book_audio(k)).unwrap().clone();
            out.push(Found { author: tag_author(&first).unwrap_or_else(|| "Autor desconhecido".into()), title: name, path: p });
        }
    }
    out
}

#[derive(Serialize, Clone)]
struct Progress {
    done: usize,
    total: usize,
}

#[tauri::command]
pub async fn scan_audiobooks<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: State<'_, AppState>) -> Res<usize> {
    let root = {
        let conn = state.db.lock().unwrap();
        crate::db::get_setting(&conn, "audiobook_folder")
    }
    .ok_or("Escolha primeiro a pasta dos audiolivros no computador.")?;
    let db = state.db.clone();
    let covers = state.data_dir.join("covers");
    let _ = std::fs::create_dir_all(&covers);
    tauri::async_runtime::spawn_blocking(move || -> Res<usize> {
        let found = discover(Path::new(&root));
        let total = found.len();
        let mut keep = Vec::new();
        for (i, b) in found.iter().enumerate() {
            let _ = app.emit("audiobook-scan-progress", Progress { done: i, total });
            let files = book_files(&b.path);
            if files.is_empty() {
                continue;
            }
            let mut size = 0i64;
            let mut dur = 0i64;
            for f in &files {
                size += std::fs::metadata(f).map(|m| m.len() as i64).unwrap_or(0);
                dur += lofty::read_from_path(f).map(|t| t.properties().duration().as_millis() as i64).unwrap_or(0);
            }
            let dir_s = b.path.to_string_lossy().to_string();
            let cover_out = covers.join(format!("ab-{:08x}.jpg", fnv1a(dir_s.as_bytes())));
            let cover_src = if b.path.is_dir() { crate::library::folder_cover(&b.path) } else { None };
            let pic = cover_src.and_then(|c| std::fs::read(c).ok()).or_else(|| {
                lofty::read_from_path(&files[0])
                    .ok()
                    .and_then(|f| f.tags().iter().flat_map(|t| t.pictures()).next().map(|p| p.data().to_vec()))
            });
            let cover = pic.filter(|p| crate::library::write_thumb(p, &cover_out)).map(|_| cover_out.to_string_lossy().to_string());
            let conn = db.lock().unwrap();
            conn.execute(
                "INSERT INTO audiobooks(dir,author,title,files,size,duration_ms,cover) VALUES(?1,?2,?3,?4,?5,?6,?7)
                 ON CONFLICT(dir) DO UPDATE SET author=excluded.author,title=excluded.title,files=excluded.files,
                   size=excluded.size,duration_ms=excluded.duration_ms,cover=excluded.cover",
                params![dir_s, b.author, b.title, files.len() as i64, size, dur, cover],
            )
            .map_err(err)?;
            keep.push(dir_s);
        }
        let conn = db.lock().unwrap();
        let all: Vec<(i64, String)> = {
            let mut st = conn.prepare("SELECT id,dir FROM audiobooks").map_err(err)?;
            let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(err)?.flatten().collect();
            v
        };
        for (id, dir) in all {
            if !keep.contains(&dir) {
                conn.execute("DELETE FROM audiobooks WHERE id=?1", params![id]).map_err(err)?;
            }
        }
        let _ = app.emit("audiobook-scan-progress", Progress { done: total, total });
        Ok(keep.len())
    })
    .await
    .map_err(err)?
}

#[derive(Serialize)]
pub struct Book {
    pub id: i64,
    pub author: String,
    pub title: String,
    pub dir: String,
    pub files: i64,
    pub size: i64,
    pub duration_ms: i64,
    pub cover: Option<String>,
    pub selected: bool,
    pub on_device: bool,
    /// capítulo atual no Echo (0 = primeiro), -1 = ainda não começou
    pub progress_chapter: i64,
    pub progress_finished: bool,
    pub progress_ms: i64,
    pub progress_at: i64,
}

#[tauri::command]
pub fn list_audiobooks(state: State<AppState>) -> Res<Vec<Book>> {
    let conn = state.db.lock().unwrap();
    let mut st = conn
        .prepare(
            "SELECT b.id,b.author,b.title,b.dir,b.files,b.size,b.duration_ms,b.cover,
                    (SELECT 1 FROM sync_books s WHERE s.book_id=b.id),
                    EXISTS(SELECT 1 FROM device_tracks d WHERE d.kind='audiobook' AND d.rel LIKE '%/' || b.author || '/' || b.title || '/%'),
                    b.progress_chapter, b.progress_finished, b.progress_ms, b.progress_at
             FROM audiobooks b ORDER BY lower(b.author), lower(b.title)",
        )
        .map_err(err)?;
    let v = st
        .query_map([], |r| {
            Ok(Book {
                id: r.get(0)?,
                author: r.get(1)?,
                title: r.get(2)?,
                dir: r.get(3)?,
                files: r.get(4)?,
                size: r.get(5)?,
                duration_ms: r.get(6)?,
                cover: r.get(7)?,
                selected: r.get::<_, Option<i64>>(8)?.is_some(),
                on_device: r.get::<_, i64>(9)? != 0,
                progress_chapter: r.get(10)?,
                progress_finished: r.get::<_, i64>(11)? != 0,
                progress_ms: r.get(12)?,
                progress_at: r.get(13)?,
            })
        })
        .map_err(err)?
        .flatten()
        .collect();
    Ok(v)
}

#[tauri::command]
pub fn set_sync_book(state: State<AppState>, id: i64, on: bool) -> Res<()> {
    let conn = state.db.lock().unwrap();
    if on {
        conn.execute("INSERT OR IGNORE INTO sync_books(book_id) VALUES(?1)", params![id])
    } else {
        conn.execute("DELETE FROM sync_books WHERE book_id=?1", params![id])
    }
    .map_err(err)?;
    Ok(())
}

#[derive(Serialize)]
pub struct Chapter {
    pub path: String,
    pub title: String,
    pub duration_ms: i64,
}

#[tauri::command]
pub fn book_chapters(state: State<AppState>, id: i64) -> Res<Vec<Chapter>> {
    let dir: String = {
        let conn = state.db.lock().unwrap();
        conn.query_row("SELECT dir FROM audiobooks WHERE id=?1", params![id], |r| r.get(0)).map_err(err)?
    };
    Ok(book_files(Path::new(&dir))
        .into_iter()
        .map(|f| {
            let t = crate::library::read_tags(&f);
            Chapter { path: f.to_string_lossy().to_string(), title: t.title, duration_ms: t.duration_ms }
        })
        .collect())
}

// ---------- progresso lido do Echo (bookmarks.bin) ----------

/// Lê os marcadores do EchoPod e guarda, para cada livro, o capítulo atual e se terminou.
pub fn refresh_progress(state: &AppState, card: &Path) -> usize {
    use unicode_normalization::UnicodeNormalization;
    let marks = crate::sync::read_bookmarks(card);
    if marks.is_empty() {
        return 0;
    }
    let ab = card_folder(card).unwrap_or_else(|| "Audiobook".into());
    let books: Vec<(i64, String, String)> = {
        let conn = state.db.lock().unwrap();
        let mut st = match conn.prepare("SELECT id,author,title FROM audiobooks") { Ok(s) => s, Err(_) => return 0 };
        let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map(|r| r.flatten().collect()).unwrap_or_default();
        v
    };
    let conn = state.db.lock().unwrap();
    let mut n = 0;
    for (id, author, title) in books {
        let mut keys = Vec::new();
        for rel in [
            format!("{ab}/{}/{}", safe_name(&author, 60), safe_name(&title, 80)),
            format!("{ab}/{author}/{title}"),
        ] {
            keys.push(fnv1a(rel.nfc().collect::<String>().as_bytes()));
            keys.push(fnv1a(rel.nfd().collect::<String>().as_bytes()));
        }
        if let Some(m) = marks.iter().find(|m| keys.contains(&m.key)) {
            let _ = conn.execute(
                "UPDATE audiobooks SET progress_chapter=?2, progress_finished=?3, progress_ms=?4, progress_at=?5 WHERE id=?1",
                params![id, m.chapter as i64, m.finished as i64, m.position_ms as i64, now()],
            );
            n += 1;
        }
    }
    n
}

#[tauri::command]
pub fn audiobook_progress(state: State<AppState>) -> Res<usize> {
    let card = crate::device::detect(&state).card.ok_or("Conecte o Echo Mini.")?;
    Ok(refresh_progress(&state, Path::new(&card.root)))
}
