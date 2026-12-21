//! Conta K7 Nuvem: guarda perfis/ajustes ("k7"), dados do Echo ("echo") e estatísticas/notas
//! ("stats") no servidor, para usar o K7 em mais de um computador.
//! Tudo é identificado de forma portátil (artista/álbum/título, endereço do feed, nome da
//! playlist), porque os caminhos das pastas mudam de um computador para outro.
use crate::util::*;
use crate::AppState;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;
use tauri::State;

const DEFAULT_URL: &str = "https://k7.tmarangon.com/conta";
const PORTABLE_SETTINGS: &[&str] = &[
    "lastfm_key", "lastfm_secret", "lastfm_session", "lastfm_user", "lastfm_auto", "lastfm_clear_log",
    "watch_folders", "favorites_to_echo", "auto_sync", "auto_lyrics", "lang", "error_reports_auto",
];

fn get(state: &AppState, k: &str) -> Option<String> {
    let c = state.db.lock().unwrap();
    crate::db::get_setting(&c, k).filter(|v| !v.is_empty())
}
fn set(state: &AppState, k: &str, v: &str) {
    let c = state.db.lock().unwrap();
    let _ = crate::db::set_setting(&c, k, v);
}
fn base(state: &AppState) -> String {
    get(state, "cloud_url").unwrap_or_else(|| DEFAULT_URL.into()).trim_end_matches('/').to_string()
}
fn device_name() -> String {
    let host = std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_else(|_| "computador".into());
    format!("K7 · {host}")
}

async fn api(state: &AppState, action: &str, query: &str, body: Option<Value>) -> Res<(u16, Value)> {
    let url = format!("{}/api.php?a={action}{query}", base(state));
    let c = crate::podcasts::client();
    let mut rq = if body.is_some() { c.post(&url).json(&body.unwrap()) } else { c.get(&url) };
    if let Some(t) = get(state, "cloud_token") {
        rq = rq.bearer_auth(t);
    }
    let r = rq.send().await.map_err(|e| format!("Sem conexão com a K7 Nuvem: {e}"))?;
    let code = r.status().as_u16();
    let v: Value = r.json().await.unwrap_or(json!({"error": "Resposta inválida do servidor (o endereço está certo?)"}));
    if code == 401 && action != "login" {
        set(state, "cloud_token", "");
    }
    Ok((code, v))
}
fn api_err(v: &Value) -> String {
    v["error"].as_str().unwrap_or("Erro na K7 Nuvem").to_string()
}

#[derive(Serialize)]
pub struct CloudStatus {
    pub url: String,
    pub connected: bool,
    pub email: Option<String>,
    pub last_sync: Option<String>,
    pub used: i64,
    pub quota: i64,
    pub twofa: bool,
    pub auto: bool,
}

#[tauri::command]
pub async fn cloud_status(state: State<'_, AppState>) -> Res<CloudStatus> {
    let mut s = CloudStatus {
        url: base(&state),
        connected: get(&state, "cloud_token").is_some(),
        email: get(&state, "cloud_email"),
        last_sync: get(&state, "cloud_last_sync"),
        used: 0,
        quota: 0,
        twofa: false,
        auto: get(&state, "cloud_auto").as_deref() != Some("0"),
    };
    if s.connected {
        if let Ok((200, v)) = api(&state, "me", "", None).await {
            s.used = v["used"].as_i64().unwrap_or(0);
            s.quota = v["quota"].as_i64().unwrap_or(0);
            s.twofa = v["twofa"].as_bool().unwrap_or(false);
        } else {
            s.connected = get(&state, "cloud_token").is_some();
        }
    }
    Ok(s)
}

#[derive(Deserialize)]
pub struct LoginIn {
    pub url: Option<String>,
    pub email: String,
    pub password: String,
    pub code: Option<String>,
    pub name: Option<String>,
    pub register: bool,
}

/// Entra (ou cria a conta). Devolve "2fa" quando falta o código do autenticador.
#[tauri::command]
pub async fn cloud_login(state: State<'_, AppState>, input: LoginIn) -> Res<String> {
    if let Some(u) = input.url.as_ref().filter(|u| !u.trim().is_empty()) {
        set(&state, "cloud_url", u.trim());
    }
    let body = json!({"email": input.email, "password": input.password, "code": input.code.unwrap_or_default(),
                      "name": input.name.unwrap_or_default(), "device": device_name()});
    let (code, v) = api(&state, if input.register { "register" } else { "login" }, "", Some(body)).await?;
    if v["need_2fa"].as_bool().unwrap_or(false) {
        return Ok("2fa".into());
    }
    let tok = v["token"].as_str().ok_or_else(|| if code == 404 { "Endereço errado: não achei a K7 Nuvem nele.".into() } else { api_err(&v) })?;
    set(&state, "cloud_token", tok);
    set(&state, "cloud_email", v["email"].as_str().unwrap_or(&input.email));
    set(&state, "cloud_ver_k7", "0");
    Ok("ok".into())
}

#[tauri::command]
pub async fn cloud_logout(state: State<'_, AppState>) -> Res<()> {
    let _ = api(&state, "logout", "", Some(json!({}))).await;
    set(&state, "cloud_token", "");
    Ok(())
}

#[tauri::command]
pub fn cloud_set_auto(state: State<AppState>, on: bool) {
    set(&state, "cloud_auto", if on { "1" } else { "0" });
}

// ---------- exportar ----------

fn export_k7(state: &AppState) -> Value {
    let c = state.db.lock().unwrap();
    let rows = |sql: &str| -> Vec<Vec<Value>> {
        c.prepare(sql)
            .and_then(|mut st| {
                let n = st.column_count();
                st.query_map([], |r| {
                    Ok((0..n)
                        .map(|i| match r.get_ref(i) {
                            Ok(rusqlite::types::ValueRef::Integer(x)) => json!(x),
                            Ok(rusqlite::types::ValueRef::Text(t)) => json!(String::from_utf8_lossy(t)),
                            _ => Value::Null,
                        })
                        .collect())
                })
                .map(|it| it.flatten().collect())
            })
            .unwrap_or_default()
    };
    let profiles = rows("SELECT id,name,device_uuid,model FROM profiles");
    let mut sel = serde_json::Map::new();
    for p in &profiles {
        let id = p[0].as_i64().unwrap_or(0);
        let albums = rows(&format!("SELECT MIN(t.album_artist), MIN(t.album) FROM sync_albums_p s JOIN tracks t ON t.album_key=s.album_key WHERE s.profile_id={id} GROUP BY s.album_key"));
        let pls = rows(&format!("SELECT p.name FROM sync_playlists_p s JOIN playlists p ON p.id=s.playlist_id WHERE s.profile_id={id}"));
        let pods = rows(&format!("SELECT p.feed_url FROM sync_podcasts_p s JOIN podcasts p ON p.id=s.podcast_id WHERE s.profile_id={id}"));
        let books = rows(&format!("SELECT b.author, b.title FROM sync_books_p s JOIN audiobooks b ON b.id=s.book_id WHERE s.profile_id={id}"));
        sel.insert(id.to_string(), json!({"albums": albums, "playlists": pls, "podcasts": pods, "books": books}));
    }
    let mut playlists = Vec::new();
    for p in rows("SELECT id,name,rules FROM playlists") {
        let id = p[0].as_i64().unwrap_or(0);
        let items = rows(&format!("SELECT t.artist,t.album,t.title FROM playlist_items i JOIN tracks t ON t.id=i.track_id WHERE i.playlist_id={id} ORDER BY i.pos"));
        playlists.push(json!({"name": p[1], "rules": p[2], "items": items}));
    }
    let mut settings = serde_json::Map::new();
    for k in PORTABLE_SETTINGS {
        if let Some(v) = crate::db::get_setting(&c, k) {
            settings.insert(k.to_string(), json!(v));
        }
    }
    json!({
        "format": 1,
        "profiles": profiles,
        "active_profile": crate::profiles::active(&c),
        "selections": sel,
        "playlists": playlists,
        "podcasts": rows("SELECT feed_url,title,keep,auto_download FROM podcasts"),
        "settings": settings,
    })
}

fn export_stats(state: &AppState) -> Value {
    let c = state.db.lock().unwrap();
    let q = |sql: &str, n: usize| -> Vec<Value> {
        c.prepare(sql)
            .and_then(|mut st| {
                st.query_map([], |r| {
                    Ok(Value::Array((0..n).map(|i| match r.get_ref(i) {
                        Ok(rusqlite::types::ValueRef::Integer(x)) => json!(x),
                        Ok(rusqlite::types::ValueRef::Text(t)) => json!(String::from_utf8_lossy(t)),
                        _ => Value::Null,
                    }).collect()))
                })
                .map(|it| it.flatten().collect())
            })
            .unwrap_or_default()
    };
    json!({
        "scrobbles": q("SELECT artist,title,album,duration_s,ts,source,status,message FROM scrobbles", 8),
        "ratings": q("SELECT artist,album,title,rating FROM tracks WHERE rating>0", 4),
        "favorites": q("SELECT MIN(t.album_artist), MIN(t.album), f.since FROM favorites f JOIN tracks t ON t.album_key=f.album_key GROUP BY f.album_key", 3),
    })
}

fn export_echo(state: &AppState, prev: Option<Value>) -> Option<Value> {
    let info = crate::device::detect(state);
    let card = info.card?;
    let root = Path::new(&card.root);
    let uuid = std::fs::read_to_string(root.join(".k7").join("device.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v["uuid"].as_str().map(|s| s.to_string()))?;
    let files: Vec<Value> = crate::backup::snapshot(root).into_iter().map(|(rel, b64)| json!({"rel": rel, "b64": b64})).collect();
    let mut devices = prev.and_then(|p| p.get("devices").cloned()).unwrap_or(json!({}));
    devices[uuid] = json!({"name": info.profile.unwrap_or_default(), "model": info.model.unwrap_or_default(),
                           "firmware": info.firmware, "updated": now(), "files": files});
    Some(json!({"devices": devices}))
}

// ---------- aplicar o que veio da nuvem ----------

fn track_by(c: &rusqlite::Connection, artist: &str, album: &str, title: &str) -> Option<i64> {
    c.query_row(
        "SELECT id FROM tracks WHERE lower(artist)=lower(?1) AND lower(title)=lower(?3) ORDER BY (lower(album)=lower(?2)) DESC LIMIT 1",
        params![artist, album, title],
        |r| r.get(0),
    )
    .optional()
    .ok()
    .flatten()
}
fn s(v: &Value) -> String {
    v.as_str().map(|x| x.to_string()).unwrap_or_else(|| if v.is_null() { String::new() } else { v.to_string() })
}

fn apply_k7(state: &AppState, d: &Value) {
    let c = state.db.lock().unwrap();
    if let Some(set) = d["settings"].as_object() {
        for (k, v) in set {
            if PORTABLE_SETTINGS.contains(&k.as_str()) {
                let _ = crate::db::set_setting(&c, k, &s(v));
            }
        }
    }
    for p in d["podcasts"].as_array().cloned().unwrap_or_default() {
        let _ = c.execute(
            "INSERT OR IGNORE INTO podcasts(feed_url,title,keep,auto_download) VALUES(?1,?2,?3,?4)",
            params![s(&p[0]), s(&p[1]), p[2].as_i64().unwrap_or(3), p[3].as_i64().unwrap_or(1)],
        );
    }
    for pl in d["playlists"].as_array().cloned().unwrap_or_default() {
        let name = s(&pl["name"]);
        let rules = pl["rules"].as_str().map(|x| x.to_string());
        let id: i64 = match c.query_row("SELECT id FROM playlists WHERE name=?1", params![name], |r| r.get(0)).optional().ok().flatten() {
            Some(id) => id,
            None => {
                let _ = c.execute("INSERT INTO playlists(name,created,rules) VALUES(?1,?2,?3)", params![name, now(), rules]);
                c.last_insert_rowid()
            }
        };
        if rules.is_some() {
            let _ = c.execute("UPDATE playlists SET rules=?2 WHERE id=?1", params![id, rules]);
            continue;
        }
        let ids: Vec<i64> = pl["items"].as_array().cloned().unwrap_or_default().iter().filter_map(|it| track_by(&c, &s(&it[0]), &s(&it[1]), &s(&it[2]))).collect();
        if !ids.is_empty() {
            let _ = c.execute("DELETE FROM playlist_items WHERE playlist_id=?1", params![id]);
            for (i, t) in ids.iter().enumerate() {
                let _ = c.execute("INSERT INTO playlist_items(playlist_id,track_id,pos) VALUES(?1,?2,?3)", params![id, t, i as i64]);
            }
        }
    }
    // perfis: casados pelo id do player (device_uuid); a seleção do perfil vem da nuvem
    let mut map = std::collections::HashMap::new();
    for p in d["profiles"].as_array().cloned().unwrap_or_default() {
        let remote_id = p[0].as_i64().unwrap_or(0);
        let uuid = p[2].as_str().map(|x| x.to_string());
        let local: Option<i64> = match &uuid {
            Some(u) => c.query_row("SELECT id FROM profiles WHERE device_uuid=?1", params![u], |r| r.get(0)).optional().ok().flatten(),
            None => c
                .query_row("SELECT id FROM profiles WHERE device_uuid IS NULL AND name=?1", params![s(&p[1])], |r| r.get(0))
                .optional()
                .ok()
                .flatten()
                // o perfil inicial (ainda sem player) é o mesmo em todo computador
                .or_else(|| if remote_id == 1 { c.query_row("SELECT id FROM profiles WHERE id=1 AND device_uuid IS NULL", [], |r| r.get(0)).optional().ok().flatten() } else { None }),
        };
        let id = local.unwrap_or_else(|| {
            let _ = c.execute("INSERT INTO profiles(name,device_uuid,model,created) VALUES(?1,?2,?3,?4)", params![s(&p[1]), uuid, s(&p[3]), now()]);
            c.last_insert_rowid()
        });
        let _ = c.execute("UPDATE profiles SET name=?2 WHERE id=?1", params![id, s(&p[1])]);
        map.insert(remote_id.to_string(), id);
    }
    if let Some(sel) = d["selections"].as_object() {
        for (rid, v) in sel {
            let Some(pid) = map.get(rid) else { continue };
            for t in ["sync_albums_p", "sync_playlists_p", "sync_podcasts_p", "sync_books_p"] {
                let _ = c.execute(&format!("DELETE FROM {t} WHERE profile_id=?1"), params![pid]);
            }
            for a in v["albums"].as_array().cloned().unwrap_or_default() {
                let key = crate::library::album_key(&s(&a[0]), &s(&a[1]));
                let _ = c.execute("INSERT OR IGNORE INTO sync_albums_p(profile_id,album_key) VALUES(?1,?2)", params![pid, key]);
            }
            for n in v["playlists"].as_array().cloned().unwrap_or_default() {
                let _ = c.execute("INSERT OR IGNORE INTO sync_playlists_p(profile_id,playlist_id) SELECT ?1,id FROM playlists WHERE name=?2", params![pid, s(&n[0])]);
            }
            for f in v["podcasts"].as_array().cloned().unwrap_or_default() {
                let _ = c.execute("INSERT OR IGNORE INTO sync_podcasts_p(profile_id,podcast_id) SELECT ?1,id FROM podcasts WHERE feed_url=?2", params![pid, s(&f[0])]);
            }
            for b in v["books"].as_array().cloned().unwrap_or_default() {
                let _ = c.execute(
                    "INSERT OR IGNORE INTO sync_books_p(profile_id,book_id) SELECT ?1,id FROM audiobooks WHERE lower(author)=lower(?2) AND lower(title)=lower(?3)",
                    params![pid, s(&b[0]), s(&b[1])],
                );
            }
        }
    }
}

fn apply_stats(state: &AppState, d: &Value) -> usize {
    let c = state.db.lock().unwrap();
    let mut n = 0;
    for r in d["scrobbles"].as_array().cloned().unwrap_or_default() {
        n += c
            .execute(
                "INSERT OR IGNORE INTO scrobbles(artist,title,album,duration_s,ts,source,status,message) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                params![s(&r[0]), s(&r[1]), s(&r[2]), r[3].as_i64().unwrap_or(0), r[4].as_i64().unwrap_or(0), s(&r[5]), r[6].as_i64().unwrap_or(0), s(&r[7])],
            )
            .unwrap_or(0);
        // enviado por outro computador? fica enviado aqui também
        if r[6].as_i64() == Some(1) {
            let _ = c.execute("UPDATE scrobbles SET status=1 WHERE ts=?1 AND artist=?2 AND title=?3", params![r[4].as_i64().unwrap_or(0), s(&r[0]), s(&r[1])]);
        }
    }
    for r in d["ratings"].as_array().cloned().unwrap_or_default() {
        if let Some(id) = track_by(&c, &s(&r[0]), &s(&r[1]), &s(&r[2])) {
            let _ = c.execute("UPDATE tracks SET rating=?2 WHERE id=?1 AND rating=0", params![id, r[3].as_i64().unwrap_or(0)]);
        }
    }
    for f in d["favorites"].as_array().cloned().unwrap_or_default() {
        let key = crate::library::album_key(&s(&f[0]), &s(&f[1]));
        let _ = c.execute("INSERT OR IGNORE INTO favorites(album_key,since) VALUES(?1,?2)", params![key, f[2].as_i64().unwrap_or(0)]);
    }
    n
}

async fn pull(state: &AppState, bucket: &str) -> Res<(i64, Option<Value>)> {
    let (code, v) = api(state, "pull", &format!("&bucket={bucket}"), None).await?;
    if code != 200 {
        return Err(api_err(&v));
    }
    Ok((v["version"].as_i64().unwrap_or(0), v.get("data").cloned().filter(|d| !d.is_null())))
}

async fn push(state: &AppState, bucket: &str, data: Value, base: Option<i64>) -> Res<i64> {
    let mut body = json!({"bucket": bucket, "data": data, "device": device_name()});
    if let Some(b) = base {
        body["base_version"] = json!(b);
    }
    let (code, v) = api(state, "push", "", Some(body)).await?;
    if code == 409 {
        return Err("conflict".into());
    }
    if code != 200 {
        return Err(api_err(&v));
    }
    Ok(v["version"].as_i64().unwrap_or(0))
}

#[derive(Serialize, Default)]
pub struct CloudResult {
    pub pulled_k7: bool,
    pub new_plays: usize,
    pub pushed: Vec<String>,
}

/// Sincroniza com a conta: traz o que mudou na nuvem (perfis/ajustes, estatísticas),
/// junta com o daqui e envia de volta (incluindo os dados do Echo conectado).
#[tauri::command]
pub async fn cloud_sync(state: State<'_, AppState>, upload: bool) -> Res<CloudResult> {
    if get(&state, "cloud_token").is_none() {
        return Err("Entre na sua conta K7 Nuvem em Ajustes → Conta.".into());
    }
    let mut res = CloudResult::default();
    // perfis e ajustes: se outro computador mandou uma versão mais nova, aplica aqui
    let known: i64 = get(&state, "cloud_ver_k7").and_then(|v| v.parse().ok()).unwrap_or(0);
    let (ver, data) = pull(&state, "k7").await?;
    if ver > known {
        if let Some(d) = data {
            apply_k7(&state, &d);
            res.pulled_k7 = true;
        }
        set(&state, "cloud_ver_k7", &ver.to_string());
    }
    // estatísticas: sempre a união das duas
    let (_, st) = pull(&state, "stats").await?;
    if let Some(d) = st {
        res.new_plays = apply_stats(&state, &d);
    }
    if upload {
        let base: i64 = get(&state, "cloud_ver_k7").and_then(|v| v.parse().ok()).unwrap_or(0);
        match push(&state, "k7", export_k7(&state), Some(base)).await {
            Ok(v) => set(&state, "cloud_ver_k7", &v.to_string()),
            Err(e) if e == "conflict" => {
                let (ver, data) = pull(&state, "k7").await?;
                if let Some(d) = data {
                    apply_k7(&state, &d);
                }
                let v = push(&state, "k7", export_k7(&state), Some(ver)).await?;
                set(&state, "cloud_ver_k7", &v.to_string());
            }
            Err(e) => return Err(e),
        }
        res.pushed.push("Perfis e ajustes".into());
        push(&state, "stats", export_stats(&state), None).await?;
        res.pushed.push("Estatísticas e notas".into());
        let (_, prev) = pull(&state, "echo").await.unwrap_or((0, None));
        if let Some(e) = export_echo(&state, prev) {
            push(&state, "echo", e, None).await?;
            res.pushed.push("Dados do Echo".into());
        }
    }
    set(&state, "cloud_last_sync", &chrono::Local::now().format("%d/%m/%Y %H:%M").to_string());
    Ok(res)
}

#[derive(Serialize)]
pub struct EchoCopy {
    pub uuid: String,
    pub name: String,
    pub model: String,
    pub firmware: Option<String>,
    pub updated: i64,
    pub files: usize,
}

#[tauri::command]
pub async fn cloud_echo_list(state: State<'_, AppState>) -> Res<Vec<EchoCopy>> {
    let (_, d) = pull(&state, "echo").await?;
    let mut v = Vec::new();
    if let Some(devs) = d.and_then(|d| d["devices"].as_object().cloned()) {
        for (uuid, x) in devs {
            v.push(EchoCopy {
                uuid,
                name: s(&x["name"]),
                model: s(&x["model"]),
                firmware: x["firmware"].as_str().map(|s| s.to_string()),
                updated: x["updated"].as_i64().unwrap_or(0),
                files: x["files"].as_array().map(|a| a.len()).unwrap_or(0),
            });
        }
    }
    Ok(v)
}

/// Grava no Echo conectado a cópia guardada na nuvem (faz backup local antes).
#[tauri::command]
pub async fn cloud_echo_restore(state: State<'_, AppState>, uuid: String) -> Res<usize> {
    use base64::Engine;
    let card = crate::device::detect(&state).card.ok_or("Conecte o Echo.")?;
    let (_, d) = pull(&state, "echo").await?;
    let files = d.and_then(|d| d["devices"][&uuid]["files"].as_array().cloned()).ok_or("Cópia não encontrada.")?;
    let _ = crate::backup::backup_device(state.clone());
    let root = Path::new(&card.root);
    let mut n = 0;
    for f in files {
        let rel = s(&f["rel"]);
        if rel.contains("..") || rel.starts_with('/') {
            continue;
        }
        if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(s(&f["b64"])) {
            let dest = root.join(&rel);
            if let Some(p) = dest.parent() {
                let _ = std::fs::create_dir_all(p);
            }
            if std::fs::write(dest, bytes).is_ok() {
                n += 1;
            }
        }
    }
    Ok(n)
}
