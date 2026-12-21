use crate::util::*;
use crate::AppState;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tauri::State;

pub const GALLERY_BASE: &str = "https://basilskywalk.github.io/echopod";
const MAX_THEMES: usize = 8;

#[derive(Serialize, Deserialize)]
pub struct GalleryTheme {
    pub file: String,
    pub name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub preview: String,
}

#[derive(Serialize)]
pub struct DeviceTheme {
    pub name: String,
    pub size: u64,
}

fn themes_dir(state: &AppState) -> Res<PathBuf> {
    let card = crate::device::detect(state)
        .card
        .ok_or("Conecte o Echo Mini (com o cartão) para gerenciar os temas.")?;
    Ok(Path::new(&card.root).join("Themes"))
}

/// Nome do arquivo do tema: 1 a 23 bytes, como o EchoPod exige.
fn theme_stem(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == ' ' { c } else { '_' })
        .collect();
    s = s.trim().to_string();
    while s.len() > 23 {
        s.pop();
    }
    if s.is_empty() { "tema".into() } else { s }
}

#[tauri::command]
pub async fn theme_gallery() -> Res<Vec<GalleryTheme>> {
    let mut list: Vec<GalleryTheme> = crate::podcasts::client()
        .get(format!("{GALLERY_BASE}/themes/index.json"))
        .send()
        .await
        .map_err(|e| format!("Não consegui abrir a galeria de temas: {e}"))?
        .json()
        .await
        .map_err(err)?;
    for t in &mut list {
        t.preview = format!("{GALLERY_BASE}/previews/{}.png", t.file);
    }
    Ok(list)
}

#[tauri::command]
pub fn list_device_themes(state: State<AppState>) -> Res<Vec<DeviceTheme>> {
    let dir = themes_dir(&state)?;
    let mut v = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().map(|x| x.eq_ignore_ascii_case("echotheme")).unwrap_or(false) {
                v.push(DeviceTheme {
                    name: p.file_stem().unwrap().to_string_lossy().to_string(),
                    size: e.metadata().map(|m| m.len()).unwrap_or(0),
                });
            }
        }
    }
    v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(v)
}

pub(crate) fn install_bytes(state: &AppState, name: &str, bytes: &[u8]) -> Res<String> {
    let dir = themes_dir(state)?;
    std::fs::create_dir_all(&dir).map_err(err)?;
    let stem = theme_stem(name);
    let dest = dir.join(format!("{stem}.echotheme"));
    let existing = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().extension().map(|x| x.eq_ignore_ascii_case("echotheme")).unwrap_or(false))
                .count()
        })
        .unwrap_or(0);
    if !dest.exists() && existing >= MAX_THEMES {
        return Err("O EchoPod mostra no máximo 8 temas. Remova um antes de instalar outro.".into());
    }
    std::fs::write(&dest, bytes).map_err(err)?;
    Ok(stem)
}

#[tauri::command]
pub async fn install_gallery_theme(state: State<'_, AppState>, file: String, name: String) -> Res<String> {
    let bytes = crate::podcasts::client()
        .get(format!("{GALLERY_BASE}/themes/{file}.echotheme"))
        .send()
        .await
        .map_err(err)?
        .error_for_status()
        .map_err(|e| format!("Não consegui baixar o tema: {e}"))?
        .bytes()
        .await
        .map_err(err)?;
    install_bytes(&state, &name, &bytes)
}

#[tauri::command]
pub fn import_theme_file(state: State<AppState>, path: String) -> Res<String> {
    let p = Path::new(&path);
    let bytes = std::fs::read(p).map_err(err)?;
    let name = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    install_bytes(&state, &name, &bytes)
}

#[tauri::command]
pub fn remove_device_theme(state: State<AppState>, name: String) -> Res<()> {
    let dir = themes_dir(&state)?;
    let p = dir.join(format!("{name}.echotheme"));
    if p.parent() != Some(dir.as_path()) {
        return Err("Nome de tema inválido.".into());
    }
    std::fs::remove_file(p).map_err(err)
}


/// Abre o editor oficial do EchoPod numa janela do K7. O tema baixado no editor
/// (.echotheme) vai direto para /Themes no cartão; se o Echo não estiver conectado,
/// fica guardado e é instalado na próxima vez.
#[tauri::command]
pub fn open_theme_editor(app: tauri::AppHandle) -> Res<()> {
    use tauri::{Emitter, Manager};
    if let Some(w) = app.get_webview_window("temas") {
        let _ = w.set_focus();
        return Ok(());
    }
    let dl_dir = app.state::<AppState>().data_dir.join("temas-baixados");
    let _ = std::fs::create_dir_all(&dl_dir);
    let handle = app.clone();
    let url: tauri::Url = format!("{GALLERY_BASE}/").parse().map_err(err)?;
    tauri::WebviewWindowBuilder::new(&app, "temas", tauri::WebviewUrl::External(url))
        .title("Editor de temas do EchoPod — K7")
        .inner_size(1280.0, 860.0)
        .on_download(move |_w, event| {
            match event {
                tauri::webview::DownloadEvent::Requested { destination, .. } => {
                    let name = destination.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "tema.echotheme".into());
                    *destination = dl_dir.join(name);
                }
                tauri::webview::DownloadEvent::Finished { path, success, .. } => {
                    if let (true, Some(p)) = (success, path) {
                        let ok_ext = p.extension().map(|e| e.eq_ignore_ascii_case("echotheme")).unwrap_or(false);
                        if ok_ext {
                            let state = handle.state::<AppState>();
                            let name = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                            let msg = match std::fs::read(&p).map_err(err).and_then(|b| install_bytes(&state, &name, &b)) {
                                Ok(n) => format!("Tema “{n}” instalado no Echo. No Echo: Ajustes → Tela → Tema."),
                                Err(e) => format!("Tema guardado no computador ({e})."),
                            };
                            let _ = handle.emit("theme-installed", msg);
                        }
                    }
                }
                _ => {}
            }
            true
        })
        .build()
        .map_err(err)?;
    Ok(())
}
