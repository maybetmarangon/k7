//! Backup e restauração do que é seu no Echo: ajustes, retomada, favoritos, marcadores,
//! histórico (/.echo), temas, playlists e o controle do K7. A biblioteca e as capas do
//! EchoPod não entram: o player (ou o echo-sync) as refaz.
use crate::util::*;
use crate::AppState;
use serde::Serialize;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use tauri::State;

pub const ECHO_FILES: &[&str] = &["settings.bin", "resume.bin", "favorites.bin", "bookmarks.bin", "history.bin", "history-exported.txt"];

#[derive(Serialize)]
pub struct BackupInfo {
    pub name: String,
    pub size: u64,
    pub created: i64,
    pub files: usize,
}

fn dir(state: &AppState) -> PathBuf {
    state.data_dir.join("backups")
}

fn card(state: &AppState) -> Res<PathBuf> {
    crate::device::detect(state).card.map(|c| PathBuf::from(c.root)).ok_or("Conecte o Echo Mini.".into())
}

/// Lista dos arquivos que entram no backup: (caminho no cartão, caminho absoluto).
pub fn collect(card: &Path) -> Vec<(String, PathBuf)> {
    let mut v = Vec::new();
    for f in ECHO_FILES {
        let p = card.join(".echo").join(f);
        if p.is_file() {
            v.push((format!(".echo/{f}"), p));
        }
    }
    for (sub, exts) in [("Themes", &["echotheme"][..]), ("Playlists", &["m3u", "m3u8"][..]), (".k7", &["json"][..])] {
        if let Ok(rd) = std::fs::read_dir(card.join(sub)) {
            for e in rd.flatten() {
                let p = e.path();
                let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
                if p.is_file() && exts.contains(&ext.as_str()) {
                    v.push((format!("{sub}/{}", p.file_name().unwrap().to_string_lossy()), p));
                }
            }
        }
    }
    v
}

#[tauri::command]
pub fn backup_device(state: State<AppState>) -> Res<BackupInfo> {
    let card = card(&state)?;
    let files = collect(&card);
    if files.is_empty() {
        return Err("Não há nada para guardar nesse cartão ainda.".into());
    }
    let d = dir(&state);
    std::fs::create_dir_all(&d).map_err(err)?;
    let stamp = chrono::Local::now().format("%Y-%m-%d_%H%M%S").to_string();
    let mut name = format!("echo-{stamp}.zip");
    let mut i = 2;
    while d.join(&name).exists() {
        name = format!("echo-{stamp}-{i}.zip");
        i += 1;
    }
    let path = d.join(&name);
    let f = std::fs::File::create(&path).map_err(err)?;
    let mut z = zip::ZipWriter::new(f);
    let opt = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (rel, abs) in &files {
        z.start_file(rel.as_str(), opt).map_err(err)?;
        z.write_all(&std::fs::read(abs).map_err(err)?).map_err(err)?;
    }
    z.finish().map_err(err)?;
    Ok(BackupInfo { name, size: std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0), created: now(), files: files.len() })
}

#[tauri::command]
pub fn list_backups(state: State<AppState>) -> Res<Vec<BackupInfo>> {
    let mut v = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir(&state)) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().map(|x| x == "zip").unwrap_or(false) {
                let files = std::fs::File::open(&p).ok().and_then(|f| zip::ZipArchive::new(f).ok()).map(|z| z.len()).unwrap_or(0);
                v.push(BackupInfo {
                    name: p.file_name().unwrap().to_string_lossy().to_string(),
                    size: e.metadata().map(|m| m.len()).unwrap_or(0),
                    created: mtime_secs(&p),
                    files,
                });
            }
        }
    }
    v.sort_by(|a, b| b.created.cmp(&a.created).then(b.name.cmp(&a.name)));
    Ok(v)
}

/// Restaura no cartão conectado. Faz antes um backup automático do estado atual.
#[tauri::command]
pub fn restore_backup(state: State<AppState>, name: String) -> Res<usize> {
    let card = card(&state)?;
    let path = dir(&state).join(&name);
    if name.contains(['/', '\\']) || name.contains("..") || !name.ends_with(".zip") {
        return Err("Nome inválido.".into());
    }
    let _ = backup_device(state.clone());
    let f = std::fs::File::open(&path).map_err(err)?;
    let mut z = zip::ZipArchive::new(f).map_err(err)?;
    let mut n = 0;
    for i in 0..z.len() {
        let mut e = z.by_index(i).map_err(err)?;
        let Some(rel) = e.enclosed_name() else { continue };
        let dest = card.join(&rel);
        if let Some(p) = dest.parent() {
            std::fs::create_dir_all(p).map_err(err)?;
        }
        let mut buf = Vec::new();
        e.read_to_end(&mut buf).map_err(err)?;
        std::fs::write(dest, buf).map_err(err)?;
        n += 1;
    }
    Ok(n)
}

#[tauri::command]
pub fn delete_backup(state: State<AppState>, name: String) -> Res<()> {
    let p = dir(&state).join(&name);
    if name.contains(['/', '\\']) || name.contains("..") || !name.ends_with(".zip") {
        return Err("Nome inválido.".into());
    }
    std::fs::remove_file(p).map_err(err)
}

/// Os arquivos pequenos do Echo em base64, para a conta na nuvem.
pub fn snapshot(card: &Path) -> Vec<(String, String)> {
    use base64::Engine;
    collect(card)
        .into_iter()
        .filter_map(|(rel, abs)| std::fs::read(abs).ok().map(|b| (rel, base64::engine::general_purpose::STANDARD.encode(b))))
        .collect()
}
