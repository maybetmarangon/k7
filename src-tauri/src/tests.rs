//! Testes de ponta a ponta: biblioteca -> seleção -> sincronização num cartão simulado.
use super::*;
use std::path::Path;
use tauri::Manager;

/// Biblioteca de teste em /tmp/k7test/lib, gerada com o ffmpeg (tons de 3 s com tags).
fn fixture() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let lib = Path::new("/tmp/k7test/lib");
        if lib.join("Radiohead/OK Computer/cover.jpg").exists() {
            return;
        }
        let ff = |args: &[&str], out: &Path| {
            std::fs::create_dir_all(out.parent().unwrap()).unwrap();
            let ok = std::process::Command::new("ffmpeg")
                .args(["-v", "quiet", "-y"])
                .args(args)
                .arg(out)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            assert!(ok, "os testes precisam do ffmpeg (com libmp3lame e libvorbis) para criar {}", out.display());
        };
        let tone = ["-f", "lavfi", "-i", "sine=frequency=440:duration=3", "-ac", "1"];
        let tagged = |extra: &[&str], out: &str| {
            let mut a: Vec<&str> = tone.to_vec();
            a.extend_from_slice(extra);
            ff(&a, &lib.join(out));
        };
        tagged(&["-metadata", "title=You Don't Know Me", "-metadata", "artist=Caetano Veloso", "-metadata", "album=Transa: 1972?", "-metadata", "track=1"], "Caetano/Transa/01 You Don't Know Me.mp3");
        tagged(&["-metadata", "title=Nine Out of Ten", "-metadata", "artist=Caetano Veloso", "-metadata", "album=Transa: 1972?", "-metadata", "track=2"], "Caetano/Transa/02.mp3");
        tagged(&["-c:a", "libvorbis", "-metadata", "title=Ogg Song", "-metadata", "artist=Fulano", "-metadata", "album=Ogg Album"], "Misc/song.ogg");
        tagged(&["-metadata", "title=Airbag", "-metadata", "artist=Radiohead", "-metadata", "album=OK Computer", "-metadata", "track=1", "-metadata", "date=1997", "-metadata", "genre=Rock"], "Radiohead/OK Computer/01.flac");
        tagged(&["-metadata", "title=Paranoid Android", "-metadata", "artist=Radiohead", "-metadata", "album=OK Computer", "-metadata", "track=2", "-metadata", "date=1997"], "Radiohead/OK Computer/02.flac");
        ff(&["-f", "lavfi", "-i", "color=c=0x3366aa:s=300x300", "-frames:v", "1"], &lib.join("Radiohead/OK Computer/cover.jpg"));
    });
}

fn app_with(data: &Path) -> tauri::App<tauri::test::MockRuntime> {
    fixture();
    let app = tauri::test::mock_builder()
        .plugin(tauri_plugin_shell::init())
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    std::fs::create_dir_all(data).unwrap();
    let conn = db::open(&data.join("k7.db")).unwrap();
    app.manage(AppState { db: Arc::new(Mutex::new(conn)), data_dir: data.to_path_buf(), syncing: AtomicBool::new(false), watcher: Mutex::new(None) });
    app
}

#[test]
fn ponta_a_ponta() {
    fixture();
    let root = Path::new("/tmp/k7test");
    let card = root.join("card");
    let _ = std::fs::remove_dir_all(&card);
    let _ = std::fs::remove_dir_all(root.join("data"));
    std::fs::create_dir_all(card.join(".echo")).unwrap();
    std::fs::write(card.join("minha-coisa.txt"), "não mexer").unwrap();
    let app = app_with(&root.join("data"));
    let st = app.state::<AppState>();
    {
        let c = st.db.lock().unwrap();
        db::set_setting(&c, "library_folders", &serde_json::to_string(&vec![root.join("lib")]).unwrap()).unwrap();
        db::set_setting(&c, "card_path", card.to_str().unwrap()).unwrap();
    }
    let n = tauri::async_runtime::block_on(library::scan_library(app.handle().clone(), app.state())).unwrap();
    assert_eq!(n, 5);
    let albums = library::list_albums(app.state()).unwrap();
    for a in &albums {
        println!("ALBUM {:?} / {:?} ok={} cover={:?}", a.album_artist, a.album, a.device_ok, a.cover);
    }
    assert_eq!(albums.len(), 3);
    assert!(albums.iter().any(|a| a.album == "OK Computer" && a.cover.is_some()));
    assert!(albums.iter().any(|a| a.album == "Ogg Album" && !a.device_ok));

    // seleciona tudo + playlist
    sync::set_sync_all_albums(app.state(), true).unwrap();
    let tracks = library::list_tracks(app.state(), None, None).unwrap();
    let pl = playlists::create_playlist(app.state(), "Estrada / Noite".into()).unwrap();
    let ids: Vec<i64> = tracks.iter().filter(|t| t.device_ok).map(|t| t.id).rev().collect();
    playlists::add_to_playlist(app.state(), pl, ids).unwrap();
    sync::set_sync_playlist(app.state(), pl, true).unwrap();

    let plan = sync::plan_sync(app.state()).unwrap();
    println!("PLAN copy={} bytes={} skipped={} fits={}", plan.copy_files, plan.copy_bytes, plan.skipped_unsupported, plan.fits);
    assert_eq!(plan.skipped_unsupported, 1);
    assert_eq!(plan.copy_files, 4 + 1 + 1); // 4 faixas + cover + playlist

    let r = tauri::async_runtime::block_on(sync::run_sync(app.handle().clone(), app.state())).unwrap();
    println!("SYNC copied={} errors={:?}\necho-sync: {}", r.copied, r.errors, r.echo_sync);
    assert!(r.errors.is_empty());
    let plan2 = sync::plan_sync(app.state()).unwrap();
    assert_eq!(plan2.copy_files, 0, "segunda sincronização não deve copiar nada");

    // tira um álbum: só os arquivos dele somem, e o arquivo do usuário fica
    let key = albums.iter().find(|a| a.album == "OK Computer").unwrap().album_key.clone();
    sync::set_sync_album(app.state(), key, false).unwrap();
    let r = tauri::async_runtime::block_on(sync::run_sync(app.handle().clone(), app.state())).unwrap();
    println!("SYNC2 copied={} deleted={}", r.copied, r.deleted);
    // as faixas do Radiohead continuam porque a playlist marcada usa elas
    assert!(card.join("Music/Radiohead").exists());
    assert_eq!(r.deleted, 0);
    sync::set_sync_playlist(app.state(), pl, false).unwrap();
    let r = tauri::async_runtime::block_on(sync::run_sync(app.handle().clone(), app.state())).unwrap();
    println!("SYNC3 copied={} deleted={}", r.copied, r.deleted);
    assert_eq!(r.deleted, 4); // 2 faixas + capa + playlist
    assert!(card.join("minha-coisa.txt").exists());
    assert!(!card.join("Music/Radiohead").exists());
    assert!(!card.join("Playlists").exists());
    // de volta, para conferir com o indexador do EchoPod
    sync::set_sync_all_albums(app.state(), true).unwrap();
    sync::set_sync_playlist(app.state(), pl, true).unwrap();
    tauri::async_runtime::block_on(sync::run_sync(app.handle().clone(), app.state())).unwrap();
}

#[test]
fn podcasts_e_marcadores() {
    fixture();
    let root = Path::new("/tmp/k7test2");
    let _ = std::fs::remove_dir_all(root);
    let card = root.join("card");
    std::fs::create_dir_all(card.join(".echo")).unwrap();
    let app = app_with(&root.join("data"));
    let st = app.state::<AppState>();
    st.db.lock().unwrap().execute("INSERT INTO settings VALUES('card_path',?1)", [card.to_str().unwrap()]).unwrap();
    let rss = br#"<?xml version="1.0"?><rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd"><channel>
      <title>Cinema &amp; Papo</title><itunes:author>Fulana</itunes:author><itunes:image href="https://ex.com/c.jpg"/>
      <item><title>Ep 2: Tarkovski</title><guid>ep2</guid><pubDate>Tue, 10 Dec 2026 10:00:00 GMT</pubDate>
        <enclosure url="https://ex.com/ep2.mp3?x=1" length="1000" type="audio/mpeg"/><itunes:duration>01:02:03</itunes:duration></item>
      <item><title>Ep 1: Bresson</title><guid>ep1</guid><pubDate>Tue, 03 Dec 2026 10:00:00 GMT</pubDate>
        <enclosure url="https://ex.com/ep1.mp3" length="900" type="audio/mpeg"/></item>
    </channel></rss>"#;
    let info = podcasts::parse_feed(rss).unwrap();
    println!("FEED {} eps={} img={:?} dur0={}", info.title, info.episodes.len(), info.image, info.episodes[0].duration_ms);
    assert_eq!(info.episodes.len(), 2);
    let pid = podcasts::store_feed(&st, "https://ex.com/feed", &info).unwrap();
    // simula episódios baixados
    let dir = root.join("data/podcasts");
    std::fs::create_dir_all(&dir).unwrap();
    for (g, f) in [("ep2", "2026-12-10 Ep 2_ Tarkovski.mp3"), ("ep1", "2026-12-03 Ep 1_ Bresson.mp3")] {
        let p = dir.join(f);
        std::fs::copy("/tmp/k7test/lib/Caetano/Transa/02.mp3", &p).unwrap();
        st.db.lock().unwrap().execute("UPDATE episodes SET local_path=?1 WHERE guid=?2", [p.to_str().unwrap(), g]).unwrap();
    }
    sync::set_sync_podcast(app.state(), pid, true).unwrap();
    let r = tauri::async_runtime::block_on(sync::run_sync(app.handle().clone(), app.state())).unwrap();
    assert_eq!(r.copied, 2);
    let rel = "Podcasts/Cinema & Papo/2026-12-03 Ep 1_ Bresson.mp3";
    assert!(card.join(rel).exists());

    // o Echo marcou o Ep 1 como terminado: monta bookmarks.bin no formato do EchoPod
    let key = util::fnv1a(rel.as_bytes());
    let mut b = Vec::new();
    b.extend_from_slice(b"EMBK");
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&key.to_le_bytes());
    b.extend_from_slice(&key.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&0u16.to_le_bytes());
    b.push(1);
    b.push(0);
    let sum = util::fnv1a(&b);
    b.extend_from_slice(&sum.to_le_bytes());
    std::fs::write(card.join(".echo/bookmarks.bin"), &b).unwrap();

    let plan = sync::plan_sync(app.state()).unwrap();
    println!("PLAN played_from_device={} delete={}", plan.played_from_device, plan.delete_files);
    assert_eq!(plan.played_from_device, 1);
    assert_eq!(plan.delete_files, 1);
    let r = tauri::async_runtime::block_on(sync::run_sync(app.handle().clone(), app.state())).unwrap();
    assert_eq!(r.deleted, 1);
    assert!(!card.join(rel).exists());
}

#[test]
fn escaner_e_tags() {
    fixture();
    let root = Path::new("/tmp/k7test3");
    let _ = std::fs::remove_dir_all(root);
    let card = root.join("card");
    let lib = root.join("lib");
    std::fs::create_dir_all(card.join(".echo")).unwrap();
    // biblioteca: cópia da de teste
    for (src, dst) in [("Radiohead/OK Computer/01.flac", "R/01.flac"), ("Radiohead/OK Computer/02.flac", "R/02.flac"),
                       ("Caetano/Transa/02.mp3", "C/02.mp3")] {
        let d = lib.join(dst);
        std::fs::create_dir_all(d.parent().unwrap()).unwrap();
        std::fs::copy(Path::new("/tmp/k7test/lib").join(src), d).unwrap();
    }
    let app = app_with(&root.join("data"));
    let st = app.state::<AppState>();
    {
        let c = st.db.lock().unwrap();
        db::set_setting(&c, "library_folders", &serde_json::to_string(&vec![&lib]).unwrap()).unwrap();
        db::set_setting(&c, "card_path", card.to_str().unwrap()).unwrap();
    }
    tauri::async_runtime::block_on(library::scan_library(app.handle().clone(), app.state())).unwrap();
    // Radiohead via K7
    let albums = library::list_albums(app.state()).unwrap();
    let rh = albums.iter().find(|a| a.album == "OK Computer").unwrap().album_key.clone();
    sync::set_sync_album(app.state(), rh.clone(), true).unwrap();
    tauri::async_runtime::block_on(sync::run_sync(app.handle().clone(), app.state())).unwrap();
    // arquivos colocados à mão: um que existe na biblioteca (Caetano) e um que não existe (ogg)
    std::fs::create_dir_all(card.join("Minhas/Coisas")).unwrap();
    std::fs::copy("/tmp/k7test/lib/Caetano/Transa/02.mp3", card.join("Minhas/Coisas/nine.mp3")).unwrap();
    std::fs::copy("/tmp/k7test/lib/Misc/song.ogg", card.join("Minhas/Coisas/song.ogg")).unwrap();
    std::fs::create_dir_all(card.join("Podcasts/Show")).unwrap();
    std::fs::copy("/tmp/k7test/lib/Caetano/Transa/02.mp3", card.join("Podcasts/Show/ep.mp3")).unwrap();
    std::fs::write(card.join("Minhas/mix.m3u"), "Coisas/nine.mp3\n../Music/Radiohead/OK Computer/01 Airbag.flac\n").unwrap();

    let s = tauri::async_runtime::block_on(device_scan::scan_device(app.handle().clone(), app.state())).unwrap();
    println!("SCAN files={} music={} spoken={} matched={} unmatched={}", s.files, s.music, s.spoken, s.matched, s.unmatched);
    assert_eq!(s.music, 4);
    assert_eq!(s.spoken, 1);
    assert_eq!(s.matched, 3); // 2 Radiohead (manifesto) + Caetano (nome)
    assert_eq!(s.unmatched, 1); // ogg só no Echo

    let tracks = library::list_tracks(app.state(), None, None).unwrap();
    assert!(tracks.iter().all(|t| t.on_device), "todas as músicas da biblioteca estão no Echo");
    let albums = library::list_albums(app.state()).unwrap();
    assert!(albums.iter().all(|a| a.on_device == a.tracks));
    let dalb = device_scan::device_albums(app.state()).unwrap();
    println!("DEVICE ALBUMS {:?}", dalb.iter().map(|a| (&a.album, a.tracks, a.in_library, a.cover.is_some())).collect::<Vec<_>>());
    let pls = device_scan::device_playlists(app.state()).unwrap();
    assert_eq!(pls.len(), 1);
    let pt = device_scan::device_playlist_tracks(app.state(), pls[0].rel.clone()).unwrap();
    assert_eq!(pt.len(), 2, "as duas entradas da playlist foram achadas");

    // editor de tags: muda o título e o ano de uma faixa e o gênero de duas em lote
    let ids: Vec<i64> = tracks.iter().filter(|t| t.album_key == rh).map(|t| t.id).collect();
    let n = tags::save_tags(app.state(), vec![ids[0]], tags::TagEdit {
        title: Some("Airbag (Remaster)".into()), year: Some("1998".into()), ..Default::default()
    }).unwrap();
    assert_eq!(n, 1);
    tags::save_tags(app.state(), ids.clone(), tags::TagEdit { genre: Some("Alternativo".into()), ..Default::default() }).unwrap();
    let i0 = tags::track_info(app.state(), ids[0]).unwrap();
    let i1 = tags::track_info(app.state(), ids[1]).unwrap();
    println!("INFO {} | {} | {} | {:?} kbps {:?} Hz {:?} bits | tags {:?} | capa {:?} | echo {:?}",
             i0.title, i0.year, i0.genre, i0.bitrate_kbps, i0.sample_rate, i0.bit_depth, i0.tag_types, i0.cover, i0.on_device);
    assert_eq!(i0.title, "Airbag (Remaster)");
    assert_eq!(i0.year, 1998);
    assert_eq!(i0.genre, "Alternativo");
    assert_eq!(i1.genre, "Alternativo");
    assert_eq!(i1.title, "Paranoid Android");
    // mp3 (ID3v2)
    let c = tracks.iter().find(|t| t.format == "mp3").unwrap().id;
    tags::save_tags(app.state(), vec![c], tags::TagEdit { album_artist: Some("Caetano".into()), number: Some("7".into()), ..Default::default() }).unwrap();
    let ic = tags::track_info(app.state(), c).unwrap();
    println!("MP3 {} / {} nº{} tags {:?}", ic.album_artist, ic.album, ic.number, ic.tag_types);
    assert_eq!(ic.album_artist, "Caetano");
    assert_eq!(ic.number, 7);
    // e a próxima sincronização percebe que o arquivo mudou
    let plan = sync::plan_sync(app.state()).unwrap();
    println!("PLAN depois das tags: copiar {}", plan.copy_files);
    assert!(plan.copy_files >= 2);
}

#[test]
fn relogio_igual_ao_echo_sync() {
    fixture();
    let hex: String = device::clock_record(1797862291, -180).iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(hex, "45434c4b010000009333296b4cff00001aea6da7");
}

#[test]
fn letras_capa_audiolivros_lastfm() {
    fixture();
    let root = Path::new("/tmp/k7test4");
    let _ = std::fs::remove_dir_all(root);
    let (card, lib, books) = (root.join("card"), root.join("lib"), root.join("livros"));
    std::fs::create_dir_all(card.join(".echo")).unwrap();
    for (src, dst) in [("Radiohead/OK Computer/01.flac", "R/01.flac"), ("Caetano/Transa/02.mp3", "C/02.mp3")] {
        let d = lib.join(dst);
        std::fs::create_dir_all(d.parent().unwrap()).unwrap();
        std::fs::copy(Path::new("/tmp/k7test/lib").join(src), d).unwrap();
    }
    std::fs::write(lib.join("R/01.lrc"), "[00:00.50]primeira linha\n[00:01.80]segunda linha\n").unwrap();
    // audiolivros: Autor/Livro/capítulos e um .m4b... (mp3 aqui) solto dentro do autor
    for (a, b, f) in [("Machado de Assis", "Dom Casmurro", "01 Capitulo.mp3"), ("Machado de Assis", "Dom Casmurro", "02 Capitulo.mp3"),
                      ("Clarice Lispector", "A Hora da Estrela", "parte1.mp3")] {
        let d = books.join(a).join(b);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::copy("/tmp/k7test/lib/Caetano/Transa/02.mp3", d.join(f)).unwrap();
    }
    let app = app_with(&root.join("data"));
    let st = app.state::<AppState>();
    {
        let c = st.db.lock().unwrap();
        db::set_setting(&c, "library_folders", &serde_json::to_string(&vec![&lib]).unwrap()).unwrap();
        db::set_setting(&c, "card_path", card.to_str().unwrap()).unwrap();
        db::set_setting(&c, "audiobook_folder", books.to_str().unwrap()).unwrap();
    }
    tauri::async_runtime::block_on(library::scan_library(app.handle().clone(), app.state())).unwrap();
    let tracks = library::list_tracks(app.state(), None, None).unwrap();
    let flac = tracks.iter().find(|t| t.format == "flac").unwrap();
    let mp3 = tracks.iter().find(|t| t.format == "mp3").unwrap();
    assert_eq!(flac.lyrics, 2, ".lrc detectado");
    assert_eq!(mp3.lyrics, 0);
    // letra embutida no mp3
    tags::save_lyrics(app.state(), mp3.id, "Nine out of ten\nmovie stars".into(), "embedded".into()).unwrap();
    let l = tags::get_lyrics(mp3.path.clone()).unwrap();
    assert_eq!(l.source, "embedded");
    assert!(!l.synced);
    let lf = tags::get_lyrics(flac.path.clone()).unwrap();
    assert!(lf.synced && lf.source == "lrc");
    let mp3_now = library::list_tracks(app.state(), None, None).unwrap().into_iter().find(|t| t.id == mp3.id).unwrap();
    assert_eq!(mp3_now.lyrics, 1);
    // capa nova nas duas
    let png = root.join("capa.png");
    image::RgbImage::from_pixel(1400, 1400, image::Rgb([30, 120, 200])).save(&png).unwrap();
    let n = tags::set_cover(app.state(), vec![flac.id, mp3.id], Some(png.to_string_lossy().to_string())).unwrap();
    assert_eq!(n, 2);
    for t in [flac, mp3] {
        let i = tags::track_info(app.state(), t.id).unwrap();
        println!("CAPA {} -> {:?}", t.format, i.cover);
        assert!(i.cover.unwrap().contains("1000×1000"));
        assert!(tags::cover_data(t.path.clone()).unwrap().starts_with("data:image/jpeg;base64,"));
    }
    // audiolivros
    let nb = tauri::async_runtime::block_on(audiobooks::scan_audiobooks(app.handle().clone(), app.state())).unwrap();
    let bl = audiobooks::list_audiobooks(app.state()).unwrap();
    println!("LIVROS {nb}: {:?}", bl.iter().map(|b| (&b.author, &b.title, b.files)).collect::<Vec<_>>());
    assert_eq!(nb, 2);
    let dom = bl.iter().find(|b| b.title == "Dom Casmurro").unwrap();
    assert_eq!(dom.files, 2);
    audiobooks::set_sync_book(app.state(), dom.id, true).unwrap();
    sync::set_sync_all_albums(app.state(), true).unwrap();
    // log do Echo: 2 ouvidas (uma repetida), 1 pulada, 1 curta, 1 velha
    let now = util::now();
    let log = format!("#AUDIOSCROBBLER/1.1\n#TZ/UTC\n#CLIENT/EchoPod\n\
        Radiohead\tOK Computer\tAirbag\t1\t284\tL\t{a}\t\n\
        Radiohead\tOK Computer\tAirbag\t1\t284\tL\t{a}\t\n\
        Caetano Veloso\tTransa\tNine Out of Ten\t2\t290\tS\t{b}\t\n\
        Fulano\tX\tVinheta\t3\t12\tL\t{b}\t\n\
        Velho\tY\tAntiga\t1\t200\tL\t{c}\t\n", a = now - 3600, b = now - 1800, c = now - 20 * 86400);
    std::fs::write(card.join(".scrobbler.log"), log).unwrap();
    let r = tauri::async_runtime::block_on(sync::run_sync(app.handle().clone(), app.state())).unwrap();
    println!("SYNC copied={} errors={:?}", r.copied, r.errors);
    assert!(card.join("Audiobook/Machado de Assis/Dom Casmurro/01 Capitulo.mp3").exists());
    assert!(card.join("Audiobook/Machado de Assis/Dom Casmurro/02 Capitulo.mp3").exists());
    let lrcs: Vec<String> = walkdir::WalkDir::new(card.join("Music")).into_iter().flatten()
        .filter(|e| e.path().extension().map(|x| x == "lrc").unwrap_or(false))
        .map(|e| std::fs::read_to_string(e.path()).unwrap()).collect();
    println!("LRC no cartão: {:?}", lrcs);
    assert_eq!(lrcs.len(), 2, ".lrc copiado e letra embutida exportada");
    assert!(!card.join(".scrobbler.log").exists(), "log apagado depois de importado");
    let s = lastfm::lastfm_status(app.state()).unwrap();
    println!("LASTFM pendentes={} ignoradas={}", s.pending, s.ignored);
    assert_eq!(s.pending, 2); // Airbag (uma vez) + Antiga (fica pendente até tentar enviar; aí vira "velha")
    assert_eq!(s.ignored, 1); // a curta
    // reimportar o mesmo log não duplica
    std::fs::write(card.join(".scrobbler.log"), format!("#TZ/UTC\nRadiohead\tOK Computer\tAirbag\t1\t284\tL\t{}\t\n", now - 3600)).unwrap();
    assert_eq!(lastfm::import_log(&st, &card).unwrap(), 0);
    // envio sem conta: marca a velha como fora do prazo e mantém a Airbag na fila
    let sr = tauri::async_runtime::block_on(lastfm::submit(&st));
    assert!(sr.error.is_some());
    // escaner do aparelho separa audiolivros
    let ds = tauri::async_runtime::block_on(device_scan::scan_device(app.handle().clone(), app.state())).unwrap();
    let ab = device_scan::device_tracks(app.state(), "audiobook".into()).unwrap();
    println!("DEVICE spoken={} audiobook={}", ds.spoken, ab.len());
    assert_eq!(ab.len(), 2);
}

#[test]
fn inteligentes_faltando_progresso_firmware() {
    fixture();
    assert!(firmware::wanted("MINIV898.IMG", true) && !firmware::wanted("HIFIEC90.IMG", true));
    assert!(firmware::wanted("HIFIEC90.IMG", false) && !firmware::wanted("MINIV898.IMG", false));
    assert!(!firmware::wanted("SHA256SUMS.txt", false));

    let root = Path::new("/tmp/k7test5");
    let _ = std::fs::remove_dir_all(root);
    let card = root.join("card");
    std::fs::create_dir_all(card.join(".echo")).unwrap();
    let app = app_with(&root.join("data"));
    let st = app.state::<AppState>();
    {
        let c = st.db.lock().unwrap();
        db::set_setting(&c, "library_folders", &serde_json::to_string(&vec!["/tmp/k7test/lib"]).unwrap()).unwrap();
        db::set_setting(&c, "card_path", card.to_str().unwrap()).unwrap();
        db::set_setting(&c, "audiobook_folder", "/tmp/k7test4/livros").unwrap();
    }
    tauri::async_runtime::block_on(library::scan_library(app.handle().clone(), app.state())).unwrap();
    // nada no aparelho: "marcar os que faltam" marca todos os 3 álbuns
    assert_eq!(sync::set_sync_missing_albums(app.state()).unwrap(), 2); // o álbum .ogg não conta
    sync::set_sync_all_albums(app.state(), false).unwrap();

    // inteligente: artista contém "radio" OU formato mp3, ordem por ano
    let rules: playlists::Rules = serde_json::from_str(r#"{"match":"any","conditions":[
        {"field":"artist","op":"contains","value":"radio"},{"field":"format","op":"is","value":"mp3"}],"order":"year"}"#).unwrap();
    let (n, _) = playlists::preview_smart(app.state(), rules.clone()).unwrap();
    assert_eq!(n, 4);
    let id = playlists::save_smart_playlist(app.state(), None, "Mix".into(), rules).unwrap();
    let only_rh: playlists::Rules = serde_json::from_str(r#"{"match":"all","conditions":[{"field":"artist","op":"contains","value":"radio"},{"field":"year","op":"gte","value":"1990"}],"limit":1,"order":"random"}"#).unwrap();
    assert_eq!(playlists::preview_smart(app.state(), only_rh).unwrap().0, 1);
    let pls = playlists::list_playlists(app.state()).unwrap();
    assert!(pls.iter().any(|p| p.id == id && p.smart && p.tracks == 4));
    assert!(playlists::add_to_playlist(app.state(), id, vec![1]).is_err());
    assert_eq!(playlists::playlist_tracks(app.state(), id).unwrap().len(), 4);
    // sincronizar só a inteligente leva as 4 músicas e a playlist
    sync::set_sync_playlist(app.state(), id, true).unwrap();
    let plan = sync::plan_sync(app.state()).unwrap();
    println!("PLANO inteligente: copiar {} · playlists {}", plan.copy_files, plan.playlists);
    assert!(plan.copy_files >= 5 && plan.playlists == 1);
    tauri::async_runtime::block_on(sync::run_sync(app.handle().clone(), app.state())).unwrap();
    // depois do sync os álbuns estão no Echo: nada a marcar
    tauri::async_runtime::block_on(device_scan::scan_device(app.handle().clone(), app.state())).unwrap();
    assert_eq!(sync::set_sync_missing_albums(app.state()).unwrap(), 0);

    // progresso de audiolivro: Echo no capítulo 2 (índice 1) de Dom Casmurro
    tauri::async_runtime::block_on(audiobooks::scan_audiobooks(app.handle().clone(), app.state())).unwrap();
    let key = util::fnv1a("Audiobook/Machado de Assis/Dom Casmurro".as_bytes());
    let mut b = Vec::new();
    b.extend_from_slice(b"EMBK"); b.extend_from_slice(&1u16.to_le_bytes()); b.extend_from_slice(&1u16.to_le_bytes()); b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&key.to_le_bytes()); b.extend_from_slice(&7u32.to_le_bytes()); b.extend_from_slice(&65000u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); b.push(0); b.push(0);
    let sum = util::fnv1a(&b); b.extend_from_slice(&sum.to_le_bytes());
    std::fs::write(card.join(".echo/bookmarks.bin"), &b).unwrap();
    assert_eq!(audiobooks::audiobook_progress(app.state()).unwrap(), 1);
    let dom = audiobooks::list_audiobooks(app.state()).unwrap().into_iter().find(|x| x.title == "Dom Casmurro").unwrap();
    println!("PROGRESSO capítulo {} de {} · {} ms", dom.progress_chapter + 1, dom.files, dom.progress_ms);
    assert_eq!(dom.progress_chapter, 1);
    // editar tags de arquivos soltos (episódio / capítulo)
    let ch = audiobooks::book_chapters(app.state(), dom.id).unwrap();
    tags::save_tags_files(vec![ch[0].path.clone()], tags::TagEdit { title: Some("Capítulo I — Do título".into()), ..Default::default() }).unwrap();
    assert_eq!(tags::file_info(ch[0].path.clone()).unwrap().title, "Capítulo I — Do título");
}

/// Monta a biblioteca de demonstração das telas da página (cargo test --lib demo -- --ignored).
#[test]
#[ignore]
fn demo() {
    fixture();
    let root = Path::new("/tmp/demo");
    let card = root.join("card");
    let _ = std::fs::remove_dir_all(&card);
    let _ = std::fs::remove_dir_all(root.join("data"));
    std::fs::create_dir_all(card.join(".echo")).unwrap();
    let app = app_with(&root.join("data"));
    let st = app.state::<AppState>();
    {
        let c = st.db.lock().unwrap();
        db::set_setting(&c, "library_folders", &serde_json::to_string(&vec![root.join("Músicas")]).unwrap()).unwrap();
        db::set_setting(&c, "card_path", card.to_str().unwrap()).unwrap();
        db::set_setting(&c, "audiobook_folder", root.join("Audiolivros").to_str().unwrap()).unwrap();
    }
    tauri::async_runtime::block_on(library::scan_library(app.handle().clone(), app.state())).unwrap();
    tauri::async_runtime::block_on(audiobooks::scan_audiobooks(app.handle().clone(), app.state())).unwrap();
    let albums = library::list_albums(app.state()).unwrap();
    for a in albums.iter().take(7) {
        sync::set_sync_album(app.state(), a.album_key.clone(), true).unwrap();
    }
    for b in audiobooks::list_audiobooks(app.state()).unwrap().iter().take(2) {
        audiobooks::set_sync_book(app.state(), b.id, true).unwrap();
    }
    let tracks = library::list_tracks(app.state(), None, None).unwrap();
    let pl = playlists::create_playlist(app.state(), "Estrada".into()).unwrap();
    playlists::add_to_playlist(app.state(), pl, tracks.iter().step_by(5).map(|t| t.id).collect()).unwrap();
    let r: playlists::Rules = serde_json::from_str(r#"{"match":"all","conditions":[{"field":"genre","op":"is","value":"mpb"}],"order":"year","limit":25}"#).unwrap();
    playlists::save_smart_playlist(app.state(), None, "MPB recente".into(), r).unwrap();
    let r: playlists::Rules = serde_json::from_str(r#"{"match":"all","conditions":[{"field":"on_device","op":"is_false","value":""}],"order":"random","limit":40}"#).unwrap();
    playlists::save_smart_playlist(app.state(), None, "Ainda não está no Echo".into(), r).unwrap();
    tauri::async_runtime::block_on(sync::run_sync(app.handle().clone(), app.state())).unwrap();
    // o Echo parou no capítulo 3 de Dom Casmurro
    let key = util::fnv1a("Audiobook/Machado de Assis/Dom Casmurro".as_bytes());
    let mut b = Vec::new();
    b.extend_from_slice(b"EMBK"); b.extend_from_slice(&1u16.to_le_bytes()); b.extend_from_slice(&1u16.to_le_bytes()); b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&key.to_le_bytes()); b.extend_from_slice(&3u32.to_le_bytes()); b.extend_from_slice(&754000u32.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes()); b.push(0); b.push(0);
    let sum = util::fnv1a(&b); b.extend_from_slice(&sum.to_le_bytes());
    std::fs::write(card.join(".echo/bookmarks.bin"), &b).unwrap();
    audiobooks::audiobook_progress(app.state()).unwrap();
    tauri::async_runtime::block_on(device_scan::scan_device(app.handle().clone(), app.state())).unwrap();
    println!("DEMO pronto");
}

/// Precisa do K7 Nuvem rodando em http://127.0.0.1:8088/conta (php -S). `cargo test nuvem -- --ignored`
#[test]
#[ignore]
fn nuvem() {
    fixture();
    use crate::cloud::*;
    let mk = |dir: &str, prefix: &str| {
        let d = Path::new("/tmp/k7nuvem").join(dir);
        let _ = std::fs::remove_dir_all(&d);
        let app = app_with(&d);
        {
            let st = app.state::<AppState>();
            let c = st.db.lock().unwrap();
            for (i, (ar, al, ti)) in [("Lua Nova", "Maré", "Faixa Um"), ("Lua Nova", "Maré", "Faixa Dois"), ("Sol", "Dia", "Manhã")].iter().enumerate() {
                c.execute("INSERT INTO tracks(path,title,artist,album_artist,album,album_key,genre,format) VALUES(?1,?2,?3,?3,?4,?5,'','mp3')",
                    rusqlite::params![format!("{prefix}/{i}.mp3"), ti, ar, al, library::album_key(ar, al)]).unwrap();
            }
            db::set_setting(&c, "cloud_url", "http://127.0.0.1:8088/conta").unwrap();
        }
        app
    };
    let a = mk("a", "C:/Musica");
    let b = mk("b", "/home/x/musica");
    let email = format!("t{}@exemplo.com", chrono::Utc::now().timestamp_millis());
    let login = |app: &tauri::App<tauri::test::MockRuntime>, reg: bool| {
        tauri::async_runtime::block_on(cloud_login(app.state(), LoginIn { url: None, email: email.clone(), password: "senha-forte-1".into(), code: None, name: None, register: reg })).unwrap()
    };
    assert_eq!(login(&a, true), "ok");
    {
        let st = a.state::<AppState>();
        let c = st.db.lock().unwrap();
        c.execute("INSERT INTO playlists(name,created) VALUES('Estrada',1)", []).unwrap();
        c.execute("INSERT INTO playlist_items(playlist_id,track_id,pos) VALUES(1,3,0),(1,1,1)", []).unwrap();
        c.execute("INSERT INTO playlists(name,created,rules) VALUES('Top','1','{\"match\":\"all\",\"rules\":[]}')", []).unwrap();
        c.execute("INSERT INTO sync_albums(album_key) VALUES(?1)", [library::album_key("Lua Nova", "Maré")]).unwrap();
        c.execute("INSERT INTO sync_playlists(playlist_id) VALUES(1)", []).unwrap();
        c.execute("UPDATE profiles SET name='Echo da Ana'", []).unwrap();
        c.execute("UPDATE tracks SET rating=5 WHERE title='Manhã'", []).unwrap();
        c.execute("INSERT INTO favorites(album_key,since) VALUES(?1,7)", [library::album_key("Sol", "Dia")]).unwrap();
        c.execute("INSERT INTO scrobbles(artist,title,album,ts,source,status) VALUES('Sol','Manhã','Dia',1700000000,'echo',1)", []).unwrap();
        db::set_setting(&c, "lastfm_user", "ana").unwrap();
    }
    let r = tauri::async_runtime::block_on(cloud_sync(a.state(), true)).unwrap();
    assert!(r.pushed.len() >= 2, "{:?}", r.pushed);
    // outro computador
    assert_eq!(login(&b, false), "ok");
    let r = tauri::async_runtime::block_on(cloud_sync(b.state(), true)).unwrap();
    assert!(r.pulled_k7);
    assert_eq!(r.new_plays, 1);
    let st = b.state::<AppState>();
    {
        let c = st.db.lock().unwrap();
        let titles: Vec<String> = c.prepare("SELECT t.title FROM playlist_items i JOIN tracks t ON t.id=i.track_id JOIN playlists p ON p.id=i.playlist_id WHERE p.name='Estrada' ORDER BY pos").unwrap()
            .query_map([], |r| r.get(0)).unwrap().flatten().collect();
        assert_eq!(titles, vec!["Manhã", "Faixa Um"]);
        assert!(c.query_row("SELECT rules FROM playlists WHERE name='Top'", [], |r| r.get::<_, Option<String>>(0)).unwrap().is_some());
        assert_eq!(c.query_row("SELECT name FROM profiles WHERE id=1", [], |r| r.get::<_, String>(0)).unwrap(), "Echo da Ana");
        assert_eq!(c.query_row("SELECT COUNT(*) FROM sync_albums", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(c.query_row("SELECT COUNT(*) FROM sync_playlists", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(c.query_row("SELECT rating FROM tracks WHERE title='Manhã'", [], |r| r.get::<_, i64>(0)).unwrap(), 5);
        assert_eq!(c.query_row("SELECT COUNT(*) FROM favorites", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(db::get_setting(&c, "lastfm_user").as_deref(), Some("ana"));
    }
    // mudança em B volta para A
    st.db.lock().unwrap().execute("DELETE FROM sync_playlists", []).unwrap();
    tauri::async_runtime::block_on(cloud_sync(b.state(), true)).unwrap();
    let r = tauri::async_runtime::block_on(cloud_sync(a.state(), false)).unwrap();
    assert!(r.pulled_k7);
    assert_eq!(a.state::<AppState>().db.lock().unwrap().query_row("SELECT COUNT(*) FROM sync_playlists", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    tauri::async_runtime::block_on(cloud_logout(b.state())).unwrap();
    assert!(tauri::async_runtime::block_on(cloud_sync(b.state(), false)).is_err());
}

#[test]
fn novidades_05() {
    fixture();
    let root = Path::new("/tmp/k7test05");
    let _ = std::fs::remove_dir_all(root);
    let lib = root.join("lib");
    let card = root.join("card");
    std::fs::create_dir_all(lib.join("Ana/Disco")).unwrap();
    std::fs::create_dir_all(card.join(".echo")).unwrap();
    // áudio de verdade: dois senos com volumes diferentes
    for (i, vol) in [(1, "0.5"), (2, "0.05")] {
        let out = lib.join(format!("Ana/Disco/0{i}.flac"));
        let ok = std::process::Command::new("ffmpeg")
            .args(["-v", "quiet", "-y", "-f", "lavfi", "-i", &format!("sine=frequency=440:duration=6"), "-af", &format!("volume={vol}"),
                   "-metadata", &format!("title=Faixa {i}"), "-metadata", "artist=Ana", "-metadata", "album_artist=Ana", "-metadata", "album=Disco",
                   "-metadata", &format!("track={i}")])
            .arg(&out)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        assert!(ok, "precisa do ffmpeg para o teste");
    }
    let app = app_with(&root.join("data"));
    let st = app.state::<AppState>();
    {
        let c = st.db.lock().unwrap();
        db::set_setting(&c, "library_folders", &serde_json::to_string(&vec![&lib]).unwrap()).unwrap();
        db::set_setting(&c, "card_path", card.to_str().unwrap()).unwrap();
    }
    tauri::async_runtime::block_on(library::scan_library(app.handle().clone(), app.state())).unwrap();
    let key = library::album_key("Ana", "Disco");

    // ReplayGain: a faixa baixa precisa de mais ganho que a alta; ganho de álbum igual nas duas
    let r = tauri::async_runtime::block_on(replaygain::replaygain_scan(app.handle().clone(), app.state(), vec![key.clone()], false)).unwrap();
    assert_eq!(r.tracks, 2, "{:?}", r.errors);
    let gain = |f: &str, k: lofty::tag::ItemKey| -> f64 {
        use lofty::file::TaggedFileExt;
        let t = lofty::read_from_path(lib.join(f)).unwrap();
        t.primary_tag().unwrap().get_string(&k).unwrap().trim_end_matches(" dB").parse().unwrap()
    };
    let (g1, g2) = (gain("Ana/Disco/01.flac", lofty::tag::ItemKey::ReplayGainTrackGain), gain("Ana/Disco/02.flac", lofty::tag::ItemKey::ReplayGainTrackGain));
    assert!(g1.is_finite() && g2.is_finite());
    assert!((g2 - g1 - 20.0).abs() < 0.5, "diferença de 20 dB esperada: {g1} {g2}");
    assert_eq!(gain("Ana/Disco/01.flac", lofty::tag::ItemKey::ReplayGainAlbumGain), gain("Ana/Disco/02.flac", lofty::tag::ItemKey::ReplayGainAlbumGain));
    // silêncio é pulado, não vira "inf dB"
    std::process::Command::new("ffmpeg").args(["-v", "quiet", "-y", "-f", "lavfi", "-i", "anullsrc=r=44100:cl=stereo", "-t", "3", "-metadata", "album=Silencio", "-metadata", "artist=X"])
        .arg(lib.join("Ana/silencio.flac")).status().unwrap();
    tauri::async_runtime::block_on(library::scan_library(app.handle().clone(), app.state())).unwrap();
    let r = tauri::async_runtime::block_on(replaygain::replaygain_scan(app.handle().clone(), app.state(), vec![library::album_key("X", "Silencio")], false)).unwrap();
    assert_eq!((r.tracks, r.skipped), (0, 1));

    // perfis: o cartão ganha um id; outro cartão vira outro perfil; voltar o primeiro troca de volta
    let p1 = profiles::bind_card(&st, &card, "Echo Mini").unwrap();
    assert!(card.join(".k7/device.json").exists());
    sync::set_sync_album(app.state(), key.clone(), true).unwrap();
    let card2 = root.join("card2");
    std::fs::create_dir_all(card2.join(".echo")).unwrap();
    let p2 = profiles::bind_card(&st, &card2, "Echo Mini").unwrap();
    assert_ne!(p1, p2);
    let sel = |st: &AppState| st.db.lock().unwrap().query_row("SELECT COUNT(*) FROM sync_albums", [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(sel(&st), 0, "perfil novo começa vazio");
    profiles::follow_card(&st, &card, "Echo Mini");
    assert_eq!(sel(&st), 1, "o perfil do primeiro cartão guarda a seleção dele");

    // favoritos: K7 → favorites.bin e de volta
    favorites::set_favorite(app.state(), key.clone(), true).unwrap();
    let (_, pushed) = favorites::merge_with_card(&st, &card, true);
    assert_eq!(pushed, 1);
    let bin = std::fs::read(card.join(".echo/favorites.bin")).unwrap();
    assert_eq!(&bin[..4], b"EMFV");
    assert_eq!(u32::from_le_bytes(bin[8..12].try_into().unwrap()), favorites::echo_key("Ana", "Disco"));
    favorites::set_favorite(app.state(), key.clone(), false).unwrap();
    let (pulled, _) = favorites::merge_with_card(&st, &card, false);
    assert_eq!(pulled, 1, "favorito marcado no Echo volta para o K7");

    // backup e restauração
    std::fs::write(card.join(".echo/settings.bin"), b"original").unwrap();
    let b = backup::backup_device(app.state()).unwrap();
    assert!(b.files >= 2);
    std::fs::write(card.join(".echo/settings.bin"), b"estragado").unwrap();
    let n = backup::restore_backup(app.state(), b.name.clone()).unwrap();
    assert!(n >= 2);
    assert_eq!(std::fs::read(card.join(".echo/settings.bin")).unwrap(), b"original");
    assert!(backup::list_backups(app.state()).unwrap().len() >= 2, "restaurar guarda um backup antes");

    // trazer do Echo: música que só existe no cartão
    std::fs::create_dir_all(card.join("Music/Bia/Solo")).unwrap();
    std::process::Command::new("ffmpeg").args(["-v", "quiet", "-y", "-f", "lavfi", "-i", "sine=frequency=330:duration=2", "-metadata", "title=Só no Echo", "-metadata", "artist=Bia", "-metadata", "album=Solo"])
        .arg(card.join("Music/Bia/Solo/01.mp3")).status().unwrap();
    std::fs::write(card.join("Music/Bia/Solo/01.lrc"), "[00:01.00]oi").unwrap();
    tauri::async_runtime::block_on(device_scan::scan_device(app.handle().clone(), app.state())).unwrap();
    let only: Vec<String> = device_scan::device_tracks(app.state(), "music".into()).unwrap().into_iter().filter(|t| t.track_id.is_none()).map(|t| t.rel).collect();
    assert_eq!(only.len(), 1);
    let n = tauri::async_runtime::block_on(importer::import_from_device(app.handle().clone(), app.state(), only)).unwrap();
    assert_eq!(n, 1);
    let dest = lib.join("Do Echo/Bia/Solo");
    assert!(dest.join("01.mp3").exists() && dest.join("01.lrc").exists(), "{:?}", std::fs::read_dir(lib.join("Do Echo")).map(|d| d.flatten().map(|e| e.path()).collect::<Vec<_>>()));

    // estatísticas
    st.db.lock().unwrap().execute("INSERT INTO scrobbles(artist,title,album,duration_s,ts,source,status) VALUES('Ana','Faixa 1','Disco',6,?1,'echo',1)", [chrono::Utc::now().timestamp() - 3600]).unwrap();
    let s = stats::listening_stats(app.state(), Some(7)).unwrap();
    assert_eq!((s.plays, s.from_echo), (1, 1));
    assert_eq!(s.top_albums[0].label, "Disco");
}

#[test]
fn importar_playlists() {
    fixture();
    use crate::plimport::*;
    let root = Path::new("/tmp/k7imp");
    let _ = std::fs::remove_dir_all(root);
    std::fs::create_dir_all(root).unwrap();
    let app = app_with(&root.join("data"));
    let st = app.state::<AppState>();
    {
        let c = st.db.lock().unwrap();
        for (i, (ar, al, ti, d)) in [
            ("Os Mutantes", "Os Mutantes", "Panis et Circenses", 220_000),
            ("Beatles", "Let It Be", "Let It Be", 243_000),
            ("Beyoncé", "I Am... Sasha Fierce", "Halo", 261_000),
            ("Caetano Veloso", "Transa", "You Don't Know Me", 230_000),
            ("Caetano Veloso", "Ao Vivo", "You Don't Know Me", 300_000),
        ].iter().enumerate() {
            c.execute("INSERT INTO tracks(path,title,artist,album_artist,album,album_key,genre,format,duration_ms) VALUES(?1,?2,?3,?3,?4,?5,'','mp3',?6)",
                rusqlite::params![format!("/m/{i}.mp3"), ti, ar, al, library::album_key(ar, al), d]).unwrap();
        }
    }
    let w = |name: &str, body: &[u8]| { let p = root.join(name); std::fs::write(&p, body).unwrap(); p.to_string_lossy().to_string() };
    // Spotify (exportação de dados)
    let sp = w("Playlist1.json", r#"{"playlists":[{"name":"Viagem","items":[
        {"track":{"trackName":"Halo","artistName":"Beyonce","albumName":"I Am... Sasha Fierce"}},
        {"track":{"trackName":"Let It Be - Remastered 2009","artistName":"The Beatles","albumName":"Let It Be"}},
        {"track":null,"episode":{"episodeName":"x"}},
        {"track":{"trackName":"Música que não tenho","artistName":"Ninguém","albumName":""}}]}]}"#.as_bytes());
    // Apple Music / iTunes XML
    let xml = w("Library.xml", r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>Tracks</key><dict>
<key>10</key><dict><key>Track ID</key><integer>10</integer><key>Name</key><string>You Don't Know Me</string><key>Artist</key><string>Caetano Veloso</string><key>Album</key><string>Transa</string><key>Total Time</key><integer>230500</integer></dict>
<key>11</key><dict><key>Track ID</key><integer>11</integer><key>Name</key><string>Panis Et Circenses</string><key>Artist</key><string>Os Mutantes</string></dict>
</dict><key>Playlists</key><array>
<dict><key>Name</key><string>Biblioteca</string><key>Master</key><true/><key>Playlist Items</key><array><dict><key>Track ID</key><integer>10</integer></dict></array></dict>
<dict><key>Name</key><string>Tropicália</string><key>Playlist Items</key><array><dict><key>Track ID</key><integer>11</integer></dict><dict><key>Track ID</key><integer>10</integer></dict></array></dict>
</array></dict></plist>"#.as_bytes());
    // .txt do iTunes (UTF-16, tabulado)
    let txt: Vec<u8> = {
        let s = "Name\tArtist\tAlbum\tTime\r\nHalo\tBeyoncé\tI Am... Sasha Fierce\t261\r\n";
        let mut b = vec![0xFF, 0xFE];
        for u in s.encode_utf16() { b.extend_from_slice(&u.to_le_bytes()); }
        b
    };
    let tx = w("Favoritas.txt", &txt);
    // CSV do TuneMyMusic com duas playlists (YouTube Music / Amazon)
    let csv = w("tunemymusic.csv", "Track name,Artist name,Album,Playlist name,Type,ISRC\nLet It Be,The Beatles,Let It Be,Rock,Playlist,\nHalo,Beyoncé,,Pop,Playlist,\n\"You Don't Know Me\",Caetano Veloso,Transa,Rock,Playlist,\n".as_bytes());
    // Exportify (artistas separados por vírgula)
    let exp = w("exportify.csv", "Track URI,Track Name,Artist Name(s),Album Name,Track Duration (ms)\nspotify:track:1,Halo,\"Beyoncé, Outro\",I Am... Sasha Fierce,261000\n".as_bytes());
    let m3 = w("Mix.m3u8", "#EXTM3U\n#EXTINF:243,The Beatles - Let It Be\n../x/a.mp3\nMusic/Os Mutantes/Os Mutantes/03 Panis et Circenses.flac\n".as_bytes());
    let xs = w("lista.xspf", br#"<?xml version="1.0"?><playlist><title>Lista XSPF</title><trackList><track><title>Halo</title><creator>Beyonc&#233;</creator></track><track><title>Let It Be</title><creator>The Beatles &amp; Friends</creator></track></trackList></playlist>"#);
    let tk = w("takeout.csv", b"Video ID,Playlist Video Creation Timestamp\nabc123,2024-01-01\n");

    let all = playlist_import_preview(app.state(), vec![sp, xml, tx, csv, exp, m3, xs]).unwrap();
    let get = |n: &str| all.iter().find(|l| l.name == n).unwrap_or_else(|| panic!("falta {n}: {:?}", all.iter().map(|l| &l.name).collect::<Vec<_>>()));
    let viagem = get("Viagem");
    assert_eq!((viagem.items.len(), viagem.matched), (3, 2));
    assert_eq!(viagem.items[1].track_id, Some(2), "The Beatles × Beatles e '- Remastered'");
    let tro = get("Tropicália");
    assert_eq!((tro.items.len(), tro.matched), (2, 2));
    assert_eq!(tro.items[1].track_id, Some(4), "álbum certo (Transa) desempata");
    assert!(all.iter().all(|l| l.name != "Biblioteca"), "a lista mestre do iTunes fica de fora");
    assert_eq!(get("Favoritas").matched, 1);
    assert_eq!((get("Rock").matched, get("Pop").matched), (2, 1));
    assert_eq!(get("exportify").matched, 1);
    let mix = get("Mix");
    assert_eq!((mix.items.len(), mix.matched), (2, 2), "{:?}", mix.items);
    let x = get("Lista XSPF");
    assert_eq!(x.matched, 2, "{:?}", x.items);
    let e = playlist_import_preview(app.state(), vec![tk]).unwrap_err();
    assert!(e.contains("TuneMyMusic"), "{e}");

    // criar: ordem mantida, sem repetidas, nome repetido ganha (2)
    let ids = playlist_import_apply(app.state(), vec![
        ToCreate { name: "Viagem".into(), track_ids: vec![3, 2, 3] },
        ToCreate { name: "Viagem".into(), track_ids: vec![1] },
    ]).unwrap();
    let c = st.db.lock().unwrap();
    let names: Vec<String> = c.prepare("SELECT name FROM playlists ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().flatten().collect();
    assert_eq!(names, vec!["Viagem", "Viagem (2)"]);
    let order: Vec<i64> = c.prepare("SELECT track_id FROM playlist_items WHERE playlist_id=?1 ORDER BY pos").unwrap().query_map([ids[0]], |r| r.get(0)).unwrap().flatten().collect();
    assert_eq!(order, vec![3, 2]);
    drop(c);
    let n = playlist_import_missing(root.join("faltam.txt").to_string_lossy().to_string(), all.clone()).unwrap();
    assert_eq!(n, 1);
    assert!(std::fs::read_to_string(root.join("faltam.txt")).unwrap().contains("Ninguém — Música que não tenho"));
}

#[test]
fn relatorio_de_erro() {
    fixture();
    let root = Path::new("/tmp/k7err");
    let _ = std::fs::remove_dir_all(root);
    let app = app_with(&root.join("data"));
    let st = app.state::<AppState>();
    let home = std::env::var("HOME").unwrap();
    errlog::write(&st.data_dir, "erro", &format!("falhou ao abrir {home}/Música/x.mp3 de fulano@exemplo.com"));
    std::fs::write(st.data_dir.join("logs/crash-20261221-100000.txt"), format!("panicked at {home}/k7/src/sync.rs")).unwrap();
    let d = errlog::error_report_draft(app.state());
    assert!(d.log.contains("~/Música/x.mp3") && !d.log.contains(&home), "{}", d.log);
    assert!(d.log.contains("<e-mail>") && !d.log.contains("fulano@"));
    assert!(d.crash.as_deref().unwrap().contains("~/k7/src/sync.rs"));
    let url = errlog::error_report_github_url(app.state(), "Travou ao sincronizar".into(), true);
    assert!(url.starts_with("https://github.com/maybetmarangon/k7/issues/new?labels=bug&title=Travou%20ao%20sincronizar&body="));
    assert!(url.len() < 8000);
    errlog::error_report_dismiss(app.state());
    assert!(errlog::error_report_draft(app.state()).crash.is_none());
}

/// Precisa do K7 Nuvem em http://127.0.0.1:8088/conta. `cargo test relatorio_no_servidor -- --ignored`
#[test]
#[ignore]
fn relatorio_no_servidor() {
    fixture();
    let root = Path::new("/tmp/k7err2");
    let _ = std::fs::remove_dir_all(root);
    let app = app_with(&root.join("data"));
    let st = app.state::<AppState>();
    db::set_setting(&st.db.lock().unwrap(), "cloud_url", "http://127.0.0.1:8088/conta").unwrap();
    errlog::write(&st.data_dir, "erro", "teste do relatório");
    let id = tauri::async_runtime::block_on(errlog::error_report_send(app.state(), "Teste automático".into(), String::new(), true)).unwrap();
    assert_eq!(id.len(), 8);
}
