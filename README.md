<p align="center"><img src="docs/banner.png" alt="K7 — the free desktop companion for the Snowsky Echo Mini on EchoPod" width="820"></p>

# K7

**The free desktop companion for the Snowsky Echo Mini running [EchoPod](https://github.com/BasilSkyWalk/echopod).**
Keep your library on the computer, pick what goes to the player, and sync it in one click.

> **Pre-release.** K7 works with the Echo and Echo Mini today; Nano and Disc support is planned.
> K7 is an independent project. It is not affiliated with Snowsky or with the EchoPod project.

🇧🇷 [Leia em português](README.pt-BR.md) · 🌐 [k7.tmarangon.com](https://k7.tmarangon.com)

<p align="center"><img src="docs/albums.png" width="49%"> <img src="docs/album.png" width="49%"></p>

## What it does

- **Sync** — tick albums, playlists, podcasts and audiobooks; K7 copies only what changed and only deletes what it copied itself. It finishes by running EchoPod's own `echo-sync`, so the player boots with its library and covers ready.
- **On device** — scans the card and shows everything on it, even what you copied by hand; bring player-only songs back to your computer.
- **Podcasts & audiobooks** — subscribe to feeds, keep the newest episodes; audiobook progress and "finished" marks are read back from the Echo.
- **Lyrics** — finds synced lyrics on LRCLIB and writes the `.lrc` files EchoPod shows.
- **Tags & covers** — edit tags, fix whole albums from MusicBrainz, measure loudness and write ReplayGain.
- **Playlists** — regular, smart (rules) and **imported** from Spotify, Apple Music/iTunes, YouTube Music, Amazon Music and others (via their export files or CSV from Exportify/TuneMyMusic/Soundiiz, `.m3u`, `.xspf`).
- **Ratings, favorites & stats** — stars, ♥ albums synced with the Echo's favorites, play counts and listening statistics from the Echo's scrobbler log; Last.fm scrobbling.
- **Player profiles** — each Echo keeps its own selection; K7 switches when it recognizes the card.
- **EchoPod tools** — shows the firmware version, checks for updates and installs the right image (SHA-256 checked); theme gallery and the official theme editor built in; set the Echo's clock; backup and restore the player's settings.
- **Optional account** — K7 Cloud keeps profiles, settings, Echo data and stats in sync across computers.
- English and Portuguese interface.

<p align="center"><img src="docs/stats.png" width="49%"> <img src="docs/device.png" width="49%"></p>

## Download

Installers are on the [Releases](https://github.com/maybetmarangon/k7/releases) page and at [k7.tmarangon.com](https://k7.tmarangon.com):
Windows (`.exe`), Linux (`.deb`, `.AppImage`). macOS (Apple silicon) builds are coming. The app updates itself.

## Build from source

Requirements: Node 22, stable Rust and the [Tauri prerequisites](https://tauri.app/start/prerequisites/).

```bash
npm install
# put EchoPod's echo-sync for your platform in src-tauri/binaries/, e.g.
#   echo-sync-x86_64-pc-windows-msvc.exe  (Windows)
#   echo-sync-x86_64-unknown-linux-gnu    (Linux)
#   echo-sync-aarch64-apple-darwin        (macOS, Apple silicon)
# from https://github.com/BasilSkyWalk/echopod/releases
npm run tauri dev
```

Tests: `cd src-tauri && cargo test`.
Releases are built by GitHub Actions from tags (`.github/workflows/release.yml`).

## Privacy

No analytics, no tracking. See [PRIVACY.md](PRIVACY.md) for every network request the app can make.

## Code signing

Free code signing provided by [SignPath.io](https://signpath.io), certificate by [SignPath Foundation](https://signpath.org). See [CODE_SIGNING_POLICY.md](CODE_SIGNING_POLICY.md).

## License and credits

**K7 — idealizado por tmarangon ([tmarangon.com](https://tmarangon.com)).**

K7 is free software under the [GNU GPL-3.0](LICENSE) with an attribution term under section 7(b): copies and modified versions must keep the notice above visible in the app and in the README ([ADDITIONAL_TERMS.md](ADDITIONAL_TERMS.md)).

- [EchoPod](https://github.com/BasilSkyWalk/echopod) and `echo-sync` by BasilSkyWalk (GPL-3.0) — the firmware this app is made for.
- Lyrics by [LRCLIB](https://lrclib.net); metadata by [MusicBrainz](https://musicbrainz.org) and the [Cover Art Archive](https://coverartarchive.org).
- Built with [Tauri](https://tauri.app), [Lofty](https://github.com/Serial-ATA/lofty-rs), [Symphonia](https://github.com/pdeljanov/Symphonia) and [ebur128](https://github.com/sdroege/ebur128).
- The K7 Cloud server is not part of this repository.
