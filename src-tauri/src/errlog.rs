//! Registro de erros e relatório de erro.
//! - Tudo vai para <dados>/logs/k7.log (rotativo, ~512 KB).
//! - Um travamento (panic) grava <dados>/logs/crash-*.txt; na próxima abertura o K7 oferece enviar.
//! - O relatório só sai do computador quando o usuário manda (ou deixa o envio automático ligado),
//!   para o servidor K7 Nuvem e/ou como issue no GitHub. Caminhos com o nome do usuário viram "~".
use crate::util::*;
use crate::AppState;
use serde::Serialize;
use serde_json::json;
use std::io::Write;
use std::path::{Path, PathBuf};
use tauri::State;

pub const REPO: &str = "maybetmarangon/k7";
const MAX_LOG: u64 = 512 * 1024;

fn dir(data: &Path) -> PathBuf {
    data.join("logs")
}

pub fn write(data: &Path, level: &str, msg: &str) {
    let d = dir(data);
    let _ = std::fs::create_dir_all(&d);
    let p = d.join("k7.log");
    if std::fs::metadata(&p).map(|m| m.len() > MAX_LOG).unwrap_or(false) {
        // guarda só a metade mais nova
        if let Ok(b) = std::fs::read(&p) {
            let half = &b[b.len() / 2..];
            let start = half.iter().position(|c| *c == b'\n').map(|i| i + 1).unwrap_or(0);
            let _ = std::fs::write(&p, &half[start..]);
        }
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{} [{level}] {}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), msg.replace('\n', "\n    "));
    }
}

/// Instala o gancho de travamento. Chamado uma vez ao abrir.
pub fn init(data: &Path) {
    let data = data.to_path_buf();
    write(&data, "info", &format!("K7 {} aberto · {}", env!("CARGO_PKG_VERSION"), os_text()));
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let bt = std::backtrace::Backtrace::force_capture();
        let text = format!("K7 {} · {}\n{info}\n\n{bt}", env!("CARGO_PKG_VERSION"), os_text());
        let _ = std::fs::create_dir_all(dir(&data));
        let _ = std::fs::write(dir(&data).join(format!("crash-{}.txt", chrono::Local::now().format("%Y%m%d-%H%M%S"))), &text);
        write(&data, "crash", &info.to_string());
        prev(info);
    }));
}

pub fn os_text() -> String {
    let long = sysinfo::System::long_os_version().unwrap_or_else(|| std::env::consts::OS.to_string());
    format!("{long} · {}", std::env::consts::ARCH)
}

/// Tira do texto o que identifica o usuário: pasta pessoal, nome de usuário e e-mails.
pub fn sanitize(s: &str) -> String {
    let mut out = s.to_string();
    for var in ["USERPROFILE", "HOME"] {
        if let Ok(h) = std::env::var(var) {
            if h.len() > 3 {
                out = out.replace(&h, "~").replace(&h.replace('\\', "/"), "~");
            }
        }
    }
    for var in ["USERNAME", "USER"] {
        if let Ok(u) = std::env::var(var) {
            if u.len() > 2 {
                out = out.replace(&u, "<usuário>");
            }
        }
    }
    // e-mails
    let mut res = String::with_capacity(out.len());
    for word in out.split_inclusive(|c: char| c.is_whitespace()) {
        let w = word.trim_end();
        if w.contains('@') && w.contains('.') && !w.starts_with('@') && w.len() > 5 {
            res.push_str("<e-mail>");
            res.push_str(&word[w.len()..]);
        } else {
            res.push_str(word);
        }
    }
    res
}

fn tail(p: &Path, lines: usize) -> String {
    let s = std::fs::read_to_string(p).unwrap_or_default();
    let v: Vec<&str> = s.lines().collect();
    v[v.len().saturating_sub(lines)..].join("\n")
}

fn crashes(data: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir(data))
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.file_name().map(|n| n.to_string_lossy().starts_with("crash-")).unwrap_or(false)).collect())
        .unwrap_or_default();
    v.sort();
    v
}

#[tauri::command]
pub fn log_error(state: State<AppState>, message: String, context: Option<String>) {
    let m: String = message.chars().take(2000).collect();
    write(&state.data_dir, "erro", &match context {
        Some(c) => format!("{c}: {m}"),
        None => m,
    });
}

#[derive(Serialize)]
pub struct Draft {
    pub version: String,
    pub os: String,
    pub log: String,
    pub crash: Option<String>,
    pub auto: bool,
}

#[tauri::command]
pub fn error_report_draft(state: State<AppState>) -> Draft {
    let crash = crashes(&state.data_dir).last().and_then(|p| std::fs::read_to_string(p).ok()).map(|s| sanitize(&s.chars().take(20_000).collect::<String>()));
    let auto = {
        let c = state.db.lock().unwrap();
        crate::db::get_setting(&c, "error_reports_auto").as_deref() == Some("1")
    };
    Draft { version: env!("CARGO_PKG_VERSION").into(), os: os_text(), log: sanitize(&tail(&dir(&state.data_dir).join("k7.log"), 150)), crash, auto }
}

/// Apaga os registros de travamento (depois de enviar ou se o usuário dispensar).
#[tauri::command]
pub fn error_report_dismiss(state: State<AppState>) {
    for p in crashes(&state.data_dir) {
        let _ = std::fs::remove_file(p);
    }
}

#[tauri::command]
pub async fn error_report_send(state: State<'_, AppState>, description: String, contact: String, include_log: bool) -> Res<String> {
    let d = error_report_draft(state.clone());
    let url = {
        let c = state.db.lock().unwrap();
        crate::db::get_setting(&c, "cloud_url").filter(|v| !v.is_empty()).unwrap_or_else(|| "https://k7.tmarangon.com/conta".into())
    };
    let body = json!({
        "version": d.version, "os": d.os,
        "description": description.chars().take(5000).collect::<String>(),
        "contact": contact.chars().take(200).collect::<String>(),
        "log": if include_log { d.log } else { String::new() },
        "crash": if include_log { d.crash.unwrap_or_default() } else { String::new() },
    });
    let r = crate::podcasts::client()
        .post(format!("{}/api.php?a=report", url.trim_end_matches('/')))
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("Não consegui enviar (sem conexão com o servidor): {e}"))?;
    let code = r.status();
    let v: serde_json::Value = r.json().await.unwrap_or_default();
    if !code.is_success() {
        return Err(v["error"].as_str().unwrap_or("O servidor recusou o relatório.").to_string());
    }
    error_report_dismiss(state);
    Ok(v["id"].as_str().map(|s| s.to_string()).unwrap_or_else(|| v["id"].to_string()))
}

/// Endereço de uma issue nova no GitHub já preenchida (o log vai cortado, para caber no link).
#[tauri::command]
pub fn error_report_github_url(state: State<AppState>, description: String, include_log: bool) -> String {
    let d = error_report_draft(state);
    let mut body = format!("**What happened / O que aconteceu**\n\n{}\n\n**K7** {} · {}\n", description.trim(), d.version, d.os);
    if include_log {
        let mut log = d.crash.map(|c| c.lines().take(25).collect::<Vec<_>>().join("\n")).unwrap_or_default();
        if log.is_empty() {
            log = d.log.lines().rev().take(30).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
        }
        let log: String = log.chars().take(3500).collect();
        body.push_str(&format!("\n<details><summary>Log</summary>\n\n```\n{log}\n```\n</details>\n"));
    }
    let title: String = description.lines().next().unwrap_or("Bug").chars().take(80).collect();
    let enc = |s: &str| -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect()
    };
    format!("https://github.com/{REPO}/issues/new?labels=bug&title={}&body={}", enc(&title), enc(&body))
}

/// Envio automático (se o usuário ligou): manda o travamento pendente ao abrir.
#[tauri::command]
pub async fn error_report_auto(state: State<'_, AppState>) -> Res<bool> {
    let d = error_report_draft(state.clone());
    if !d.auto || d.crash.is_none() {
        return Ok(false);
    }
    error_report_send(state, "Relatório automático de travamento".into(), String::new(), true).await.map(|_| true)
}
