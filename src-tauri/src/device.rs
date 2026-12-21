use crate::util::*;
use crate::AppState;
use serde::Serialize;
use std::path::{Path, PathBuf};
use sysinfo::Disks;
use tauri::State;

#[derive(Serialize, Clone)]
pub struct Drive {
    pub root: String,
    pub label: String,
    pub total: u64,
    pub free: u64,
}

#[derive(Serialize, Clone)]
pub struct DeviceInfo {
    pub card: Option<Drive>,
    pub internal: Option<Drive>,
    pub echopod: bool,
    pub model: Option<String>,
    pub candidates: Vec<Drive>,
    pub manual: bool,
    /// versão do EchoPod gravada pelo próprio player em /.echo/scan.bin
    pub firmware: Option<String>,
    pub profile: Option<String>,
}

/// Lê a versão do firmware que o Echo gravou no scan.bin (bytes 16 a 31, texto).
pub fn firmware_version(card: &Path) -> Option<String> {
    let d = std::fs::read(card.join(".echo").join("scan.bin")).ok()?;
    if d.len() < 32 || &d[..4] != b"MESC" {
        return None;
    }
    let raw: Vec<u8> = d[16..32].iter().copied().take_while(|b| *b != 0).collect();
    let v = String::from_utf8_lossy(&raw).trim().to_string();
    (!v.is_empty() && v.chars().any(|c| c.is_ascii_digit())).then_some(v)
}

const INTERNAL_LABEL: &str = "ECHO MINI";

fn label_of(d: &sysinfo::Disk) -> String {
    let name = d.name().to_string_lossy().to_string();
    let mp = d.mount_point();
    let base = mp.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    if name.is_empty() || name.starts_with("/dev/") {
        if base.is_empty() { mp.to_string_lossy().to_string() } else { base }
    } else {
        name
    }
}

fn drive_of(d: &sysinfo::Disk) -> Drive {
    Drive {
        root: d.mount_point().to_string_lossy().to_string(),
        label: label_of(d),
        total: d.total_space(),
        free: d.available_space(),
    }
}

fn drive_at(root: &Path) -> Option<Drive> {
    let disks = Disks::new_with_refreshed_list();
    // o disco com o ponto de montagem mais longo que contém o caminho
    disks
        .list()
        .iter()
        .filter(|d| root.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().as_os_str().len())
        .map(|d| {
            let mut dr = drive_of(d);
            dr.root = root.to_string_lossy().to_string();
            if d.mount_point() != root {
                dr.label = root.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or(dr.label);
            }
            dr
        })
}

fn is_system_mount(p: &Path) -> bool {
    let s = p.to_string_lossy();
    s == "/" || s.starts_with("/boot") || s.starts_with("/snap") || s.starts_with("/System")
        || s == "/home" || s.starts_with("/var") || s.starts_with("/usr") || s.starts_with("/private")
        || s.eq_ignore_ascii_case("C:\\")
}

pub fn detect(state: &AppState) -> DeviceInfo {
    let manual_card = {
        let conn = state.db.lock().unwrap();
        crate::db::get_setting(&conn, "card_path").filter(|p| Path::new(p).is_dir())
    };
    let disks = Disks::new_with_refreshed_list();
    let mut internal = None;
    let mut card = None;
    let mut candidates = Vec::new();
    for d in disks.list() {
        let mp = d.mount_point();
        if is_system_mount(mp) { continue; }
        let label = label_of(d);
        if label.eq_ignore_ascii_case(INTERNAL_LABEL) {
            internal = Some(drive_of(d));
            continue;
        }
        if mp.join(".echo").is_dir() && card.is_none() {
            card = Some(drive_of(d));
        }
        if d.is_removable() || mp.join(".echo").is_dir() {
            candidates.push(drive_of(d));
        }
    }
    let manual = manual_card.is_some();
    if let Some(p) = manual_card {
        card = drive_at(&PathBuf::from(p));
    }
    let echopod = card
        .as_ref()
        .map(|c| Path::new(&c.root).join(".echo").is_dir())
        .unwrap_or(false);
    let model = internal.as_ref().map(|i| {
        if i.total < 1_200_000_000 { "Echo Mini 512 MB".to_string() } else { "Echo Mini 8 GB".to_string() }
    });
    let firmware = card.as_ref().and_then(|c| firmware_version(Path::new(&c.root)));
    if let Some(c) = &card {
        crate::profiles::follow_card(state, Path::new(&c.root), model.as_deref().unwrap_or(""));
    }
    let profile = {
        let conn = state.db.lock().unwrap();
        let id = crate::profiles::active(&conn);
        conn.query_row("SELECT name FROM profiles WHERE id=?1", rusqlite::params![id], |r| r.get(0)).ok()
    };
    DeviceInfo { card, internal, echopod, model, candidates, manual, firmware, profile }
}

#[tauri::command]
pub fn detect_device(state: State<AppState>) -> DeviceInfo {
    detect(&state)
}

/// Define manualmente a pasta/unidade do cartão (vazio = automático).
#[tauri::command]
pub fn set_card_path(state: State<AppState>, path: Option<String>) -> Res<()> {
    let conn = state.db.lock().unwrap();
    match path.filter(|p| !p.trim().is_empty()) {
        Some(p) => crate::db::set_setting(&conn, "card_path", &p).map_err(err),
        None => {
            conn.execute("DELETE FROM settings WHERE key='card_path'", []).map_err(err)?;
            Ok(())
        }
    }
}

// ---------- relógio do Echo ----------
// Mesmo registro que o echo-sync grava em /.echo/clock.bin: o player acerta o relógio
// com ele quando a sessão USB termina (ejetar ou desconectar).

const CLOCK_MAGIC: &[u8; 4] = b"ECLK";

pub fn clock_record(utc_seconds: u32, offset_minutes: i16) -> Vec<u8> {
    let mut b = Vec::with_capacity(20);
    b.extend_from_slice(CLOCK_MAGIC);
    b.push(1); // versão
    b.push(0);
    b.extend_from_slice(&0u16.to_le_bytes());
    b.extend_from_slice(&utc_seconds.to_le_bytes());
    b.extend_from_slice(&offset_minutes.to_le_bytes());
    b.extend_from_slice(&0u16.to_le_bytes());
    let check = crate::util::fnv1a(&b[..16]);
    b.extend_from_slice(&check.to_le_bytes());
    b
}

fn clock_text(utc_seconds: i64, offset_minutes: i64) -> String {
    let local = chrono::DateTime::from_timestamp(utc_seconds + offset_minutes * 60, 0).unwrap_or_default();
    let sign = if offset_minutes < 0 { '-' } else { '+' };
    format!("{} (UTC{sign}{:02}:{:02})", local.format("%d/%m/%Y %H:%M"), offset_minutes.abs() / 60, offset_minutes.abs() % 60)
}

#[derive(Serialize)]
pub struct ClockInfo {
    pub computer: String,
    pub pending: Option<String>,
}

#[tauri::command]
pub fn device_clock(state: State<AppState>) -> Res<ClockInfo> {
    let now = chrono::Local::now();
    let off = now.offset().local_minus_utc() as i64 / 60;
    let computer = clock_text(now.timestamp(), off);
    let pending = detect(&state).card.and_then(|c| {
        let d = std::fs::read(Path::new(&c.root).join(".echo").join("clock.bin")).ok()?;
        if d.len() < 20 || &d[..4] != CLOCK_MAGIC || crate::util::fnv1a(&d[..16]) != u32::from_le_bytes([d[16], d[17], d[18], d[19]]) {
            return None;
        }
        let utc = u32::from_le_bytes([d[8], d[9], d[10], d[11]]) as i64;
        let off = i16::from_le_bytes([d[12], d[13]]) as i64;
        Some(clock_text(utc, off))
    });
    Ok(ClockInfo { computer, pending })
}

/// Grava a hora do computador para o Echo. Ela vale quando o aparelho for ejetado.
#[tauri::command]
pub fn set_device_clock(state: State<AppState>) -> Res<String> {
    let card = detect(&state).card.ok_or("Conecte o Echo Mini (com o cartão) para acertar o relógio.")?;
    let echo = Path::new(&card.root).join(".echo");
    if !echo.is_dir() {
        return Err("Não achei a pasta .echo no cartão. Ligue o Echo com o EchoPod uma vez antes.".into());
    }
    let now = chrono::Local::now();
    let off = (now.offset().local_minus_utc() / 60) as i16;
    std::fs::write(echo.join("clock.bin"), clock_record(now.timestamp() as u32, off)).map_err(err)?;
    Ok(clock_text(now.timestamp(), off as i64))
}
