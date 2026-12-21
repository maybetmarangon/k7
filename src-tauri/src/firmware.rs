//! Atualizador do firmware EchoPod: busca a última versão no GitHub, baixa a imagem certa
//! para o modelo (MINIVnnn.IMG no 512 MB, HIFIECnn.IMG no 8 GB), confere o SHA-256 e
//! copia para a raiz da memória interna. O próprio Echo instala ao ser ejetado.
use crate::util::*;
use crate::AppState;
use futures_util::StreamExt;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tauri::{Emitter, State};
use tokio::io::AsyncWriteExt;

const API: &str = "https://api.github.com/repos/BasilSkyWalk/echopod/releases/latest";

#[derive(Serialize, Clone)]
pub struct FirmwareInfo {
    pub tag: String,
    pub name: String,
    pub published: String,
    pub notes: String,
    pub page: String,
    pub model: String,
    pub asset: Option<String>,
    pub size: u64,
    pub installed_by_k7: Option<String>,
    /// versão que o Echo diz estar rodando (scan.bin)
    pub on_device: Option<String>,
    pub update_available: bool,
    pub pending_on_device: Option<String>,
}

fn is_512(state: &AppState) -> Res<bool> {
    let info = crate::device::detect(state);
    let internal = info.internal.ok_or("Conecte o Echo Mini: preciso da memória interna (unidade ECHO MINI).")?;
    Ok(internal.total < 1_200_000_000)
}

pub(crate) fn wanted(name: &str, small: bool) -> bool {
    let n = name.to_uppercase();
    if !n.ends_with(".IMG") {
        return false;
    }
    let stem = &n[..n.len() - 4];
    if small {
        stem.starts_with("MINIV") && stem[5..].chars().all(|c| c.is_ascii_digit()) && stem.len() == 8
    } else {
        stem.starts_with("HIFIEC") && stem[6..].chars().all(|c| c.is_ascii_digit()) && stem.len() >= 7
    }
}

async fn release() -> Res<serde_json::Value> {
    crate::podcasts::client()
        .get(API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("Sem conexão com o GitHub: {e}"))?
        .error_for_status()
        .map_err(|e| format!("O GitHub recusou: {e}"))?
        .json()
        .await
        .map_err(err)
}

fn internal_root(state: &AppState) -> Option<PathBuf> {
    crate::device::detect(state).internal.map(|i| PathBuf::from(i.root))
}

fn pending_image(root: &Path, small: bool) -> Option<String> {
    std::fs::read_dir(root).ok()?.flatten().map(|e| e.file_name().to_string_lossy().to_string()).find(|n| wanted(n, small))
}

#[tauri::command]
pub async fn firmware_check(state: State<'_, AppState>) -> Res<FirmwareInfo> {
    let small = is_512(&state)?;
    let r = release().await?;
    let asset = r["assets"].as_array().and_then(|a| a.iter().find(|x| x["name"].as_str().map(|n| wanted(n, small)).unwrap_or(false))).cloned();
    let installed = {
        let conn = state.db.lock().unwrap();
        crate::db::get_setting(&conn, "firmware_installed")
    };
    let mut info = FirmwareInfo {
        tag: r["tag_name"].as_str().unwrap_or("?").to_string(),
        name: r["name"].as_str().unwrap_or("").to_string(),
        published: r["published_at"].as_str().unwrap_or("").chars().take(10).collect(),
        notes: r["body"].as_str().unwrap_or("").to_string(),
        page: r["html_url"].as_str().unwrap_or("https://github.com/BasilSkyWalk/echopod/releases").to_string(),
        model: if small { "Echo Mini 512 MB".into() } else { "Echo Mini 8 GB".into() },
        size: asset.as_ref().and_then(|a| a["size"].as_u64()).unwrap_or(0),
        asset: asset.and_then(|a| a["name"].as_str().map(|s| s.to_string())),
        installed_by_k7: installed,
        on_device: crate::device::detect(&state).card.and_then(|c| crate::device::firmware_version(Path::new(&c.root))),
        update_available: false,
        pending_on_device: internal_root(&state).and_then(|r| pending_image(&r, small)),
    };
    info.update_available = match &info.on_device {
        Some(v) => newer(&info.tag, v),
        None => info.asset.is_some(),
    };
    Ok(info)
}

fn nums(v: &str) -> Vec<u64> {
    v.trim_start_matches(['v', 'V']).split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).filter_map(|s| s.parse().ok()).collect()
}

/// A versão `a` é mais nova que `b`?
pub fn newer(a: &str, b: &str) -> bool {
    nums(a) > nums(b)
}

#[derive(Serialize, Clone)]
struct Progress {
    phase: String,
    done: u64,
    total: u64,
}

fn sha256_file(p: &Path) -> Res<String> {
    let mut f = std::fs::File::open(p).map_err(err)?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h).map_err(err)?;
    Ok(format!("{:x}", h.finalize()))
}

#[tauri::command]
pub async fn firmware_install<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: State<'_, AppState>) -> Res<String> {
    let small = is_512(&state)?;
    let root = internal_root(&state).ok_or("Memória interna do Echo não encontrada.")?;
    let r = release().await?;
    let tag = r["tag_name"].as_str().unwrap_or("?").to_string();
    let assets = r["assets"].as_array().cloned().unwrap_or_default();
    let a = assets
        .iter()
        .find(|x| x["name"].as_str().map(|n| wanted(n, small)).unwrap_or(false))
        .ok_or(if small { "Esta versão do EchoPod não traz imagem para o Echo Mini 512 MB (MINIVnnn.IMG)." } else { "Esta versão não traz a imagem HIFIECnn.IMG." })?;
    let name = a["name"].as_str().unwrap().to_string();
    let url = a["browser_download_url"].as_str().ok_or("Endereço de download ausente.")?.to_string();
    // SHA-256 esperado: do SHA256SUMS.txt da versão ou do "digest" do GitHub
    let mut expected: Option<String> = a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(|s| s.to_lowercase());
    if let Some(sums) = assets.iter().find(|x| x["name"].as_str().map(|n| n.to_lowercase().starts_with("sha256")).unwrap_or(false)) {
        if let Some(u) = sums["browser_download_url"].as_str() {
            if let Ok(t) = crate::podcasts::client().get(u).send().await {
                if let Ok(text) = t.text().await {
                    for line in text.lines() {
                        let mut it = line.split_whitespace();
                        if let (Some(h), Some(f)) = (it.next(), it.next()) {
                            if f.trim_start_matches('*').eq_ignore_ascii_case(&name) {
                                expected = Some(h.to_lowercase());
                            }
                        }
                    }
                }
            }
        }
    }
    let expected = expected.ok_or("A versão não informa o SHA-256 da imagem; por segurança não vou instalar.")?;

    // baixa
    let dir = state.data_dir.join("firmware").join(&tag);
    tokio::fs::create_dir_all(&dir).await.map_err(err)?;
    let local = dir.join(&name);
    if !local.is_file() || sha256_file(&local)? != expected {
        let resp = crate::podcasts::client().get(&url).send().await.map_err(err)?.error_for_status().map_err(err)?;
        let total = resp.content_length().unwrap_or(0);
        let tmp = local.with_extension("part");
        let mut f = tokio::fs::File::create(&tmp).await.map_err(err)?;
        let mut s = resp.bytes_stream();
        let mut done = 0u64;
        while let Some(c) = s.next().await {
            let c = c.map_err(err)?;
            f.write_all(&c).await.map_err(err)?;
            done += c.len() as u64;
            let _ = app.emit("firmware-progress", Progress { phase: "Baixando".into(), done, total });
        }
        f.flush().await.map_err(err)?;
        drop(f);
        tokio::fs::rename(&tmp, &local).await.map_err(err)?;
    }
    if sha256_file(&local)? != expected {
        let _ = std::fs::remove_file(&local);
        return Err("O arquivo baixado não confere com o SHA-256 oficial. Nada foi copiado para o Echo.".into());
    }
    // remove imagens antigas da mesma família (o Echo instala a de número mais alto)
    if let Ok(rd) = std::fs::read_dir(&root) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if wanted(&n, small) && n != name {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let _ = app.emit("firmware-progress", Progress { phase: "Copiando para o Echo".into(), done: 0, total: 1 });
    let dest = root.join(&name);
    std::fs::copy(&local, &dest).map_err(|e| format!("Não consegui copiar para o Echo: {e}"))?;
    let _ = app.emit("firmware-progress", Progress { phase: "Conferindo a cópia".into(), done: 1, total: 1 });
    if sha256_file(&dest)? != expected {
        let _ = std::fs::remove_file(&dest);
        return Err("A cópia no Echo saiu diferente do original. Tente de novo.".into());
    }
    {
        let conn = state.db.lock().unwrap();
        let _ = crate::db::set_setting(&conn, "firmware_installed", &tag);
    }
    Ok(format!("{name} ({tag}) copiado e conferido."))
}

/// Desiste: apaga a imagem copiada antes de ejetar.
#[tauri::command]
pub fn firmware_cancel(state: State<AppState>) -> Res<()> {
    let small = is_512(&state)?;
    let root = internal_root(&state).ok_or("Memória interna não encontrada.")?;
    if let Some(n) = pending_image(&root, small) {
        std::fs::remove_file(root.join(n)).map_err(err)?;
    }
    Ok(())
}
