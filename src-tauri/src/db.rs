use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;

/// Versão do esquema. As correções/migrações do banco são feitas aqui, pelo próprio app,
/// de forma automática ao abrir — nada de mexer no banco à mão.
const SCHEMA_VERSION: i64 = 5;

pub fn open(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
    migrate(&conn)?;
    Ok(conn)
}

fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version < 1 {
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS tracks (
                id INTEGER PRIMARY KEY,
                path TEXT NOT NULL UNIQUE,
                title TEXT NOT NULL,
                artist TEXT NOT NULL,
                album_artist TEXT NOT NULL,
                album TEXT NOT NULL,
                album_key TEXT NOT NULL,
                genre TEXT NOT NULL,
                year INTEGER NOT NULL DEFAULT 0,
                disc INTEGER NOT NULL DEFAULT 0,
                number INTEGER NOT NULL DEFAULT 0,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                size INTEGER NOT NULL DEFAULT 0,
                mtime INTEGER NOT NULL DEFAULT 0,
                format TEXT NOT NULL,
                device_ok INTEGER NOT NULL DEFAULT 1,
                folder_cover TEXT
            );
            CREATE INDEX IF NOT EXISTS tracks_album ON tracks(album_key, disc, number);
            CREATE TABLE IF NOT EXISTS albums (
                album_key TEXT PRIMARY KEY,
                cover TEXT
            );
            CREATE TABLE IF NOT EXISTS playlists (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL UNIQUE,
                created INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS playlist_items (
                playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
                track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                pos INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS playlist_items_pl ON playlist_items(playlist_id, pos);
            CREATE TABLE IF NOT EXISTS podcasts (
                id INTEGER PRIMARY KEY,
                feed_url TEXT NOT NULL UNIQUE,
                title TEXT NOT NULL,
                author TEXT NOT NULL DEFAULT '',
                description TEXT NOT NULL DEFAULT '',
                image TEXT,
                keep INTEGER NOT NULL DEFAULT 3,
                auto_download INTEGER NOT NULL DEFAULT 1,
                updated INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS episodes (
                id INTEGER PRIMARY KEY,
                podcast_id INTEGER NOT NULL REFERENCES podcasts(id) ON DELETE CASCADE,
                guid TEXT NOT NULL,
                title TEXT NOT NULL,
                published INTEGER NOT NULL DEFAULT 0,
                url TEXT NOT NULL,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                size INTEGER NOT NULL DEFAULT 0,
                local_path TEXT,
                played INTEGER NOT NULL DEFAULT 0,
                position_ms INTEGER NOT NULL DEFAULT 0,
                UNIQUE(podcast_id, guid)
            );
            CREATE TABLE IF NOT EXISTS sync_albums (album_key TEXT PRIMARY KEY);
            CREATE TABLE IF NOT EXISTS sync_playlists (playlist_id INTEGER PRIMARY KEY REFERENCES playlists(id) ON DELETE CASCADE);
            CREATE TABLE IF NOT EXISTS sync_podcasts (podcast_id INTEGER PRIMARY KEY REFERENCES podcasts(id) ON DELETE CASCADE);
            "#,
        )?;
    }
    if version < 2 {
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS device_tracks (
                rel TEXT PRIMARY KEY,
                drive TEXT NOT NULL,
                abs_path TEXT NOT NULL,
                size INTEGER NOT NULL,
                mtime INTEGER NOT NULL,
                title TEXT NOT NULL,
                artist TEXT NOT NULL,
                album_artist TEXT NOT NULL,
                album TEXT NOT NULL,
                genre TEXT NOT NULL,
                year INTEGER NOT NULL DEFAULT 0,
                disc INTEGER NOT NULL DEFAULT 0,
                number INTEGER NOT NULL DEFAULT 0,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                format TEXT NOT NULL,
                kind TEXT NOT NULL,
                managed INTEGER NOT NULL DEFAULT 0,
                track_id INTEGER
            );
            CREATE INDEX IF NOT EXISTS device_tracks_track ON device_tracks(track_id);
            "#,
        )?;
    }
    if version < 3 {
        conn.execute_batch(
            r#"
            ALTER TABLE tracks ADD COLUMN lyrics INTEGER NOT NULL DEFAULT 0;
            UPDATE tracks SET mtime = 0;  -- força reler as tags (detecção de letras)
            UPDATE device_tracks SET kind = 'audiobook' WHERE lower(rel) LIKE 'audiobook%';
            CREATE TABLE IF NOT EXISTS audiobooks (
                id INTEGER PRIMARY KEY,
                dir TEXT NOT NULL UNIQUE,
                author TEXT NOT NULL,
                title TEXT NOT NULL,
                files INTEGER NOT NULL DEFAULT 0,
                size INTEGER NOT NULL DEFAULT 0,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                cover TEXT
            );
            CREATE TABLE IF NOT EXISTS sync_books (book_id INTEGER PRIMARY KEY REFERENCES audiobooks(id) ON DELETE CASCADE);
            CREATE TABLE IF NOT EXISTS scrobbles (
                id INTEGER PRIMARY KEY,
                artist TEXT NOT NULL,
                title TEXT NOT NULL,
                album TEXT NOT NULL DEFAULT '',
                duration_s INTEGER NOT NULL DEFAULT 0,
                ts INTEGER NOT NULL,
                source TEXT NOT NULL,
                status INTEGER NOT NULL DEFAULT 0,
                message TEXT NOT NULL DEFAULT '',
                UNIQUE(ts, artist, title)
            );
            "#,
        )?;
    }
    if version < 4 {
        conn.execute_batch(
            r#"
            ALTER TABLE tracks ADD COLUMN added INTEGER NOT NULL DEFAULT 0;
            UPDATE tracks SET added = CASE WHEN mtime > 0 THEN mtime ELSE strftime('%s','now') END;
            ALTER TABLE playlists ADD COLUMN rules TEXT;
            ALTER TABLE audiobooks ADD COLUMN progress_chapter INTEGER NOT NULL DEFAULT -1;
            ALTER TABLE audiobooks ADD COLUMN progress_finished INTEGER NOT NULL DEFAULT 0;
            ALTER TABLE audiobooks ADD COLUMN progress_ms INTEGER NOT NULL DEFAULT 0;
            ALTER TABLE audiobooks ADD COLUMN progress_at INTEGER NOT NULL DEFAULT 0;
            "#,
        )?;
    }
    if version < 5 {
        // perfis por player: cada seleção (álbuns, playlists, podcasts, livros) passa a ser do perfil ativo.
        // As tabelas antigas viram "views" filtradas pelo perfil, então o resto do código não muda.
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS profiles (id INTEGER PRIMARY KEY, name TEXT NOT NULL, device_uuid TEXT UNIQUE, model TEXT NOT NULL DEFAULT '', created INTEGER NOT NULL DEFAULT 0);
            INSERT OR IGNORE INTO profiles(id,name,created) VALUES(1,'Meu Echo',strftime('%s','now'));
            INSERT OR IGNORE INTO settings(key,value) VALUES('active_profile','1');
            CREATE TABLE sync_albums_p (profile_id INTEGER NOT NULL, album_key TEXT NOT NULL, PRIMARY KEY(profile_id, album_key));
            INSERT OR IGNORE INTO sync_albums_p SELECT 1, album_key FROM sync_albums;
            DROP TABLE sync_albums;
            CREATE VIEW sync_albums AS SELECT album_key FROM sync_albums_p WHERE profile_id = (SELECT CAST(value AS INTEGER) FROM settings WHERE key='active_profile');
            CREATE TRIGGER sync_albums_ins INSTEAD OF INSERT ON sync_albums BEGIN
              INSERT OR IGNORE INTO sync_albums_p(album_key, profile_id) VALUES(NEW.album_key, (SELECT CAST(value AS INTEGER) FROM settings WHERE key='active_profile'));
            END;
            CREATE TRIGGER sync_albums_del INSTEAD OF DELETE ON sync_albums BEGIN
              DELETE FROM sync_albums_p WHERE album_key=OLD.album_key AND profile_id=(SELECT CAST(value AS INTEGER) FROM settings WHERE key='active_profile');
            END;
            CREATE TABLE sync_playlists_p (profile_id INTEGER NOT NULL, playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE, PRIMARY KEY(profile_id, playlist_id));
            INSERT OR IGNORE INTO sync_playlists_p SELECT 1, playlist_id FROM sync_playlists;
            DROP TABLE sync_playlists;
            CREATE VIEW sync_playlists AS SELECT playlist_id FROM sync_playlists_p WHERE profile_id = (SELECT CAST(value AS INTEGER) FROM settings WHERE key='active_profile');
            CREATE TRIGGER sync_playlists_ins INSTEAD OF INSERT ON sync_playlists BEGIN
              INSERT OR IGNORE INTO sync_playlists_p(playlist_id, profile_id) VALUES(NEW.playlist_id, (SELECT CAST(value AS INTEGER) FROM settings WHERE key='active_profile'));
            END;
            CREATE TRIGGER sync_playlists_del INSTEAD OF DELETE ON sync_playlists BEGIN
              DELETE FROM sync_playlists_p WHERE playlist_id=OLD.playlist_id AND profile_id=(SELECT CAST(value AS INTEGER) FROM settings WHERE key='active_profile');
            END;
            CREATE TABLE sync_podcasts_p (profile_id INTEGER NOT NULL, podcast_id INTEGER NOT NULL REFERENCES podcasts(id) ON DELETE CASCADE, PRIMARY KEY(profile_id, podcast_id));
            INSERT OR IGNORE INTO sync_podcasts_p SELECT 1, podcast_id FROM sync_podcasts;
            DROP TABLE sync_podcasts;
            CREATE VIEW sync_podcasts AS SELECT podcast_id FROM sync_podcasts_p WHERE profile_id = (SELECT CAST(value AS INTEGER) FROM settings WHERE key='active_profile');
            CREATE TRIGGER sync_podcasts_ins INSTEAD OF INSERT ON sync_podcasts BEGIN
              INSERT OR IGNORE INTO sync_podcasts_p(podcast_id, profile_id) VALUES(NEW.podcast_id, (SELECT CAST(value AS INTEGER) FROM settings WHERE key='active_profile'));
            END;
            CREATE TRIGGER sync_podcasts_del INSTEAD OF DELETE ON sync_podcasts BEGIN
              DELETE FROM sync_podcasts_p WHERE podcast_id=OLD.podcast_id AND profile_id=(SELECT CAST(value AS INTEGER) FROM settings WHERE key='active_profile');
            END;
            CREATE TABLE sync_books_p (profile_id INTEGER NOT NULL, book_id INTEGER NOT NULL REFERENCES audiobooks(id) ON DELETE CASCADE, PRIMARY KEY(profile_id, book_id));
            INSERT OR IGNORE INTO sync_books_p SELECT 1, book_id FROM sync_books;
            DROP TABLE sync_books;
            CREATE VIEW sync_books AS SELECT book_id FROM sync_books_p WHERE profile_id = (SELECT CAST(value AS INTEGER) FROM settings WHERE key='active_profile');
            CREATE TRIGGER sync_books_ins INSTEAD OF INSERT ON sync_books BEGIN
              INSERT OR IGNORE INTO sync_books_p(book_id, profile_id) VALUES(NEW.book_id, (SELECT CAST(value AS INTEGER) FROM settings WHERE key='active_profile'));
            END;
            CREATE TRIGGER sync_books_del INSTEAD OF DELETE ON sync_books BEGIN
              DELETE FROM sync_books_p WHERE book_id=OLD.book_id AND profile_id=(SELECT CAST(value AS INTEGER) FROM settings WHERE key='active_profile');
            END;
            ALTER TABLE tracks ADD COLUMN rating INTEGER NOT NULL DEFAULT 0;
            ALTER TABLE tracks ADD COLUMN has_rg INTEGER NOT NULL DEFAULT 0;
            CREATE TABLE IF NOT EXISTS favorites (album_key TEXT PRIMARY KEY, since INTEGER NOT NULL DEFAULT 0);
            CREATE INDEX IF NOT EXISTS scrobbles_song ON scrobbles(lower(artist), lower(title));
            UPDATE tracks SET mtime = 0;  -- reler as tags (detecta ReplayGain)
            "#,
        )?;
    }
    if version < SCHEMA_VERSION {
        conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION}"))?;
    }
    Ok(())
}

pub fn get_setting(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM settings WHERE key=?1", params![key], |r| r.get(0))
        .optional()
        .ok()
        .flatten()
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![key, value],
    )?;
    Ok(())
}
