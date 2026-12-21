//! Last.fm: importa o .scrobbler.log que o EchoPod grava no cartão, guarda cada reprodução
//! uma única vez (data + artista + música) e envia só as que ainda não subiram.
//! Regras do Last.fm respeitadas: música com mais de 30 s, ouvida (L, não pulada),
//! no máximo 14 dias de idade, lotes de até 50, assinatura md5, fila que sobrevive offline.
use crate::util::*;
use crate::AppState;
use rusqlite::params;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;
use tauri::State;

const API: &str = "https://ws.audioscrobbler.com/2.0/";
const MAX_AGE: i64 = 14 * 24 * 3600;

fn setting(state: &AppState, k: &str) -> Option<String> {
    let conn = state.db.lock().unwrap();
    crate::db::get_setting(&conn, k).filter(|v| !v.is_empty())
}
fn set(state: &AppState, k: &str, v: &str) -> Res<()> {
    let conn = state.db.lock().unwrap();
    crate::db::set_setting(&conn, k, v).map_err(err)
}

fn sign(params: &BTreeMap<String, String>, secret: &str) -> String {
    let mut s = String::new();
    for (k, v) in params {
        if k != "format" {
            s.push_str(k);
            s.push_str(v);
        }
    }
    s.push_str(secret);
    format!("{:x}", md5::compute(s.as_bytes()))
}

async fn call(state: &AppState, method: &str, mut p: BTreeMap<String, String>, with_session: bool) -> Res<serde_json::Value> {
    let key = setting(state, "lastfm_key").ok_or("Informe a API key do Last.fm em Ajustes.")?;
    let secret = setting(state, "lastfm_secret").ok_or("Informe o shared secret do Last.fm em Ajustes.")?;
    p.insert("method".into(), method.into());
    p.insert("api_key".into(), key);
    if with_session {
        p.insert("sk".into(), setting(state, "lastfm_session").ok_or("Conecte sua conta do Last.fm em Ajustes.")?);
    }
    let sig = sign(&p, &secret);
    p.insert("api_sig".into(), sig);
    p.insert("format".into(), "json".into());
    let resp = crate::podcasts::client()
        .post(API)
        .form(&p)
        .send()
        .await
        .map_err(|e| format!("Sem conexão com o Last.fm: {e}"))?;
    let v: serde_json::Value = resp.json().await.map_err(|e| format!("Resposta inválida do Last.fm: {e}"))?;
    if let Some(code) = v.get("error").and_then(|e| e.as_i64()) {
        let msg = v.get("message").and_then(|m| m.as_str()).unwrap_or("erro");
        if code == 9 {
            // sessão inválida: desconecta para pedir nova autorização
            let _ = set(state, "lastfm_session", "");
        }
        return Err(format!("Last.fm recusou ({code}): {msg}"));
    }
    Ok(v)
}

#[derive(Serialize)]
pub struct Status {
    pub configured: bool,
    pub connected: bool,
    pub user: Option<String>,
    pub pending: i64,
    pub sent: i64,
    pub ignored: i64,
    pub auto: bool,
    pub clear_log: bool,
    pub last_error: Option<String>,
    pub last_sent: Option<String>,
}

#[tauri::command]
pub fn lastfm_status(state: State<AppState>) -> Res<Status> {
    let count = |st: i64| -> i64 {
        let conn = state.db.lock().unwrap();
        conn.query_row("SELECT COUNT(*) FROM scrobbles WHERE status=?1", params![st], |r| r.get(0)).unwrap_or(0)
    };
    Ok(Status {
        configured: setting(&state, "lastfm_key").is_some() && setting(&state, "lastfm_secret").is_some(),
        connected: setting(&state, "lastfm_session").is_some(),
        user: setting(&state, "lastfm_user"),
        pending: count(0),
        sent: count(1),
        ignored: count(2),
        auto: setting(&state, "lastfm_auto").as_deref() != Some("0"),
        clear_log: setting(&state, "lastfm_clear_log").as_deref() != Some("0"),
        last_error: setting(&state, "lastfm_last_error"),
        last_sent: setting(&state, "lastfm_last_sent"),
    })
}

#[tauri::command]
pub fn lastfm_set_keys(state: State<AppState>, key: String, secret: String) -> Res<()> {
    set(&state, "lastfm_key", key.trim())?;
    set(&state, "lastfm_secret", secret.trim())
}

#[tauri::command]
pub fn lastfm_set_options(state: State<AppState>, auto: bool, clear_log: bool) -> Res<()> {
    set(&state, "lastfm_auto", if auto { "1" } else { "0" })?;
    set(&state, "lastfm_clear_log", if clear_log { "1" } else { "0" })
}

/// Passo 1: pega um token e devolve o endereço para você autorizar o K7 no site do Last.fm.
#[tauri::command]
pub async fn lastfm_begin_auth(state: State<'_, AppState>) -> Res<String> {
    let v = call(&state, "auth.getToken", BTreeMap::new(), false).await?;
    let token = v.get("token").and_then(|t| t.as_str()).ok_or("O Last.fm não devolveu o token.")?.to_string();
    set(&state, "lastfm_token", &token)?;
    let key = setting(&state, "lastfm_key").unwrap_or_default();
    Ok(format!("https://www.last.fm/api/auth/?api_key={key}&token={token}"))
}

/// Passo 2: depois de autorizar no navegador, troca o token pela sessão (vale para sempre).
#[tauri::command]
pub async fn lastfm_finish_auth(state: State<'_, AppState>) -> Res<String> {
    let token = setting(&state, "lastfm_token").ok_or("Clique em Conectar primeiro.")?;
    let mut p = BTreeMap::new();
    p.insert("token".to_string(), token);
    let v = call(&state, "auth.getSession", p, false)
        .await
        .map_err(|e| format!("{e}. Autorizou o K7 na página do Last.fm?"))?;
    let s = v.get("session").ok_or("Sessão não recebida.")?;
    let name = s.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string();
    let key = s.get("key").and_then(|n| n.as_str()).ok_or("Sessão sem chave.")?;
    set(&state, "lastfm_session", key)?;
    set(&state, "lastfm_user", &name)?;
    set(&state, "lastfm_token", "")?;
    Ok(name)
}

#[tauri::command]
pub fn lastfm_disconnect(state: State<AppState>) -> Res<()> {
    set(&state, "lastfm_session", "")?;
    set(&state, "lastfm_user", "")
}

fn insert(state: &AppState, artist: &str, title: &str, album: &str, dur: i64, ts: i64, source: &str) -> usize {
    let conn = state.db.lock().unwrap();
    let (status, msg) = if dur > 0 && dur < 30 {
        (2, "música com menos de 30 s (o Last.fm não aceita)")
    } else {
        (0, "")
    };
    conn.execute(
        "INSERT OR IGNORE INTO scrobbles(artist,title,album,duration_s,ts,source,status,message) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![artist.trim(), title.trim(), album.trim(), dur, ts, source, status, msg],
    )
    .unwrap_or(0)
}

/// Lê o .scrobbler.log (formato Rockbox/AUDIOSCROBBLER 1.1) que o Echo grava ao conectar.
pub fn import_log(state: &AppState, card: &Path) -> Res<usize> {
    let path = card.join(".scrobbler.log");
    let Ok(bytes) = std::fs::read(&path) else { return Ok(0) };
    let text = String::from_utf8_lossy(&bytes);
    let mut utc = true;
    let local_off = chrono::Local::now().offset().local_minus_utc() as i64;
    let mut new = 0;
    for line in text.lines() {
        if let Some(tz) = line.strip_prefix("#TZ/") {
            utc = tz.trim().eq_ignore_ascii_case("UTC");
            continue;
        }
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 7 || f[5].trim() != "L" {
            continue; // S = pulada: não conta
        }
        let Ok(mut ts) = f[6].trim().parse::<i64>() else { continue };
        if !utc {
            ts -= local_off;
        }
        let dur = f[4].trim().parse::<i64>().unwrap_or(0);
        new += insert(state, f[0], f[2], f[1], dur, ts, "echo");
    }
    let clear = setting(state, "lastfm_clear_log").as_deref() != Some("0");
    if clear {
        // já está guardado no K7; o Echo cria um log novo, só com as próximas músicas
        let _ = std::fs::remove_file(&path);
    }
    Ok(new)
}

#[tauri::command]
pub fn lastfm_import_device(state: State<AppState>) -> Res<usize> {
    let card = crate::device::detect(&state).card.ok_or("Conecte o Echo Mini.")?;
    import_log(&state, Path::new(&card.root))
}

#[derive(Serialize, Default)]
pub struct SubmitResult {
    pub sent: usize,
    pub ignored: usize,
    pub too_old: usize,
    pub error: Option<String>,
}

pub async fn submit(state: &AppState) -> SubmitResult {
    let mut r = SubmitResult::default();
    if setting(state, "lastfm_session").is_none() {
        r.error = Some("Last.fm não conectado.".into());
        return r;
    }
    {
        let conn = state.db.lock().unwrap();
        r.too_old = conn
            .execute(
                "UPDATE scrobbles SET status=2, message='mais de 14 dias: o Last.fm não aceita mais' WHERE status=0 AND ts < ?1",
                params![now() - MAX_AGE],
            )
            .unwrap_or(0);
    }
    loop {
        let batch: Vec<(i64, String, String, String, i64, i64)> = {
            let conn = state.db.lock().unwrap();
            let mut st = match conn.prepare(
                "SELECT id,artist,title,album,duration_s,ts FROM scrobbles WHERE status=0 ORDER BY ts LIMIT 50",
            ) {
                Ok(s) => s,
                Err(e) => {
                    r.error = Some(e.to_string());
                    return r;
                }
            };
            let v = st
                .query_map([], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?, x.get(4)?, x.get(5)?)))
                .map(|rows| rows.flatten().collect())
                .unwrap_or_default();
            v
        };
        if batch.is_empty() {
            break;
        }
        let mut p = BTreeMap::new();
        for (i, (_, artist, title, album, dur, ts)) in batch.iter().enumerate() {
            p.insert(format!("artist[{i}]"), artist.clone());
            p.insert(format!("track[{i}]"), title.clone());
            p.insert(format!("timestamp[{i}]"), ts.to_string());
            if !album.is_empty() {
                p.insert(format!("album[{i}]"), album.clone());
            }
            if *dur > 0 {
                p.insert(format!("duration[{i}]"), dur.to_string());
            }
        }
        match call(state, "track.scrobble", p, true).await {
            Ok(v) => {
                let list = v.pointer("/scrobbles/scrobble").cloned().unwrap_or_default();
                let items: Vec<serde_json::Value> = match list {
                    serde_json::Value::Array(a) => a,
                    serde_json::Value::Null => vec![],
                    o => vec![o],
                };
                let conn = state.db.lock().unwrap();
                for (i, (id, ..)) in batch.iter().enumerate() {
                    let ig = items.get(i).and_then(|it| it.get("ignoredMessage"));
                    let code = ig.and_then(|m| m.get("code")).and_then(|c| c.as_str()).unwrap_or("0");
                    if code == "0" {
                        let _ = conn.execute("UPDATE scrobbles SET status=1, message='' WHERE id=?1", params![id]);
                        r.sent += 1;
                    } else {
                        let msg = ig.and_then(|m| m.get("#text")).and_then(|c| c.as_str()).unwrap_or("ignorada pelo Last.fm");
                        let _ = conn.execute(
                            "UPDATE scrobbles SET status=2, message=?2 WHERE id=?1",
                            params![id, format!("ignorada pelo Last.fm ({code}) {msg}")],
                        );
                        r.ignored += 1;
                    }
                }
            }
            Err(e) => {
                // falha de rede ou do serviço: fica tudo na fila para a próxima vez
                r.error = Some(e);
                break;
            }
        }
    }
    let _ = set(state, "lastfm_last_error", r.error.as_deref().unwrap_or(""));
    if r.sent > 0 {
        let _ = set(state, "lastfm_last_sent", &chrono::Local::now().format("%d/%m/%Y %H:%M").to_string());
    }
    r
}

#[tauri::command]
pub async fn lastfm_submit(state: State<'_, AppState>) -> Res<SubmitResult> {
    Ok(submit(&state).await)
}

/// Reprodução no próprio K7 (chamado quando a música passa da metade ou de 4 minutos).
#[tauri::command]
pub async fn lastfm_scrobble_app(
    state: State<'_, AppState>,
    artist: String,
    title: String,
    album: String,
    duration_s: i64,
    started_at: i64,
) -> Res<()> {
    insert(&state, &artist, &title, &album, duration_s, started_at, "k7");
    if setting(&state, "lastfm_auto").as_deref() != Some("0") && setting(&state, "lastfm_session").is_some() {
        submit(&state).await;
    }
    Ok(())
}

#[tauri::command]
pub async fn lastfm_now_playing(state: State<'_, AppState>, artist: String, title: String, album: String, duration_s: i64) -> Res<()> {
    if setting(&state, "lastfm_session").is_none() {
        return Ok(());
    }
    let mut p = BTreeMap::new();
    p.insert("artist".to_string(), artist);
    p.insert("track".to_string(), title);
    if !album.is_empty() {
        p.insert("album".to_string(), album);
    }
    if duration_s > 0 {
        p.insert("duration".to_string(), duration_s.to_string());
    }
    call(&state, "track.updateNowPlaying", p, true).await.map(|_| ())
}

#[derive(Serialize)]
pub struct Scrobble {
    pub artist: String,
    pub title: String,
    pub album: String,
    pub ts: i64,
    pub source: String,
    pub status: i64,
    pub message: String,
}

#[tauri::command]
pub fn list_scrobbles(state: State<AppState>, limit: i64) -> Res<Vec<Scrobble>> {
    let conn = state.db.lock().unwrap();
    let mut st = conn
        .prepare("SELECT artist,title,album,ts,source,status,message FROM scrobbles ORDER BY ts DESC LIMIT ?1")
        .map_err(err)?;
    let v = st
        .query_map(params![limit], |r| {
            Ok(Scrobble {
                artist: r.get(0)?,
                title: r.get(1)?,
                album: r.get(2)?,
                ts: r.get(3)?,
                source: r.get(4)?,
                status: r.get(5)?,
                message: r.get(6)?,
            })
        })
        .map_err(err)?
        .flatten()
        .collect();
    Ok(v)
}
