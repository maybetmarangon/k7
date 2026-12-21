//! ReplayGain 2.0: mede a loudness (EBU R128, alvo -18 LUFS) de cada faixa e do álbum
//! e grava REPLAYGAIN_TRACK_GAIN/PEAK e REPLAYGAIN_ALBUM_GAIN/PEAK, que o EchoPod lê
//! (Ajustes → Som → ReplayGain). O áudio não é alterado, só as tags.
use crate::util::*;
use crate::AppState;
use ebur128::{EbuR128, Mode};
use lofty::config::WriteOptions;
use lofty::file::TaggedFileExt;
use lofty::tag::{ItemKey, Tag, TagExt};
use rusqlite::params;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use tauri::{Emitter, State};

const TARGET: f64 = -18.0;

struct Measured {
    meter: EbuR128,
    peak: f64,
}

fn measure(path: &Path) -> Result<Measured, String> {
    let file = std::fs::File::open(path).map_err(err)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(e) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(e);
    }
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|e| format!("formato não suportado ({e})"))?;
    let mut format = probed.format;
    let track = format.default_track().ok_or("sem faixa de áudio")?.clone();
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("codec não suportado ({e})"))?;
    let channels = track.codec_params.channels.map(|c| c.count()).unwrap_or(2) as u32;
    let rate = track.codec_params.sample_rate.ok_or("taxa de amostragem desconhecida")?;
    let mut meter = EbuR128::new(channels, rate, Mode::I | Mode::SAMPLE_PEAK).map_err(|e| format!("{e:?}"))?;
    let mut buf: Option<SampleBuffer<f32>> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(_) => break,
        };
        if packet.track_id() != track.id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(symphonia::core::errors::Error::DecodeError(_)) => continue,
            Err(_) => break,
        };
        let spec = *decoded.spec();
        if buf.as_ref().map(|b| b.capacity() < decoded.capacity() * spec.channels.count()).unwrap_or(true) {
            buf = Some(SampleBuffer::new(decoded.capacity() as u64, spec));
        }
        let b = buf.as_mut().unwrap();
        b.copy_interleaved_ref(decoded);
        meter.add_frames_f32(b.samples()).map_err(|e| format!("{e:?}"))?;
    }
    let mut peak = 0f64;
    for ch in 0..channels {
        peak = peak.max(meter.sample_peak(ch).unwrap_or(0.0));
    }
    Ok(Measured { meter, peak })
}

fn write_rg(path: &Path, tg: f64, tp: f64, ag: f64, ap: f64) -> Res<()> {
    let mut f = lofty::read_from_path(path).map_err(err)?;
    if f.primary_tag().is_none() {
        let tt = f.primary_tag_type();
        f.insert_tag(Tag::new(tt));
    }
    let tag = f.primary_tag_mut().unwrap();
    tag.insert_text(ItemKey::ReplayGainTrackGain, format!("{tg:.2} dB"));
    tag.insert_text(ItemKey::ReplayGainTrackPeak, format!("{tp:.6}"));
    tag.insert_text(ItemKey::ReplayGainAlbumGain, format!("{ag:.2} dB"));
    tag.insert_text(ItemKey::ReplayGainAlbumPeak, format!("{ap:.6}"));
    tag.save_to_path(path, WriteOptions::default()).map_err(|e| format!("não consegui gravar: {e}"))
}

#[derive(Serialize, Clone)]
struct Progress {
    done: usize,
    total: usize,
    current: String,
}

#[derive(Serialize, Default)]
pub struct RgResult {
    pub tracks: usize,
    pub albums: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
}

/// Mede e grava o ReplayGain. `album_keys` vazio = biblioteca toda; `only_missing` pula
/// as músicas que já têm ReplayGain.
#[tauri::command]
pub async fn replaygain_scan<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: State<'_, AppState>,
    album_keys: Vec<String>,
    only_missing: bool,
) -> Res<RgResult> {
    let rows: Vec<(i64, String, String, String, i64)> = {
        let conn = state.db.lock().unwrap();
        let mut st = conn.prepare("SELECT id,path,album_key,format,has_rg FROM tracks ORDER BY album_key, disc, number").map_err(err)?;
        let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).map_err(err)?.flatten().collect();
        v
    };
    let mut albums: BTreeMap<String, Vec<(i64, String, String)>> = BTreeMap::new();
    for (id, path, key, fmt, has) in rows {
        if !album_keys.is_empty() && !album_keys.contains(&key) {
            continue;
        }
        albums.entry(key).or_default().push((id, path, fmt));
        let _ = has;
    }
    if only_missing {
        let conn = state.db.lock().unwrap();
        albums.retain(|_, tr| {
            tr.iter().any(|(id, _, _)| {
                conn.query_row("SELECT has_rg FROM tracks WHERE id=?1", params![id], |r| r.get::<_, i64>(0)).unwrap_or(0) == 0
            })
        });
    }
    let total: usize = albums.values().map(|v| v.len()).sum();
    let db = state.db.clone();
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut res = RgResult::default();
        let mut done = 0;
        for (_, tracks) in albums {
            let mut measured: Vec<(i64, String, Measured)> = Vec::new();
            for (id, path, fmt) in tracks {
                done += 1;
                let name = Path::new(&path).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                let _ = app2.emit("rg-progress", Progress { done, total, current: name.clone() });
                if fmt == "opus" || fmt == "ogg" || fmt == "wma" || fmt == "ape" {
                    res.skipped += 1;
                    continue;
                }
                match measure(Path::new(&path)) {
                    // faixa silenciosa (ou curta demais): não há loudness para medir
                    Ok(m) if !m.meter.loudness_global().map(f64::is_finite).unwrap_or(false) => {
                        res.skipped += 1;
                    }
                    Ok(m) => measured.push((id, path, m)),
                    Err(e) => res.errors.push(format!("{name}: {e}")),
                }
            }
            if measured.is_empty() {
                continue;
            }
            let album_loud = EbuR128::loudness_global_multiple(measured.iter().map(|(_, _, m)| &m.meter)).ok().filter(|v| v.is_finite()).unwrap_or(TARGET);
            let album_peak = measured.iter().map(|(_, _, m)| m.peak).fold(0.0, f64::max);
            let ag = TARGET - album_loud;
            for (id, path, m) in &measured {
                let tl = m.meter.loudness_global().unwrap_or(TARGET);
                let p = Path::new(path);
                match write_rg(p, TARGET - tl, m.peak, ag, album_peak) {
                    Ok(_) => {
                        res.tracks += 1;
                        let conn = db.lock().unwrap();
                        let _ = conn.execute(
                            "UPDATE tracks SET has_rg=1, size=?2, mtime=?3 WHERE id=?1",
                            params![id, std::fs::metadata(p).map(|m| m.len() as i64).unwrap_or(0), mtime_secs(p)],
                        );
                    }
                    Err(e) => res.errors.push(e),
                }
            }
            res.albums += 1;
        }
        let _ = app2.emit("rg-progress", Progress { done: total, total, current: String::new() });
        res
    })
    .await
    .map_err(err)
}

/// Lê o ReplayGain gravado (para a janela de informações).
pub fn read_rg(path: &Path) -> Option<String> {
    let f = lofty::read_from_path(path).ok()?;
    let t = f.primary_tag().or_else(|| f.first_tag())?;
    let tg = t.get_string(&ItemKey::ReplayGainTrackGain)?;
    let ag = t.get_string(&ItemKey::ReplayGainAlbumGain).unwrap_or("—");
    Some(format!("faixa {tg} · álbum {ag}"))
}
