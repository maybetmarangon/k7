//! K7 — companion do Snowsky Echo Mini com firmware EchoPod.
//! Idealizado por tmarangon (tmarangon.com).

mod audiobooks;
mod backup;
mod cloud;
mod errlog;
mod plimport;
mod db;
mod device;
mod device_scan;
mod favorites;
mod firmware;
mod importer;
mod lastfm;
mod library;
mod lrclib;
mod musicbrainz;
mod playlists;
mod podcasts;
mod profiles;
mod replaygain;
mod stats;
mod sync;
mod tags;
mod themes;
mod util;
mod watcher;

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use tauri::Manager;

pub struct AppState {
    pub db: Arc<Mutex<rusqlite::Connection>>,
    pub data_dir: PathBuf,
    pub syncing: AtomicBool,
    pub watcher: Mutex<Option<notify::RecommendedWatcher>>,
}

const OPTIONS: &[&str] = &["onboarded", "error_reports_auto", "auto_sync", "auto_lyrics", "favorites_to_echo", "lang", "watch_folders", "import_folder", "rg_before_sync"];

#[tauri::command]
fn get_options(state: tauri::State<AppState>) -> std::collections::HashMap<String, String> {
    let c = state.db.lock().unwrap();
    OPTIONS.iter().filter_map(|k| db::get_setting(&c, k).map(|v| (k.to_string(), v))).collect()
}

#[tauri::command]
fn set_option(state: tauri::State<AppState>, key: String, value: String) -> Result<(), String> {
    if !OPTIONS.contains(&key.as_str()) {
        return Err("opção desconhecida".into());
    }
    let c = state.db.lock().unwrap();
    db::set_setting(&c, &key, &value).map_err(|e| e.to_string())
}

/// Músicas que entraram na biblioteca desde `since` (segundos) e ainda não têm letra.
#[tauri::command]
fn new_without_lyrics(state: tauri::State<AppState>, since: i64) -> Vec<i64> {
    let c = state.db.lock().unwrap();
    c.prepare("SELECT id FROM tracks WHERE added>=?1 AND lyrics=0 AND device_ok=1")
        .and_then(|mut st| st.query_map([since], |r| r.get(0)).map(|it| it.flatten().collect()))
        .unwrap_or_default()
}

#[tauri::command]
fn app_info(state: tauri::State<AppState>) -> serde_json::Value {
    serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "data_dir": state.data_dir.to_string_lossy(),
        "credit": "idealizado por tmarangon",
        "site": "https://tmarangon.com",
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            errlog::init(&data_dir);
            let conn = db::open(&data_dir.join("k7.db"))?;
            app.manage(AppState {
                db: Arc::new(Mutex::new(conn)),
                data_dir,
                syncing: AtomicBool::new(false),
                watcher: Mutex::new(None),
            });
            watcher::start(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            app_info,
            get_options,
            set_option,
            new_without_lyrics,
            library::get_library_folders,
            library::set_library_folders,
            library::scan_library,
            library::list_albums,
            library::list_tracks,
            library::album_cover,
            playlists::list_playlists,
            playlists::create_playlist,
            playlists::rename_playlist,
            playlists::delete_playlist,
            playlists::playlist_tracks,
            playlists::add_to_playlist,
            playlists::set_playlist_order,
            podcasts::subscribe_podcast,
            podcasts::refresh_podcasts,
            podcasts::download_episode,
            podcasts::delete_episode_download,
            podcasts::set_episode_played,
            podcasts::set_episode_position,
            podcasts::set_podcast_options,
            podcasts::unsubscribe_podcast,
            podcasts::list_podcasts,
            podcasts::list_episodes,
            device::detect_device,
            device::set_card_path,
            sync::set_sync_album,
            sync::set_sync_all_albums,
            sync::set_sync_playlist,
            sync::set_sync_podcast,
            sync::plan_sync,
            sync::run_sync,
            sync::device_content,
            themes::theme_gallery,
            themes::list_device_themes,
            themes::install_gallery_theme,
            themes::import_theme_file,
            themes::remove_device_theme,
            tags::track_info,
            tags::file_info,
            tags::save_tags,
            device_scan::scan_device,
            device_scan::device_scan_summary,
            device_scan::device_tracks,
            device_scan::device_albums,
            device_scan::device_playlists,
            device_scan::device_playlist_tracks,
            device_scan::eject_device,
            device::device_clock,
            device::set_device_clock,
            tags::get_lyrics,
            tags::save_lyrics,
            tags::cover_data,
            tags::set_cover,
            audiobooks::get_audiobook_folder,
            audiobooks::set_audiobook_folder,
            audiobooks::scan_audiobooks,
            audiobooks::list_audiobooks,
            audiobooks::set_sync_book,
            audiobooks::book_chapters,
            lastfm::lastfm_status,
            lastfm::lastfm_set_keys,
            lastfm::lastfm_set_options,
            lastfm::lastfm_begin_auth,
            lastfm::lastfm_finish_auth,
            lastfm::lastfm_disconnect,
            lastfm::lastfm_import_device,
            lastfm::lastfm_submit,
            lastfm::lastfm_scrobble_app,
            lastfm::lastfm_now_playing,
            lastfm::list_scrobbles,
            sync::set_sync_missing_albums,
            playlists::save_smart_playlist,
            playlists::get_smart_rules,
            playlists::preview_smart,
            lrclib::lrclib_search,
            lrclib::lrclib_fetch_missing,
            lrclib::lrclib_apply,
            audiobooks::audiobook_progress,
            firmware::firmware_check,
            firmware::firmware_install,
            firmware::firmware_cancel,
            tags::save_tags_files,
            tags::set_cover_files,
            profiles::list_profiles,
            profiles::switch_profile,
            profiles::rename_profile,
            profiles::create_profile,
            profiles::delete_profile,
            replaygain::replaygain_scan,
            musicbrainz::mb_search,
            musicbrainz::mb_apply,
            favorites::set_favorite,
            favorites::set_rating,
            importer::import_from_device,
            importer::set_import_folder,
            watcher::set_watch,
            watcher::restart_watch,
            backup::backup_device,
            backup::list_backups,
            backup::restore_backup,
            backup::delete_backup,
            stats::listening_stats,
            themes::open_theme_editor,
            plimport::playlist_import_preview,
            plimport::playlist_import_apply,
            plimport::playlist_import_missing,
            errlog::log_error,
            errlog::error_report_draft,
            errlog::error_report_dismiss,
            errlog::error_report_send,
            errlog::error_report_github_url,
            errlog::error_report_auto,
            cloud::cloud_status,
            cloud::cloud_login,
            cloud::cloud_logout,
            cloud::cloud_set_auto,
            cloud::cloud_sync,
            cloud::cloud_echo_list,
            cloud::cloud_echo_restore,
        ])
        .run(tauri::generate_context!())
        .expect("erro ao iniciar o K7");
}

#[cfg(test)]
mod tests;
