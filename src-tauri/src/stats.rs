//! Estatísticas de escuta, a partir do histórico (Echo + K7).
use crate::util::*;
use crate::AppState;
use rusqlite::params;
use serde::Serialize;
use tauri::State;

#[derive(Serialize)]
pub struct Row {
    pub label: String,
    pub sub: String,
    pub plays: i64,
    pub album_key: Option<String>,
}

#[derive(Serialize)]
pub struct Stats {
    pub plays: i64,
    pub minutes: i64,
    pub artists: i64,
    pub first: i64,
    pub top_artists: Vec<Row>,
    pub top_albums: Vec<Row>,
    pub top_tracks: Vec<Row>,
    pub by_month: Vec<(String, i64)>,
    pub by_hour: Vec<i64>,
    pub by_weekday: Vec<i64>,
    pub from_echo: i64,
    pub from_k7: i64,
}

#[tauri::command]
pub fn listening_stats(state: State<AppState>, days: Option<i64>) -> Res<Stats> {
    let conn = state.db.lock().unwrap();
    let since = days.map(|d| now() - d * 86400).unwrap_or(0);
    let one = |sql: &str| -> i64 { conn.query_row(sql, params![since], |r| r.get(0)).unwrap_or(0) };
    let rows = |sql: &str| -> Vec<Row> {
        conn.prepare(sql)
            .and_then(|mut st| {
                st.query_map(params![since], |r| Ok(Row { label: r.get(0)?, sub: r.get(1)?, plays: r.get(2)?, album_key: r.get(3).ok() }))
                    .map(|x| x.flatten().collect())
            })
            .unwrap_or_default()
    };
    let mut by_hour = vec![0; 24];
    let mut by_weekday = vec![0; 7];
    let off = chrono::Local::now().offset().local_minus_utc() as i64;
    if let Ok(mut st) = conn.prepare("SELECT ts FROM scrobbles WHERE ts>=?1") {
        if let Ok(it) = st.query_map(params![since], |r| r.get::<_, i64>(0)) {
            for ts in it.flatten() {
                let l = ts + off;
                by_hour[((l % 86400) / 3600) as usize] += 1;
                by_weekday[(((l / 86400) + 4) % 7) as usize] += 1; // 1/1/1970 foi quinta
            }
        }
    }
    let by_month: Vec<(String, i64)> = conn
        .prepare("SELECT strftime('%Y-%m', ts, 'unixepoch', 'localtime') m, COUNT(*) FROM scrobbles WHERE ts>=?1 GROUP BY m ORDER BY m DESC LIMIT 12")
        .and_then(|mut st| st.query_map(params![since], |r| Ok((r.get(0)?, r.get(1)?))).map(|x| x.flatten().collect()))
        .unwrap_or_default();
    Ok(Stats {
        plays: one("SELECT COUNT(*) FROM scrobbles WHERE ts>=?1"),
        minutes: one("SELECT COALESCE(SUM(duration_s),0)/60 FROM scrobbles WHERE ts>=?1"),
        artists: one("SELECT COUNT(DISTINCT lower(artist)) FROM scrobbles WHERE ts>=?1"),
        first: one("SELECT COALESCE(MIN(ts),0) FROM scrobbles WHERE ts>=?1"),
        from_echo: one("SELECT COUNT(*) FROM scrobbles WHERE ts>=?1 AND source='echo'"),
        from_k7: one("SELECT COUNT(*) FROM scrobbles WHERE ts>=?1 AND source<>'echo'"),
        top_artists: rows("SELECT MIN(artist), '', COUNT(*) c, NULL FROM scrobbles WHERE ts>=?1 GROUP BY lower(artist) ORDER BY c DESC LIMIT 10"),
        top_albums: rows(
            "SELECT MIN(s.album), MIN(s.artist), COUNT(*) c,
                    (SELECT t.album_key FROM tracks t WHERE lower(t.album)=lower(s.album) LIMIT 1)
             FROM scrobbles s WHERE s.ts>=?1 AND s.album<>'' GROUP BY lower(s.album), lower(s.artist) ORDER BY c DESC LIMIT 10",
        ),
        top_tracks: rows("SELECT MIN(title), MIN(artist), COUNT(*) c, NULL FROM scrobbles WHERE ts>=?1 GROUP BY lower(artist), lower(title) ORDER BY c DESC LIMIT 15"),
        by_month: by_month.into_iter().rev().collect(),
        by_hour,
        by_weekday,
    })
}
