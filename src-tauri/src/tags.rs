//! "Informações": dados técnicos do arquivo e edição das tags (ID3, Vorbis, MP4…).
use crate::library::{album_key, read_tags};
use crate::util::*;
use crate::AppState;
use lofty::config::WriteOptions;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::tag::{Accessor, ItemKey, Tag, TagExt};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tauri::State;

#[derive(Serialize, Default)]
pub struct FileInfo {
    pub id: Option<i64>,
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album_artist: String,
    pub album: String,
    pub genre: String,
    pub year: i64,
    pub disc: i64,
    pub number: i64,
    pub duration_ms: i64,
    pub size: u64,
    pub modified: i64,
    pub file_type: String,
    pub bitrate_kbps: Option<u32>,
    pub sample_rate: Option<u32>,
    pub bit_depth: Option<u8>,
    pub channels: Option<u8>,
    pub tag_types: Vec<String>,
    pub cover: Option<String>,
    pub device_ok: bool,
    pub on_device: Option<String>,
    pub replaygain: Option<String>,
}

fn file_info_of(path: &Path) -> Res<FileInfo> {
    if !path.is_file() {
        return Err("O arquivo não foi encontrado. Ele foi movido ou apagado?".into());
    }
    let p = read_tags(path);
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut info = FileInfo {
        path: path.to_string_lossy().to_string(),
        title: p.title,
        artist: p.artist,
        album_artist: p.album_artist,
        album: p.album,
        genre: p.genre,
        year: p.year,
        disc: p.disc,
        number: p.number,
        duration_ms: p.duration_ms,
        size: std::fs::metadata(path).map(|m| m.len()).unwrap_or(0),
        modified: mtime_secs(path),
        device_ok: device_supports(&ext),
        file_type: ext.to_uppercase(),
        ..Default::default()
    };
    if let Ok(f) = lofty::read_from_path(path) {
        let pr = f.properties();
        info.bitrate_kbps = pr.audio_bitrate().or(pr.overall_bitrate());
        info.sample_rate = pr.sample_rate();
        info.bit_depth = pr.bit_depth();
        info.channels = pr.channels();
        info.file_type = match format!("{:?}", f.file_type()).to_uppercase().as_str() {
            "MPEG" => "MP3".into(),
            "MP4" => format!("{} (MP4)", ext.to_uppercase()),
            other => other.to_string(),
        };
        info.tag_types = f.tags().iter().map(|t| format!("{:?}", t.tag_type())).collect();
        if let Some(pic) = f.tags().iter().flat_map(|t| t.pictures()).next() {
            let dims = image::ImageReader::new(std::io::Cursor::new(pic.data()))
                .with_guessed_format()
                .ok()
                .and_then(|r| r.into_dimensions().ok());
            info.cover = Some(match dims {
                Some((w, h)) => format!("embutida, {w}×{h}, {} KB", pic.data().len() / 1024),
                None => format!("embutida, {} KB", pic.data().len() / 1024),
            });
        }
    }
    info.replaygain = crate::replaygain::read_rg(path);
    if info.cover.is_none() {
        if let Some(c) = path.parent().and_then(crate::library::folder_cover) {
            info.cover = Some(format!("na pasta: {}", c.file_name().unwrap().to_string_lossy()));
        }
    }
    Ok(info)
}

#[tauri::command]
pub fn track_info(state: State<AppState>, id: i64) -> Res<FileInfo> {
    let conn = state.db.lock().unwrap();
    let path: String = conn
        .query_row("SELECT path FROM tracks WHERE id=?1", params![id], |r| r.get(0))
        .map_err(err)?;
    let on_device: Option<String> = conn
        .query_row("SELECT rel FROM device_tracks WHERE track_id=?1 LIMIT 1", params![id], |r| r.get(0))
        .optional()
        .map_err(err)?;
    drop(conn);
    let mut info = file_info_of(Path::new(&path))?;
    info.id = Some(id);
    info.on_device = on_device;
    Ok(info)
}

/// Informações de qualquer arquivo (usado para as músicas que estão só no aparelho).
#[tauri::command]
pub fn file_info(path: String) -> Res<FileInfo> {
    file_info_of(Path::new(&path))
}

/// Campos a gravar. `None` = não mexer (edição em lote); texto vazio = apagar o campo.
#[derive(Deserialize, Default)]
pub struct TagEdit {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub year: Option<String>,
    pub number: Option<String>,
    pub disc: Option<String>,
}

pub(crate) fn write_tags(path: &Path, e: &TagEdit) -> Res<()> {
    let mut f = lofty::read_from_path(path).map_err(|x| format!("Não consegui abrir o arquivo: {x}"))?;
    if f.primary_tag().is_none() {
        let tt = f.primary_tag_type();
        f.insert_tag(Tag::new(tt));
    }
    let tag = f.primary_tag_mut().unwrap();
    let set = |tag: &mut Tag, key: ItemKey, v: &Option<String>| {
        if let Some(v) = v {
            let v = v.trim();
            if v.is_empty() {
                tag.remove_key(&key);
            } else {
                tag.insert_text(key, v.to_string());
            }
        }
    };
    set(tag, ItemKey::TrackTitle, &e.title);
    set(tag, ItemKey::TrackArtist, &e.artist);
    set(tag, ItemKey::AlbumArtist, &e.album_artist);
    set(tag, ItemKey::AlbumTitle, &e.album);
    set(tag, ItemKey::Genre, &e.genre);
    if let Some(y) = &e.year {
        tag.remove_key(&ItemKey::Year);
        set(tag, ItemKey::RecordingDate, &Some(y.clone()));
    }
    let num = |v: &Option<String>| v.as_ref().map(|s| s.trim().parse::<u32>().ok());
    match num(&e.number) {
        Some(Some(n)) if n > 0 => tag.set_track(n),
        Some(_) => tag.remove_track(),
        None => {}
    }
    match num(&e.disc) {
        Some(Some(n)) if n > 0 => tag.set_disk(n),
        Some(_) => tag.remove_disk(),
        None => {}
    }
    tag.save_to_path(path, WriteOptions::default())
        .map_err(|x| format!("Não consegui gravar as tags: {x}"))
}

#[tauri::command]
pub fn save_tags(state: State<AppState>, ids: Vec<i64>, edit: TagEdit) -> Res<usize> {
    let mut done = 0;
    let mut errors = Vec::new();
    for id in ids {
        let (path, old_key): (String, String) = {
            let conn = state.db.lock().unwrap();
            conn.query_row("SELECT path,album_key FROM tracks WHERE id=?1", params![id], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(err)?
        };
        let p = Path::new(&path);
        if let Err(e) = write_tags(p, &edit) {
            errors.push(format!("{}: {e}", p.file_name().unwrap_or_default().to_string_lossy()));
            continue;
        }
        // relê o arquivo e atualiza a biblioteca
        let t = read_tags(p);
        let key = album_key(&t.album_artist, &t.album);
        let conn = state.db.lock().unwrap();
        conn.execute(
            "UPDATE tracks SET title=?2,artist=?3,album_artist=?4,album=?5,album_key=?6,genre=?7,year=?8,disc=?9,number=?10,
               size=?11,mtime=?12 WHERE id=?1",
            params![id, t.title, t.artist, t.album_artist, t.album, key, t.genre, t.year, t.disc, t.number,
                    std::fs::metadata(p).map(|m| m.len() as i64).unwrap_or(0), mtime_secs(p)],
        )
        .map_err(err)?;
        if key != old_key {
            conn.execute(
                "INSERT OR IGNORE INTO albums(album_key,cover) SELECT ?1,cover FROM albums WHERE album_key=?2",
                params![key, old_key],
            )
            .map_err(err)?;
            let sel: bool = conn
                .query_row("SELECT 1 FROM sync_albums WHERE album_key=?1", params![old_key], |_| Ok(()))
                .optional()
                .map_err(err)?
                .is_some();
            if sel {
                conn.execute("INSERT OR IGNORE INTO sync_albums(album_key) VALUES(?1)", params![key]).map_err(err)?;
            }
        }
        done += 1;
    }
    if !errors.is_empty() {
        return Err(format!("{} arquivo(s) gravado(s). Problemas: {}", done, errors.join("; ")));
    }
    Ok(done)
}

// ---------- letras ----------

#[derive(Serialize)]
pub struct Lyrics {
    pub text: String,
    pub synced: bool,
    /// "lrc", "embedded" ou "" (sem letra)
    pub source: String,
    pub has_lrc: bool,
    pub has_embedded: bool,
}

pub fn is_synced(text: &str) -> bool {
    text.lines().filter(|l| {
        let l = l.trim_start();
        l.len() > 7 && l.starts_with('[') && l[1..3].chars().all(|c| c.is_ascii_digit()) && &l[3..4] == ":"
    }).count() >= 2
}

pub fn embedded_lyrics(path: &Path) -> Option<String> {
    let f = lofty::read_from_path(path).ok()?;
    f.tags()
        .iter()
        .find_map(|t| t.get_string(&ItemKey::Lyrics).map(|s| s.to_string()))
        .filter(|s| !s.trim().is_empty())
}

fn read_text(p: &Path) -> Option<String> {
    let b = std::fs::read(p).ok()?;
    let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&b);
    Some(String::from_utf8_lossy(b).to_string())
}

#[tauri::command]
pub fn get_lyrics(path: String) -> Res<Lyrics> {
    let p = Path::new(&path);
    let lrc = crate::library::lrc_path(p).and_then(|l| read_text(&l)).filter(|t| !t.trim().is_empty());
    let emb = embedded_lyrics(p);
    let (text, source) = match (&lrc, &emb) {
        (Some(t), _) => (t.clone(), "lrc"),
        (None, Some(t)) => (t.clone(), "embedded"),
        _ => (String::new(), ""),
    };
    Ok(Lyrics { synced: is_synced(&text), text, source: source.into(), has_lrc: lrc.is_some(), has_embedded: emb.is_some() })
}

fn update_lyrics_flag(state: &AppState, id: i64, path: &Path) -> Res<()> {
    let flag = if embedded_lyrics(path).is_some() { 1 } else { 0 } | if crate::library::lrc_path(path).is_some() { 2 } else { 0 };
    let conn = state.db.lock().unwrap();
    conn.execute(
        "UPDATE tracks SET lyrics=?2, size=?3, mtime=?4 WHERE id=?1",
        params![id, flag, std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0), mtime_secs(path)],
    )
    .map_err(err)?;
    Ok(())
}

fn track_path(state: &AppState, id: i64) -> Res<String> {
    let conn = state.db.lock().unwrap();
    conn.query_row("SELECT path FROM tracks WHERE id=?1", params![id], |r| r.get(0)).map_err(err)
}

/// Grava a letra: "lrc" (arquivo ao lado, o que o EchoPod lê), "embedded" (dentro do arquivo) ou "both".
/// Texto vazio apaga a letra no(s) destino(s) escolhido(s).
#[tauri::command]
pub fn save_lyrics(state: State<AppState>, id: i64, text: String, target: String) -> Res<()> {
    let path = track_path(&state, id)?;
    let p = Path::new(&path);
    let text = text.replace("\r\n", "\n");
    let empty = text.trim().is_empty();
    if target == "lrc" || target == "both" {
        let lrc = crate::library::lrc_path(p).unwrap_or_else(|| p.with_extension("lrc"));
        if empty {
            let _ = std::fs::remove_file(&lrc);
        } else {
            std::fs::write(&lrc, text.as_bytes()).map_err(|e| format!("Não consegui gravar o .lrc: {e}"))?;
        }
    }
    if target == "embedded" || target == "both" {
        let mut f = lofty::read_from_path(p).map_err(err)?;
        if f.primary_tag().is_none() {
            let tt = f.primary_tag_type();
            f.insert_tag(Tag::new(tt));
        }
        let tag = f.primary_tag_mut().unwrap();
        if empty {
            tag.remove_key(&ItemKey::Lyrics);
        } else {
            tag.insert_text(ItemKey::Lyrics, text.clone());
        }
        tag.save_to_path(p, WriteOptions::default()).map_err(|e| format!("Não consegui gravar a letra no arquivo: {e}"))?;
    }
    update_lyrics_flag(&state, id, p)
}

// ---------- capa ----------

/// Capa do arquivo (embutida ou da pasta) como data URL, para mostrar na janela de informações.
#[tauri::command]
pub fn cover_data(path: String) -> Option<String> {
    use base64::Engine;
    let p = Path::new(&path);
    let bytes = lofty::read_from_path(p)
        .ok()
        .and_then(|f| f.tags().iter().flat_map(|t| t.pictures()).next().map(|pic| pic.data().to_vec()))
        .or_else(|| p.parent().and_then(crate::library::folder_cover).and_then(|c| std::fs::read(c).ok()))?;
    let img = image::load_from_memory(&bytes).ok()?.thumbnail(600, 600).to_rgb8();
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Jpeg).ok()?;
    Some(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(out.into_inner())))
}

/// Grava a imagem escolhida como capa (frente) nas músicas. A imagem vira JPEG de até 1000 px,
/// tamanho que o EchoPod e o echo-sync tratam bem.
#[tauri::command]
pub fn set_cover(state: State<AppState>, ids: Vec<i64>, image_path: Option<String>) -> Res<usize> {
    use lofty::picture::{MimeType, Picture, PictureType};
    let jpeg = match &image_path {
        Some(ip) => {
            let img = image::open(ip).map_err(|e| format!("Não consegui abrir a imagem: {e}"))?;
            let img = if img.width() > 1000 || img.height() > 1000 { img.thumbnail(1000, 1000) } else { img };
            let mut out = std::io::Cursor::new(Vec::new());
            img.to_rgb8().write_to(&mut out, image::ImageFormat::Jpeg).map_err(err)?;
            Some(out.into_inner())
        }
        None => None,
    };
    let mut done = 0;
    let mut keys = std::collections::HashSet::new();
    for id in &ids {
        let path = track_path(&state, *id)?;
        let p = Path::new(&path);
        let mut f = lofty::read_from_path(p).map_err(err)?;
        if f.primary_tag().is_none() {
            let tt = f.primary_tag_type();
            f.insert_tag(Tag::new(tt));
        }
        let tag = f.primary_tag_mut().unwrap();
        tag.remove_picture_type(PictureType::CoverFront);
        tag.remove_picture_type(PictureType::Other);
        if let Some(j) = &jpeg {
            tag.push_picture(Picture::new_unchecked(PictureType::CoverFront, Some(MimeType::Jpeg), None, j.clone()));
        }
        tag.save_to_path(p, WriteOptions::default()).map_err(|e| format!("Não consegui gravar a capa: {e}"))?;
        let conn = state.db.lock().unwrap();
        conn.execute(
            "UPDATE tracks SET size=?2, mtime=?3 WHERE id=?1",
            params![id, std::fs::metadata(p).map(|m| m.len() as i64).unwrap_or(0), mtime_secs(p)],
        )
        .map_err(err)?;
        let key: String = conn.query_row("SELECT album_key FROM tracks WHERE id=?1", params![id], |r| r.get(0)).map_err(err)?;
        keys.insert(key);
        done += 1;
    }
    // atualiza a miniatura dos álbuns
    if let Some(j) = &jpeg {
        let covers = state.data_dir.join("covers");
        let _ = std::fs::create_dir_all(&covers);
        for key in keys {
            let out = covers.join(format!("{:08x}-{}.jpg", fnv1a(key.as_bytes()), now()));
            if crate::library::write_thumb(j, &out) {
                let conn = state.db.lock().unwrap();
                conn.execute(
                    "INSERT INTO albums(album_key,cover) VALUES(?1,?2) ON CONFLICT(album_key) DO UPDATE SET cover=excluded.cover",
                    params![key, out.to_string_lossy()],
                )
                .map_err(err)?;
            }
        }
    }
    Ok(done)
}


// ---------- edição por caminho (podcasts e audiolivros, que não estão na biblioteca de músicas) ----------

fn jpeg_cover(image_path: &str) -> Res<Vec<u8>> {
    let img = image::open(image_path).map_err(|e| format!("Não consegui abrir a imagem: {e}"))?;
    let img = if img.width() > 1000 || img.height() > 1000 { img.thumbnail(1000, 1000) } else { img };
    let mut out = std::io::Cursor::new(Vec::new());
    img.to_rgb8().write_to(&mut out, image::ImageFormat::Jpeg).map_err(err)?;
    Ok(out.into_inner())
}

fn apply_cover(path: &Path, jpeg: Option<&Vec<u8>>) -> Res<()> {
    use lofty::picture::{MimeType, Picture, PictureType};
    let mut f = lofty::read_from_path(path).map_err(err)?;
    if f.primary_tag().is_none() {
        let tt = f.primary_tag_type();
        f.insert_tag(Tag::new(tt));
    }
    let tag = f.primary_tag_mut().unwrap();
    tag.remove_picture_type(PictureType::CoverFront);
    tag.remove_picture_type(PictureType::Other);
    if let Some(j) = jpeg {
        tag.push_picture(Picture::new_unchecked(PictureType::CoverFront, Some(MimeType::Jpeg), None, j.clone()));
    }
    tag.save_to_path(path, WriteOptions::default()).map_err(|e| format!("Não consegui gravar a capa: {e}"))
}

#[tauri::command]
pub fn save_tags_files(paths: Vec<String>, edit: TagEdit) -> Res<usize> {
    let mut done = 0;
    let mut errors = Vec::new();
    for p in &paths {
        match write_tags(Path::new(p), &edit) {
            Ok(_) => done += 1,
            Err(e) => errors.push(format!("{}: {e}", Path::new(p).file_name().unwrap_or_default().to_string_lossy())),
        }
    }
    if errors.is_empty() { Ok(done) } else { Err(format!("{done} gravado(s). Problemas: {}", errors.join("; "))) }
}

#[tauri::command]
pub fn set_cover_files(paths: Vec<String>, image_path: Option<String>) -> Res<usize> {
    let jpeg = match &image_path { Some(ip) => Some(jpeg_cover(ip)?), None => None };
    for p in &paths {
        apply_cover(Path::new(p), jpeg.as_ref())?;
    }
    Ok(paths.len())
}

/// Grava a letra como .lrc ao lado da música (usado pela busca no LRCLIB).
pub fn write_lrc(state: &AppState, id: i64, text: &str) -> Res<()> {
    let path = track_path(state, id)?;
    let p = Path::new(&path);
    let lrc = crate::library::lrc_path(p).unwrap_or_else(|| p.with_extension("lrc"));
    std::fs::write(&lrc, text.replace("\r\n", "\n").as_bytes()).map_err(|e| format!("Não consegui gravar o .lrc: {e}"))?;
    update_lyrics_flag(state, id, p)
}
