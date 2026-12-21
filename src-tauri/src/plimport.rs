//! Importa playlists de outros serviços a partir dos arquivos que eles exportam:
//! - Spotify: exportação de dados da conta (Playlist1.json / YourLibrary.json)
//! - Apple Music / iTunes: Library.xml ou playlist exportada (.xml, .txt)
//! - YouTube Music (antigo Google Music), Amazon Music, Deezer, Tidal…: CSV do Exportify,
//!   TuneMyMusic, Soundiiz ou do antigo Google Play Music (Takeout)
//! - .m3u / .m3u8 / .xspf de qualquer player
//! As músicas são procuradas na biblioteca do K7 por artista + título (álbum e duração desempatam).
use crate::util::*;
use crate::AppState;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use tauri::State;
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Item {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: i64,
    #[serde(default)]
    pub track_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Imported {
    pub name: String,
    pub source: String,
    pub items: Vec<Item>,
    pub matched: usize,
}

// ---------- normalização para comparar nomes ----------

pub fn norm(s: &str) -> String {
    let lower = s.to_lowercase();
    // tira o que costuma variar entre serviços: (feat. X), - Remastered 2011, [Live]…
    let mut cut = lower.as_str();
    for sep in [" (feat", " [feat", " feat.", " ft.", " - remaster", " - live", " - mono", " - stereo", " - single version", " - radio edit", " (remaster", " [remaster"] {
        if let Some(i) = cut.find(sep) {
            if i > 0 {
                cut = &cut[..i];
            }
        }
    }
    let no_acc: String = cut.nfd().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).collect();
    let s = no_acc.replace('&', " and ");
    let words: Vec<String> = s
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && *w != "the" && *w != "and" && *w != "e")
        .map(|w| w.to_string())
        .collect();
    words.join(" ")
}

fn first_artist(a: &str) -> String {
    let n = norm(a);
    for sep in [" feat ", " ft ", " x ", " with "] {
        if let Some(i) = n.find(sep) {
            return n[..i].to_string();
        }
    }
    n
}

// ---------- leitores ----------

fn read_text(path: &Path) -> Res<String> {
    let b = std::fs::read(path).map_err(err)?;
    // .txt do iTunes/Music vem em UTF-16
    if b.len() >= 2 && ((b[0] == 0xFF && b[1] == 0xFE) || (b[0] == 0xFE && b[1] == 0xFF)) {
        let le = b[0] == 0xFF;
        let u: Vec<u16> = b[2..].chunks_exact(2).map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).collect();
        return Ok(String::from_utf16_lossy(&u));
    }
    let s = String::from_utf8_lossy(&b).to_string();
    Ok(s.trim_start_matches('\u{feff}').to_string())
}

fn stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Playlist".into())
}

fn spotify_json(v: &serde_json::Value) -> Vec<Imported> {
    let mut out = Vec::new();
    for p in v["playlists"].as_array().cloned().unwrap_or_default() {
        let mut items = Vec::new();
        for it in p["items"].as_array().cloned().unwrap_or_default() {
            let t = &it["track"];
            if t.is_null() {
                continue; // episódios de podcast e arquivos locais
            }
            items.push(Item {
                title: t["trackName"].as_str().unwrap_or("").into(),
                artist: t["artistName"].as_str().unwrap_or("").into(),
                album: t["albumName"].as_str().unwrap_or("").into(),
                ..Default::default()
            });
        }
        out.push(Imported { name: p["name"].as_str().unwrap_or("Spotify").into(), source: "Spotify".into(), items, matched: 0 });
    }
    // YourLibrary.json: músicas curtidas
    if let Some(tracks) = v["tracks"].as_array() {
        let items: Vec<Item> = tracks
            .iter()
            .map(|t| Item { title: t["track"].as_str().unwrap_or("").into(), artist: t["artist"].as_str().unwrap_or("").into(), album: t["album"].as_str().unwrap_or("").into(), ..Default::default() })
            .collect();
        if !items.is_empty() {
            out.push(Imported { name: "Músicas Curtidas (Spotify)".into(), source: "Spotify".into(), items, matched: 0 });
        }
    }
    out
}

fn itunes_xml(path: &Path) -> Res<Vec<Imported>> {
    let v: plist::Value = plist::Value::from_file(path).map_err(|e| format!("XML do iTunes/Music inválido: {e}"))?;
    let root = v.as_dictionary().ok_or("XML sem dicionário")?;
    let mut tracks: HashMap<i64, Item> = HashMap::new();
    if let Some(td) = root.get("Tracks").and_then(|t| t.as_dictionary()) {
        for (_, t) in td {
            let Some(d) = t.as_dictionary() else { continue };
            let gs = |k: &str| d.get(k).and_then(|x| x.as_string()).unwrap_or("").to_string();
            let id = d.get("Track ID").and_then(|x| x.as_signed_integer()).unwrap_or(-1);
            let artist = if gs("Artist").is_empty() { gs("Album Artist") } else { gs("Artist") };
            tracks.insert(id, Item { title: gs("Name"), artist, album: gs("Album"), duration_ms: d.get("Total Time").and_then(|x| x.as_signed_integer()).unwrap_or(0), track_id: None });
        }
    }
    let mut out = Vec::new();
    for p in root.get("Playlists").and_then(|p| p.as_array()).cloned().unwrap_or_default() {
        let Some(d) = p.as_dictionary() else { continue };
        let name = d.get("Name").and_then(|x| x.as_string()).unwrap_or("Playlist").to_string();
        // pula as listas automáticas da biblioteca
        let special = ["Master", "Distinguished Kind", "Smart Info", "Folder", "Visible"];
        if d.get("Master").is_some() || d.get("Distinguished Kind").is_some() || d.get("Folder").and_then(|x| x.as_boolean()).unwrap_or(false) {
            continue;
        }
        let _ = special;
        let items: Vec<Item> = d
            .get("Playlist Items")
            .and_then(|x| x.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|it| it.as_dictionary()?.get("Track ID")?.as_signed_integer())
                    .filter_map(|id| tracks.get(&id).cloned())
                    .collect()
            })
            .unwrap_or_default();
        if !items.is_empty() {
            out.push(Imported { name, source: "Apple Music / iTunes".into(), items, matched: 0 });
        }
    }
    if out.is_empty() && !tracks.is_empty() {
        out.push(Imported { name: stem(path), source: "Apple Music / iTunes".into(), items: tracks.into_values().collect(), matched: 0 });
    }
    Ok(out)
}

/// .txt exportado pelo iTunes/Music (tabulado) ou CSV de Exportify, TuneMyMusic, Soundiiz, Google Play Music…
fn table(path: &Path, text: &str) -> Res<Vec<Imported>> {
    let first = text.lines().next().unwrap_or("");
    let delim = if first.contains('\t') { b'\t' } else if first.matches(';').count() > first.matches(',').count() { b';' } else { b',' };
    let mut rd = csv::ReaderBuilder::new().delimiter(delim).flexible(true).from_reader(text.as_bytes());
    let headers: Vec<String> = rd.headers().map_err(err)?.iter().map(|h| h.trim().to_lowercase()).collect();
    let find = |names: &[&str]| headers.iter().position(|h| names.iter().any(|n| h == n));
    let t = find(&["track name", "title", "name", "nome", "song", "song name", "track", "título", "titulo", "música"]);
    let a = find(&["artist name(s)", "artist name", "artist", "artists", "artista", "artist(s)", "creator"]);
    let al = find(&["album name", "album", "álbum", "album title"]);
    let pl = find(&["playlist name", "playlist", "playlist title"]);
    let du = find(&["duration (ms)", "track duration (ms)", "duration_ms", "duration", "time", "tempo", "duração"]);
    let (Some(t), Some(a)) = (t, a) else {
        if headers.iter().any(|h| h.contains("video id")) {
            return Err("Este CSV do Google Takeout (YouTube Music) só traz o código dos vídeos, sem nome da música. Exporte a playlist pelo TuneMyMusic ou Soundiiz em CSV e importe esse arquivo.".into());
        }
        return Err("Não encontrei as colunas de título e artista neste arquivo.".into());
    };
    let source = if headers.iter().any(|h| h == "spotify id" || h == "track uri") {
        "Spotify (Exportify)"
    } else if delim == b'\t' {
        "Apple Music / iTunes"
    } else if headers.iter().any(|h| h == "isrc") {
        "CSV (TuneMyMusic / Soundiiz)"
    } else {
        "CSV"
    };
    let mut groups: BTreeMap<String, Vec<Item>> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    for rec in rd.records().flatten() {
        let g = |i: Option<usize>| i.and_then(|i| rec.get(i)).unwrap_or("").trim().to_string();
        let title = g(Some(t));
        if title.is_empty() {
            continue;
        }
        let dur = g(du);
        let duration_ms = if let Ok(n) = dur.parse::<i64>() {
            if delim == b'\t' { n * 1000 } else if n < 10_000 { n * 1000 } else { n }
        } else if let Some((m, s)) = dur.split_once(':') {
            m.parse::<i64>().unwrap_or(0) * 60_000 + s.parse::<i64>().unwrap_or(0) * 1000
        } else {
            0
        };
        // Exportify separa vários artistas com vírgula
        let artist = g(Some(a)).split([',', ';']).next().unwrap_or("").trim().to_string();
        let name = pl.map(|_| g(pl)).filter(|s| !s.is_empty()).unwrap_or_else(|| stem(path));
        if !groups.contains_key(&name) {
            order.push(name.clone());
        }
        groups.entry(name).or_default().push(Item { title, artist, album: g(al), duration_ms, track_id: None });
    }
    Ok(order.into_iter().map(|n| Imported { items: groups.remove(&n).unwrap_or_default(), name: n, source: source.into(), matched: 0 }).collect())
}

fn m3u(path: &Path, text: &str) -> Vec<Imported> {
    let mut items = Vec::new();
    let mut ext: Option<(i64, String)> = None;
    for line in text.lines().map(|l| l.trim()) {
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            let (d, info) = rest.split_once(',').unwrap_or(("0", rest));
            ext = Some((d.trim().parse::<i64>().unwrap_or(0) * 1000, info.trim().to_string()));
        } else if !line.is_empty() && !line.starts_with('#') {
            let file = line.replace('\\', "/");
            let fname = file.rsplit('/').next().unwrap_or(&file).to_string();
            let fstem = fname.rsplit_once('.').map(|x| x.0).unwrap_or(&fname).to_string();
            let (dur, info) = ext.take().unwrap_or((0, String::new()));
            let (artist, title) = match info.split_once(" - ") {
                Some((a, t)) => (a.to_string(), t.to_string()),
                None => {
                    // sem #EXTINF: usa pasta/arquivo (Artista/Álbum/01 Título.mp3)
                    let parts: Vec<&str> = file.split('/').collect();
                    let artist = if parts.len() >= 3 { parts[parts.len() - 3].to_string() } else { String::new() };
                    let t = fstem.trim_start_matches(|c: char| c.is_ascii_digit() || c == ' ' || c == '-' || c == '.' || c == '_').to_string();
                    (artist, if info.is_empty() { t } else { info })
                }
            };
            let album = file.split('/').rev().nth(1).unwrap_or("").to_string();
            items.push(Item { title, artist, album, duration_ms: dur, track_id: None });
        }
    }
    vec![Imported { name: stem(path), source: "M3U".into(), items, matched: 0 }]
}

fn xspf(path: &Path, text: &str) -> Vec<Imported> {
    let tag = |block: &str, t: &str| -> String {
        let open = format!("<{t}>");
        block.find(&open).and_then(|i| block[i + open.len()..].find(&format!("</{t}>")).map(|j| block[i + open.len()..i + open.len() + j].to_string())).map(|s| unxml(&s)).unwrap_or_default()
    };
    let name = text.find("<trackList>").map(|i| tag(&text[..i], "title")).filter(|s| !s.is_empty()).unwrap_or_else(|| stem(path));
    let items = text
        .split("<track>")
        .skip(1)
        .map(|b| Item { title: tag(b, "title"), artist: tag(b, "creator"), album: tag(b, "album"), duration_ms: tag(b, "duration").parse().unwrap_or(0), track_id: None })
        .filter(|i| !i.title.is_empty())
        .collect();
    vec![Imported { name, source: "XSPF".into(), items, matched: 0 }]
}
fn unxml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let Some(j) = tail.find(';').filter(|j| *j <= 10) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let ent = &tail[1..j];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
            _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &tail[j + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn parse_file(path: &Path) -> Res<Vec<Imported>> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "json" => {
            let v: serde_json::Value = serde_json::from_str(&read_text(path)?).map_err(|e| format!("JSON inválido: {e}"))?;
            let r = spotify_json(&v);
            if r.is_empty() {
                return Err("Este JSON não parece ser da exportação de dados do Spotify (Playlist1.json ou YourLibrary.json).".into());
            }
            Ok(r)
        }
        "xml" => itunes_xml(path),
        "m3u" | "m3u8" => Ok(m3u(path, &read_text(path)?)),
        "xspf" => Ok(xspf(path, &read_text(path)?)),
        "csv" | "txt" | "tsv" => table(path, &read_text(path)?),
        _ => Err(format!("Formato .{ext} não suportado.")),
    }
}

// ---------- casar com a biblioteca ----------

struct Lib {
    by_key: HashMap<(String, String), Vec<(i64, String, i64)>>,
    by_title: HashMap<String, Vec<(i64, String, String, i64)>>,
}

fn load_lib(state: &AppState) -> Lib {
    let conn = state.db.lock().unwrap();
    let mut lib = Lib { by_key: HashMap::new(), by_title: HashMap::new() };
    if let Ok(mut st) = conn.prepare("SELECT id,title,artist,album_artist,album,duration_ms FROM tracks") {
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, i64>(5)?)));
        if let Ok(rows) = rows {
            for (id, t, a, aa, al, d) in rows.flatten() {
                let nt = norm(&t);
                let nal = norm(&al);
                for art in [first_artist(&a), first_artist(&aa)] {
                    let e = lib.by_key.entry((art, nt.clone())).or_default();
                    if !e.iter().any(|x| x.0 == id) {
                        e.push((id, nal.clone(), d));
                    }
                }
                lib.by_title.entry(nt).or_default().push((id, norm(&a), nal, d));
            }
        }
    }
    lib
}

fn find(lib: &Lib, it: &Item) -> Option<i64> {
    let t = norm(&it.title);
    let a = first_artist(&it.artist);
    let al = norm(&it.album);
    let pick = |cands: &[(i64, String, i64)]| -> Option<i64> {
        cands
            .iter()
            .min_by_key(|(_, calb, d)| {
                let album_miss = if !al.is_empty() && *calb == al { 0 } else { 1 };
                let dur = if it.duration_ms > 0 && *d > 0 { (it.duration_ms - d).abs() / 1000 } else { 5 };
                (album_miss, dur)
            })
            .map(|c| c.0)
    };
    if let Some(c) = lib.by_key.get(&(a.clone(), t.clone())) {
        return pick(c);
    }
    // artista escrito de outro jeito ("The Beatles" × "Beatles", "A & B" × "A"): mesmo título e artista parecido
    if let Some(c) = lib.by_title.get(&t) {
        let close: Vec<(i64, String, i64)> = c
            .iter()
            .filter(|(_, ca, _, _)| !a.is_empty() && (ca.contains(&a) || a.contains(ca.as_str())))
            .map(|(id, _, alb, d)| (*id, alb.clone(), *d))
            .collect();
        if !close.is_empty() {
            return pick(&close);
        }
        // sem artista no arquivo: só aceita se o título for único e a duração bater
        if a.is_empty() && c.len() == 1 && (it.duration_ms == 0 || (it.duration_ms - c[0].3).abs() < 4000) {
            return Some(c[0].0);
        }
    }
    None
}

pub fn match_all(state: &AppState, lists: &mut [Imported]) {
    let lib = load_lib(state);
    for l in lists.iter_mut() {
        let mut n = 0;
        for it in l.items.iter_mut() {
            it.track_id = find(&lib, it);
            if it.track_id.is_some() {
                n += 1;
            }
        }
        l.matched = n;
    }
}

#[tauri::command]
pub fn playlist_import_preview(state: State<AppState>, paths: Vec<String>) -> Res<Vec<Imported>> {
    let mut all = Vec::new();
    let mut errors = Vec::new();
    for p in &paths {
        match parse_file(Path::new(p)) {
            Ok(mut v) => all.append(&mut v),
            Err(e) => errors.push(format!("{}: {e}", Path::new(p).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default())),
        }
    }
    if all.is_empty() {
        return Err(errors.join("\n"));
    }
    match_all(&state, &mut all);
    Ok(all)
}

#[derive(Deserialize)]
pub struct ToCreate {
    pub name: String,
    pub track_ids: Vec<i64>,
}

/// Cria as playlists escolhidas. Nome repetido ganha " (2)", " (3)"…
#[tauri::command]
pub fn playlist_import_apply(state: State<AppState>, lists: Vec<ToCreate>) -> Res<Vec<i64>> {
    let mut conn = state.db.lock().unwrap();
    let tx = conn.transaction().map_err(err)?;
    let mut ids = Vec::new();
    for l in lists {
        let base = l.name.trim().to_string();
        let base = if base.is_empty() { "Playlist importada".to_string() } else { base };
        let mut name = base.clone();
        let mut i = 2;
        while tx.query_row("SELECT 1 FROM playlists WHERE name=?1", [&name], |_| Ok(())).is_ok() {
            name = format!("{base} ({i})");
            i += 1;
        }
        tx.execute("INSERT INTO playlists(name,created) VALUES(?1,?2)", rusqlite::params![name, now()]).map_err(err)?;
        let id = tx.last_insert_rowid();
        let mut seen = std::collections::HashSet::new();
        for (pos, t) in l.track_ids.iter().filter(|t| seen.insert(**t)).enumerate() {
            tx.execute("INSERT INTO playlist_items(playlist_id,track_id,pos) VALUES(?1,?2,?3)", rusqlite::params![id, t, pos as i64]).map_err(err)?;
        }
        ids.push(id);
    }
    tx.commit().map_err(err)?;
    Ok(ids)
}

/// Salva a lista do que não foi encontrado na biblioteca (para comprar/baixar depois).
#[tauri::command]
pub fn playlist_import_missing(path: String, lists: Vec<Imported>) -> Res<usize> {
    let mut out = String::new();
    let mut n = 0;
    for l in lists {
        let miss: Vec<&Item> = l.items.iter().filter(|i| i.track_id.is_none()).collect();
        if miss.is_empty() {
            continue;
        }
        out.push_str(&format!("# {} ({})\n", l.name, l.source));
        for i in miss {
            out.push_str(&format!("{} — {}{}\n", i.artist, i.title, if i.album.is_empty() { String::new() } else { format!(" ({})", i.album) }));
            n += 1;
        }
        out.push('\n');
    }
    std::fs::write(path, out).map_err(err)?;
    Ok(n)
}
