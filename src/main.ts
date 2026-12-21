// K7 — companion do Echo Mini (EchoPod). Idealizado por tmarangon.
import { invoke, convertFileSrc } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import { openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
import { check as checkUpdate } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";

// ---------- tipos ----------
type Track = {
  id: number; path: string; title: string; artist: string; album_artist: string; album: string;
  album_key: string; genre: string; year: number; disc: number; number: number; duration_ms: number;
  size: number; format: string; device_ok: boolean; on_device: boolean; lyrics: number; rating: number; has_rg: boolean; plays: number;
};
type Album = {
  album_key: string; album: string; album_artist: string; year: number; genre: string; tracks: number;
  duration_ms: number; size: number; cover: string | null; device_ok: boolean; selected: boolean; on_device: number; favorite: boolean;
};
type Playlist = { id: number; name: string; tracks: number; duration_ms: number; selected: boolean; smart: boolean };
type Podcast = {
  id: number; title: string; author: string; description: string; image: string | null; feed_url: string;
  keep: number; auto_download: boolean; unplayed: number; downloaded: number; selected: boolean;
};
type Episode = {
  id: number; podcast_id: number; title: string; published: number; url: string; duration_ms: number;
  size: number; local_path: string | null; played: boolean; position_ms: number;
};
type Drive = { root: string; label: string; total: number; free: number };
type DeviceInfo = {
  card: Drive | null; internal: Drive | null; echopod: boolean; model: string | null;
  candidates: Drive[]; manual: boolean; firmware: string | null; profile: string | null;
};
type SyncPlan = {
  copy_files: number; copy_bytes: number; delete_files: number; delete_bytes: number; keep_files: number;
  playlists: number; episodes: number; skipped_unsupported: number; free_bytes: number; fits: boolean;
  card: string | null; played_from_device: number; book_files: number;
};
type QItem = {
  kind: "track" | "episode" | "device"; id: number; path: string; title: string; sub: string; cover?: string | null;
  start_ms?: number; album_key?: string; artist?: string; album?: string; duration_ms?: number;
};

// ---------- utilidades ----------
const $ = <T extends HTMLElement = HTMLElement>(s: string, root: ParentNode = document) =>
  root.querySelector(s) as T;
const $$ = <T extends HTMLElement = HTMLElement>(s: string, root: ParentNode = document) =>
  Array.from(root.querySelectorAll(s)) as T[];
const esc = (s: unknown) =>
  String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!);
const main = $("#main");

function fmtTime(ms: number) {
  const s = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), r = s % 60;
  return h ? `${h}:${String(m).padStart(2, "0")}:${String(r).padStart(2, "0")}` : `${m}:${String(r).padStart(2, "0")}`;
}
function fmtLong(ms: number) {
  const min = Math.round(ms / 60000);
  return min >= 60 ? `${Math.floor(min / 60)} h ${min % 60} min` : `${min} min`;
}
function fmtBytes(b: number) {
  if (b < 1024 * 1024) return `${(b / 1024).toFixed(0)} KB`;
  if (b < 1024 ** 3) return `${(b / 1024 / 1024).toFixed(1)} MB`;
  return `${(b / 1024 ** 3).toFixed(2)} GB`;
}
function fmtDate(ts: number) {
  return ts ? new Date(ts * 1000).toLocaleDateString("pt-BR", { day: "2-digit", month: "short", year: "numeric" }) : "";
}
const img = (p: string | null | undefined) => (p ? (p.startsWith("http") ? p : convertFileSrc(p)) : "");
const initials = (s: string) => esc((s || "?").trim().slice(0, 2).toUpperCase());

let toastTimer = 0;
function toast(msg: string, ms = 3200) {
  const t = $("#toast");
  t.textContent = msg;
  t.classList.add("show");
  clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => t.classList.remove("show"), ms);
}
async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (e) {
    toast(String(e), 5000);
    invoke("log_error", { message: String(e), context: cmd }).catch(() => {});
    throw e;
  }
}
window.addEventListener("error", (e) => { invoke("log_error", { message: `${e.message} (${e.filename?.split("/").pop()}:${e.lineno})`, context: "interface" }).catch(() => {}); });
window.addEventListener("unhandledrejection", (e) => { invoke("log_error", { message: String(e.reason), context: "interface" }).catch(() => {}); });
function closeMenus() {
  $$(".menu").forEach((m) => m.remove());
}
function menu(x: number, y: number, items: ({ label: string; run: () => void } | "-")[]) {
  closeMenus();
  const m = document.createElement("div");
  m.className = "menu";
  for (const it of items) {
    if (it === "-") { m.appendChild(document.createElement("hr")); continue; }
    const b = document.createElement("button");
    b.textContent = it.label;
    b.onclick = () => { closeMenus(); it.run(); };
    m.appendChild(b);
  }
  document.body.appendChild(m);
  const r = m.getBoundingClientRect();
  m.style.left = Math.min(x, innerWidth - r.width - 8) + "px";
  m.style.top = Math.min(y, innerHeight - r.height - 8) + "px";
}
document.addEventListener("click", (e) => {
  if (!(e.target as HTMLElement).closest(".menu")) closeMenus();
});

async function ask(question: string, value = ""): Promise<string | null> {
  // janela própria (o webview não mostra window.prompt em todas as plataformas)
  return new Promise((resolve) => {
    closeMenus();
    const bg = document.createElement("div");
    bg.className = "modal-bg";
    bg.innerHTML = `<div class="modal" style="width:min(440px,92vw)"><div style="margin-bottom:10px;font-weight:600">${esc(question)}</div>
      <input class="field" style="width:100%" value="${esc(value)}" />
      <div class="bar" style="margin:14px 0 0;justify-content:flex-end"><button class="btn" data-a="0">Cancelar</button><button class="btn primary" data-a="1">OK</button></div></div>`;
    document.body.appendChild(bg);
    const input = $<HTMLInputElement>("input", bg);
    setTimeout(() => { input.focus(); input.select(); }, 0);
    const done = (ok: boolean) => { bg.remove(); resolve(ok ? input.value.trim() : null); };
    bg.addEventListener("click", (e) => {
      e.stopPropagation();
      const a = (e.target as HTMLElement).dataset.a;
      if (a) done(a === "1");
      else if (e.target === bg) done(false);
    });
    input.addEventListener("keydown", (e) => { if (e.key === "Enter") done(true); if (e.key === "Escape") { e.stopPropagation(); done(false); } });
  });
}

// ---------- navegação ----------
let current: { view: string; arg?: unknown } = { view: "albums" };
async function go(view: string, arg?: unknown) {
  current = { view, arg };
  closeMenus();
  $$("nav a").forEach((a) => a.classList.toggle("on", a.dataset.view === view && (view !== "playlist" || a.dataset.id === String(arg))));
  main.scrollTop = 0;
  const views: Record<string, (arg?: any) => Promise<void>> = {
    albums: viewAlbums, album: viewAlbum, songs: viewSongs, playlist: viewPlaylist, podcasts: viewPodcasts,
    podcast: viewPodcast, device: viewDevice, themes: viewThemes, settings: viewSettings, ondevice: viewOnDevice,
    audiobooks: viewAudiobooks, book: viewBook, stats: viewStats,
  };
  await (views[view] ?? viewAlbums)(arg);
}
const refresh = () => go(current.view, current.arg);
$$("nav a[data-view]").forEach((a) => (a.onclick = () => go(a.dataset.view!)));
$("#credit-link").onclick = () => openUrl("https://tmarangon.com");

async function loadPlaylistsNav() {
  const pls = await call<Playlist[]>("list_playlists");
  const box = $("#pl-list");
  box.innerHTML = pls.map((p) => `<a data-view="playlist" data-id="${p.id}">${p.smart ? ICON_SMART : ICON_PL}<span>${esc(p.name)}</span></a>`).join("") ||
    `<a style="color:var(--faint);cursor:default">Nenhuma ainda</a>`;
  $$("a[data-id]", box).forEach((a) => (a.onclick = () => go("playlist", Number(a.dataset.id))));
  return pls;
}
const ICON_PL = `<svg class="ic" viewBox="0 0 24 24"><path d="M3 6h12M3 11h12M3 16h7"/><path d="M17 18V8l4-1"/><circle cx="15.5" cy="18" r="1.8"/></svg>`;
const ICON_SMART = `<svg class="ic" viewBox="0 0 24 24"><path d="M12 3l1.8 4.6L18.5 9l-4.7 1.4L12 15l-1.8-4.6L5.5 9l4.7-1.4z"/><path d="M18 15l.8 2 2 .8-2 .8-.8 2-.8-2-2-.8 2-.8z"/></svg>`;
$("#new-pl").onclick = (e) => {
  e.stopPropagation();
  const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
  menu(r.left, r.bottom + 4, [
    { label: "Nova playlist", run: async () => {
      const name = await ask("Nome da nova playlist");
      if (!name) return;
      const id = await call<number>("create_playlist", { name });
      await loadPlaylistsNav();
      go("playlist", id);
    } },
    { label: "Nova playlist inteligente…", run: () => smartEditor(null) },
    "-",
    { label: "Importar playlists (Spotify, Apple Music…)…", run: () => importPlaylists() },
  ]);
};

// ---------- tabela de faixas (compartilhada) ----------
let selection = new Set<number>();
function trackTable(tracks: Track[], opts: { album?: boolean; playlistId?: number; numbers?: boolean } = {}) {
  selection = new Set();
  const cols = `<th class="pp"></th>` + (opts.numbers
    ? `<th class="num">#</th><th>Título</th><th>Artista</th><th class="num">Tempo</th>`
    : `<th>Título</th><th>Artista</th>${opts.album === false ? "" : "<th>Álbum</th>"}<th class="num">Tempo</th>`) +
    `<th class="rt">Nota</th><th class="num" title="Vezes tocada (no Echo e no K7)">♫</th><th class="dv" title="Está no Echo">Echo</th>`;
  const rows = tracks
    .map((t, i) => {
      const warn = (t.lyrics ? ` <span class="lyrtag" title="${t.lyrics & 2 ? "Tem letra em arquivo .lrc" : "Tem letra embutida no arquivo"}${t.lyrics === 3 ? " e embutida" : ""}">${t.lyrics & 2 ? "LRC" : "letra"}</span>` : "") +
        (t.device_ok ? "" : ` <span class="tag" title="O EchoPod não toca .${esc(t.format)}">.${esc(t.format)}</span>`);
      const cells = opts.numbers
        ? `<td class="num">${t.number || ""}</td><td>${esc(t.title)}${warn}</td><td class="muted">${esc(t.artist)}</td>`
        : `<td>${esc(t.title)}${warn}</td><td class="muted">${esc(t.artist)}</td>${opts.album === false ? "" : `<td class="muted">${esc(t.album)}</td>`}`;
      return `<tr class="row" data-i="${i}" data-tid="${t.id}" ${opts.playlistId ? 'draggable="true"' : ""}><td class="pp"><button class="rowplay" title="Tocar">▶</button></td>${cells}<td class="num">${fmtTime(t.duration_ms)}</td><td class="rt">${stars(t.rating)}</td><td class="num muted">${t.plays || ""}</td><td class="dv">${t.on_device ? '<span class="ondev" title="Esta música está no Echo">●</span>' : ""}</td></tr>`;
    })
    .join("");
  const wrap = document.createElement("div");
  wrap.innerHTML = `<table><thead><tr>${cols}</tr></thead><tbody>${rows}</tbody></table>`;
  let last = -1;
  const paint = () => $$("tr.row", wrap).forEach((r) => r.classList.toggle("sel", selection.has(tracks[+r.dataset.i!].id)));
  $$("tr.row", wrap).forEach((r) => {
    const i = +r.dataset.i!;
    r.onclick = (e) => {
      const id = tracks[i].id;
      if (e.shiftKey && last >= 0) {
        const [a, b] = [Math.min(last, i), Math.max(last, i)];
        for (let k = a; k <= b; k++) selection.add(tracks[k].id);
      } else if (e.ctrlKey || e.metaKey) {
        selection.has(id) ? selection.delete(id) : selection.add(id);
      } else {
        selection = new Set([id]);
      }
      last = i;
      paint();
    };
    r.ondblclick = () => playTracks(tracks, i);
    $(".rowplay", r).onclick = (e) => { e.stopPropagation(); playTracks(tracks, i); };
    r.oncontextmenu = async (e) => {
      e.preventDefault();
      if (!selection.has(tracks[i].id)) { selection = new Set([tracks[i].id]); paint(); }
      const ids = tracks.filter((t) => selection.has(t.id)).map((t) => t.id);
      const pls = await call<Playlist[]>("list_playlists");
      const items: ({ label: string; run: () => void } | "-")[] = [
        { label: "Tocar", run: () => playTracks(tracks, i) },
        { label: "Tocar em seguida", run: () => queueNext(tracks.filter((t) => selection.has(t.id))) },
        { label: ids.length > 1 ? `Informações de ${ids.length} músicas…` : "Informações…", run: () => openInfo(ids) },
        { label: ids.length > 1 ? "Trocar a capa…" : "Capa…", run: () => openInfo(ids, "cover") },
        ...(ids.length === 1 ? [{ label: "Letra…", run: () => openInfo(ids, "lyrics") }] : []),
        { label: ids.length > 1 ? `Buscar letras que faltam no LRCLIB (${ids.length})` : "Buscar letra no LRCLIB", run: () => fetchLyrics(ids) },
        { label: "Medir volume (ReplayGain)", run: () => replayGain([...new Set(tracks.filter((t) => selection.has(t.id)).map((t) => t.album_key))], false) },
        "-",
        { label: "Nova playlist com a seleção…", run: async () => {
          const name = await ask("Nome da nova playlist");
          if (!name) return;
          const id = await call<number>("create_playlist", { name });
          await call("add_to_playlist", { id, trackIds: ids });
          await loadPlaylistsNav();
          toast(`${ids.length} faixa(s) em “${name}”`);
        } },
        ...pls.filter((p) => p.id !== opts.playlistId).map((p) => ({
          label: `Adicionar a “${p.name}”`,
          run: async () => { await call("add_to_playlist", { id: p.id, trackIds: ids }); toast(`Adicionado a “${p.name}”`); },
        })),
      ];
      if (opts.playlistId) {
        items.push("-", { label: "Remover da playlist", run: async () => {
          const keep = tracks.filter((t) => !selection.has(t.id)).map((t) => t.id);
          await call("set_playlist_order", { id: opts.playlistId, trackIds: keep });
          refresh();
        } });
      }
      menu(e.clientX, e.clientY, items);
    };
    if (opts.playlistId) {
      r.ondragstart = (e) => e.dataTransfer!.setData("text/plain", String(i));
      r.ondragover = (e) => e.preventDefault();
      r.ondrop = async (e) => {
        e.preventDefault();
        const from = Number(e.dataTransfer!.getData("text/plain"));
        const order = tracks.map((t) => t.id);
        const [moved] = order.splice(from, 1);
        order.splice(i, 0, moved);
        await call("set_playlist_order", { id: opts.playlistId, trackIds: order });
        refresh();
      };
    }
  });
  wrap.addEventListener("click", async (e) => {
    const st = (e.target as HTMLElement).closest<HTMLElement>(".rt i");
    if (!st) return;
    e.stopPropagation();
    const row = st.closest<HTMLElement>("tr.row")!;
    const t0 = tracks[+row.dataset.i!];
    const n = Number(st.dataset.n);
    const ids = selection.has(t0.id) && selection.size > 1 ? [...selection] : [t0.id];
    const val = t0.rating === n ? 0 : n;
    await call("set_rating", { ids, rating: val });
    tracks.forEach((t) => { if (ids.includes(t.id)) t.rating = val; });
    $$("tr.row", wrap).forEach((r) => { const t = tracks[+r.dataset.i!]; if (ids.includes(t.id)) $(".rt", r).innerHTML = stars(t.rating); });
  }, true);
  markPlaying(wrap, tracks);
  return wrap;
}
function markPlaying(root: ParentNode, tracks: Track[]) {
  const cur = queue[qi];
  $$("tr.row", root).forEach((r) => {
    const t = tracks[+r.dataset.i!];
    r.classList.toggle("playing", !!cur && cur.kind === "track" && cur.id === t.id);
  });
}

// ---------- Álbuns ----------
let coverOf = new Map<string, string | null>();
let albumMode: "grid" | "flow" = (() => { try { return localStorage.getItem("k7-album-mode") === "flow" ? "flow" : "grid"; } catch { return "grid"; } })();
async function viewAlbums() {
  const albums = await call<Album[]>("list_albums");
  coverOf = new Map(albums.map((a) => [a.album_key, a.cover]));
  const sel = albums.filter((a) => a.selected).length;
  main.innerHTML = `<h1>Álbuns</h1><p class="sub">${albums.length} álbuns · ${sel} marcados para o Echo</p>
    <div class="bar"><input class="field" id="flt" placeholder="Filtrar álbuns ou artistas" />
      <span class="seg"><button class="btn ${albumMode === "grid" ? "on" : ""}" data-mode="grid">Grade</button><button class="btn ${albumMode === "flow" ? "on" : ""}" data-mode="flow">Cover Flow</button></span>
      <span class="grow"></span>
      <button class="btn" id="miss-on" title="Marca os álbuns que ainda não estão (inteiros) no Echo">Marcar os que faltam no Echo</button><button class="btn" id="all-on">Marcar todos</button><button class="btn" id="all-off">Desmarcar todos</button></div>
    ${albums.length ? `<div class="grid" id="grid"></div>` : emptyLibrary()}`;
  bindEmptyLibrary();
  const grid = $("#grid");
  $$("button[data-mode]").forEach((b) => (b.onclick = () => {
    albumMode = b.dataset.mode as "grid" | "flow";
    try { localStorage.setItem("k7-album-mode", albumMode); } catch { /* ok */ }
    refresh();
  }));
  const draw = (q = "") => {
    if (!grid) return;
    const ql = q.toLowerCase();
    const shown = albums.filter((a) => !ql || a.album.toLowerCase().includes(ql) || a.album_artist.toLowerCase().includes(ql));
    if (albumMode === "flow") { coverFlow(shown, grid); return; }
    grid.className = "grid";
    grid.innerHTML = shown
      .map((a) => `<div class="card" data-k="${esc(a.album_key)}">
        <div class="cover" style="${a.cover ? `background-image:url('${img(a.cover)}')` : ""}">${a.cover ? "" : initials(a.album)}</div>
        <button class="chk ${a.selected ? "on" : ""}" title="${a.selected ? "Marcado para o Echo — clique para tirar" : "Levar para o Echo"}">${a.selected ? "✓" : "＋"}</button>
        ${a.on_device ? `<i class="devbadge" title="${a.on_device} de ${a.tracks} faixas estão no Echo">${a.on_device >= a.tracks ? "no Echo" : `${a.on_device}/${a.tracks} no Echo`}</i>` : ""}
        ${a.favorite ? `<i class="favbadge" title="Favorito">♥</i>` : ""}<b>${esc(a.album)}</b><span>${esc(a.album_artist)}${a.year ? " · " + a.year : ""}${a.device_ok ? "" : ' · <span class="tag">formato</span>'}</span></div>`)
      .join("");
    $$(".card", grid).forEach((c) => {
      const a = albums.find((x) => x.album_key === c.dataset.k)!;
      c.onclick = () => go("album", a.album_key);
      $(".chk", c).onclick = async (e) => {
        e.stopPropagation();
        a.selected = !a.selected;
        await call("set_sync_album", { albumKey: a.album_key, on: a.selected });
        const b = $(".chk", c);
        b.classList.toggle("on", a.selected);
        b.textContent = a.selected ? "✓" : "＋";
        $(".sub").textContent = `${albums.length} álbuns · ${albums.filter((x) => x.selected).length} marcados para o Echo`;
      };
    });
  };
  draw();
  $<HTMLInputElement>("#flt").oninput = (e) => draw((e.target as HTMLInputElement).value);
  $("#all-on").onclick = async () => { await call("set_sync_all_albums", { on: true }); refresh(); };
  $("#all-off").onclick = async () => { await call("set_sync_all_albums", { on: false }); refresh(); };
  $("#miss-on").onclick = async () => {
    const n = await call<number>("set_sync_missing_albums");
    toast(n ? `${n} álbum(ns) que não estão no Echo foram marcados` : "Todos os álbuns já estão no Echo (escaneie o aparelho se tiver dúvida)");
    refresh();
  };
}
function emptyLibrary() {
  return `<div class="empty"><p><b>Sua biblioteca está vazia.</b></p><p>Escolha a pasta onde ficam suas músicas no computador.</p>
    <button class="btn primary" id="add-folder">Adicionar pasta de músicas</button></div>`;
}
function bindEmptyLibrary() {
  const b = $("#add-folder");
  if (b) b.onclick = addLibraryFolder;
}
async function addLibraryFolder() {
  const dir = await openDialog({ directory: true, multiple: false, title: "Pasta de músicas" });
  if (!dir || Array.isArray(dir)) return;
  const folders = await call<string[]>("get_library_folders");
  if (!folders.includes(dir)) folders.push(dir);
  await call("set_library_folders", { folders });
  await scan();
}
async function scan() {
  toast("Lendo a biblioteca…", 60000);
  const since = Math.floor(Date.now() / 1000) - 5;
  const n = await call<number>("scan_library");
  autoLyrics(since);
  toast(`Biblioteca atualizada · ${n} arquivos`);
  refresh();
}

async function viewAlbum(key: string) {
  const tracks = await call<Track[]>("list_tracks", { albumKey: key });
  if (!tracks.length) return go("albums");
  const cover = coverOf.get(key) ?? (await call<string | null>("album_cover", { albumKey: key }));
  const t0 = tracks[0];
  const total = tracks.reduce((s, t) => s + t.duration_ms, 0);
  const albums = await call<Album[]>("list_albums");
  const me = albums.find((a) => a.album_key === key);
  main.innerHTML = `<div class="bar"><button class="btn" id="back">← Álbuns</button></div>
    <div class="album-head"><div class="cover" style="${cover ? `background-image:url('${img(cover)}')` : ""}">${cover ? "" : initials(t0.album)}</div>
      <div><div class="kicker">Álbum${t0.year ? " · " + t0.year : ""}${t0.genre ? " · " + esc(t0.genre) : ""}</div>
      <h1>${esc(t0.album)}</h1><p class="sub">${esc(t0.album_artist)} · ${tracks.length} faixas · ${fmtLong(total)}</p>
      <div class="bar"><button class="btn primary" id="play">▶ Tocar</button><button class="btn" id="shuffle">Aleatório</button>
      <button class="btn" id="sync">${me?.selected ? "✓ No Echo" : "＋ Levar para o Echo"}</button>
      <button class="btn ${me?.favorite ? "on" : ""}" id="fav" title="Favorito (vai para os favoritos do Echo)">${me?.favorite ? "♥" : "♡"}</button>
      <button class="btn" id="edit-al">Editar álbum…</button><button class="btn" id="mb-al" title="Corrigir tags e capa pelo MusicBrainz">MusicBrainz…</button><button class="btn" id="rg-al" title="Mede o volume e grava o ReplayGain">ReplayGain</button><button class="btn" id="lyr-al">Buscar letras</button><button class="btn" id="cover-al">Trocar capa…</button></div></div></div>`;
  main.appendChild(trackTable(tracks, { numbers: true }));
  $("#back").onclick = () => go("albums");
  $("#play").onclick = () => playTracks(tracks, 0);
  $("#shuffle").onclick = () => playTracks([...tracks].sort(() => Math.random() - 0.5), 0);
  $("#edit-al").onclick = () => openInfo(tracks.map((t) => t.id), "tags");
  $("#lyr-al").onclick = () => fetchLyrics(tracks.map((t) => t.id));
  $("#cover-al").onclick = () => openInfo(tracks.map((t) => t.id), "cover");
  $("#fav").onclick = async () => { await call("set_favorite", { albumKey: key, on: !me?.favorite }); refresh(); };
  $("#mb-al").onclick = () => musicBrainz(key);
  $("#rg-al").onclick = () => replayGain([key], false);
  $("#sync").onclick = async () => {
    await call("set_sync_album", { albumKey: key, on: !me?.selected });
    refresh();
  };
}

// ---------- Músicas ----------
async function viewSongs() {
  main.innerHTML = `<h1>Músicas</h1><p class="sub" id="cnt"></p>
    <div class="bar"><input class="field" id="q" placeholder="Buscar título, artista ou álbum" /><span class="grow"></span>
    <span class="muted" style="color:var(--faint);font-size:12px">Clique com o botão direito para adicionar a uma playlist</span></div><div id="tbl"></div>`;
  const load = async (q = "") => {
    const tracks = await call<Track[]>("list_tracks", { query: q || null });
    $("#cnt").textContent = `${tracks.length} músicas`;
    const box = $("#tbl");
    box.innerHTML = "";
    box.appendChild(tracks.length ? trackTable(tracks) : Object.assign(document.createElement("div"), { innerHTML: emptyLibrary() }));
    bindEmptyLibrary();
  };
  let t = 0;
  $<HTMLInputElement>("#q").oninput = (e) => {
    clearTimeout(t);
    t = window.setTimeout(() => load((e.target as HTMLInputElement).value), 200);
  };
  await load();
}

// ---------- Playlist ----------
async function viewPlaylist(id: number) {
  const pls = await call<Playlist[]>("list_playlists");
  const pl = pls.find((p) => p.id === id);
  if (!pl) return go("albums");
  const tracks = await call<Track[]>("playlist_tracks", { id });
  main.innerHTML = `<div class="kicker">${pl.smart ? "Playlist inteligente" : "Playlist"}</div><h1>${esc(pl.name)}</h1>
    <p class="sub">${tracks.length} faixas · ${fmtLong(pl.duration_ms)}</p>
    <div class="bar"><button class="btn primary" id="play" ${tracks.length ? "" : "disabled"}>▶ Tocar</button>
    <button class="btn" id="sync">${pl.selected ? "✓ No Echo" : "＋ Levar para o Echo"}</button>
    ${pl.smart ? `<button class="btn" id="rules">Editar regras…</button>` : ""}
    <span class="grow"></span><button class="btn" id="ren">Renomear</button><button class="btn danger" id="del">Apagar</button></div>`;
  if (pl.smart) {
    main.appendChild(tracks.length ? trackTable(tracks) : Object.assign(document.createElement("div"), { className: "empty", textContent: "Nenhuma música atende às regras agora." }));
    $("#rules").onclick = () => smartEditor(id);
  } else if (tracks.length) main.appendChild(trackTable(tracks, { playlistId: id }));
  else if (!pl.smart) main.insertAdjacentHTML("beforeend", `<div class="empty">Playlist vazia. Em <b>Músicas</b> ou num álbum, selecione faixas e clique com o botão direito → “Adicionar a ${esc(pl.name)}”.<br>Arraste as linhas para mudar a ordem.</div>`);
  $("#play").onclick = () => playTracks(tracks, 0);
  $("#sync").onclick = async () => { await call("set_sync_playlist", { id, on: !pl.selected }); refresh(); };
  $("#ren").onclick = async () => {
    const name = await ask("Novo nome", pl.name);
    if (!name) return;
    await call("rename_playlist", { id, name });
    await loadPlaylistsNav();
    refresh();
  };
  $("#del").onclick = async () => {
    const ok = await ask(`Apagar a playlist “${pl.name}”? (as músicas continuam na biblioteca) — digite SIM`);
    if (ok?.toUpperCase() !== "SIM") return;
    await call("delete_playlist", { id });
    await loadPlaylistsNav();
    go("albums");
  };
}

// ---------- Podcasts ----------
async function viewPodcasts() {
  const pods = await call<Podcast[]>("list_podcasts");
  main.innerHTML = `<h1>Podcasts</h1><p class="sub">Os episódios marcados vão para a estante Podcasts do EchoPod. O que você terminar de ouvir no Echo volta marcado como ouvido.</p>
    <div class="bar"><input class="field" id="url" placeholder="Cole o endereço do feed RSS" style="min-width:360px" />
    <button class="btn primary" id="sub">Assinar</button><span class="grow"></span><button class="btn" id="ref">Atualizar todos</button></div>
    ${pods.length ? `<div class="grid">${pods.map((p) => `<div class="card" data-id="${p.id}">
      <div class="cover" style="${p.image ? `background-image:url('${esc(p.image)}')` : ""}">${p.image ? "" : initials(p.title)}</div>
      <button class="chk ${p.selected ? "on" : ""}" title="Levar para o Echo">${p.selected ? "✓" : "＋"}</button>
      <b>${esc(p.title)}</b><span>${p.unplayed} não ouvidos · ${p.downloaded} baixados</span></div>`).join("")}</div>`
      : `<div class="empty">Nenhum podcast ainda. Cole acima o endereço do feed (RSS) de um podcast.</div>`}`;
  $("#sub").onclick = async () => {
    const url = $<HTMLInputElement>("#url").value.trim();
    if (!url) return;
    toast("Assinando e baixando os episódios mais recentes…", 60000);
    const id = await call<number>("subscribe_podcast", { url });
    toast("Podcast assinado");
    go("podcast", id);
  };
  $("#ref").onclick = async () => {
    toast("Atualizando os feeds…", 60000);
    const probs = await call<string[]>("refresh_podcasts");
    toast(probs.length ? `Atualizado, com ${probs.length} problema(s): ${probs[0]}` : "Podcasts atualizados");
    refresh();
  };
  $$(".card[data-id]").forEach((c) => {
    const p = pods.find((x) => x.id === Number(c.dataset.id))!;
    c.onclick = () => go("podcast", p.id);
    $(".chk", c).onclick = async (e) => {
      e.stopPropagation();
      await call("set_sync_podcast", { id: p.id, on: !p.selected });
      refresh();
    };
  });
}

async function viewPodcast(id: number) {
  const pods = await call<Podcast[]>("list_podcasts");
  const p = pods.find((x) => x.id === id);
  if (!p) return go("podcasts");
  const eps = await call<Episode[]>("list_episodes", { podcastId: id });
  main.innerHTML = `<div class="bar"><button class="btn" id="back">← Podcasts</button></div>
    <div class="album-head"><div class="cover" style="${p.image ? `background-image:url('${esc(p.image)}')` : ""}">${p.image ? "" : initials(p.title)}</div>
    <div><div class="kicker">Podcast${p.author ? " · " + esc(p.author) : ""}</div><h1>${esc(p.title)}</h1>
    <p class="sub">${p.unplayed} não ouvidos · ${p.downloaded} baixados</p>
    <div class="bar"><button class="btn" id="sync">${p.selected ? "✓ No Echo" : "＋ Levar para o Echo"}</button>
      <label>Manter os <input id="keep" type="number" min="1" max="50" value="${p.keep}" style="width:56px" class="field" /> mais recentes</label>
      <label><input id="auto" type="checkbox" ${p.auto_download ? "checked" : ""}/> baixar sozinho</label>
      <button class="btn" id="edit-eps">Editar episódios baixados…</button><button class="btn danger" id="unsub">Cancelar assinatura</button></div></div></div>
    <table><thead><tr><th>Episódio</th><th>Data</th><th class="num">Tempo</th><th style="width:230px"></th></tr></thead><tbody>
    ${eps.map((e, i) => `<tr class="row" data-i="${i}"><td style="${e.played ? "color:var(--faint)" : ""}">${e.played ? "" : "● "}${esc(e.title)}</td>
      <td class="muted">${fmtDate(e.published)}</td><td class="num">${e.duration_ms ? fmtTime(e.duration_ms) : ""}</td>
      <td style="text-align:right">
        ${e.local_path ? `<button class="btn" data-a="play">▶</button><button class="btn" data-a="rm" title="Apagar o arquivo baixado">Apagar</button>`
          : `<button class="btn" data-a="dl">Baixar</button><button class="btn" data-a="stream" title="Ouvir sem baixar">▶</button>`}
        ${e.local_path ? `<button class="btn" data-a="edit" title="Editar tags do arquivo">Editar</button>` : ""}
        <button class="btn" data-a="played">${e.played ? "Não ouvido" : "Ouvido"}</button></td></tr>`).join("")}</tbody></table>`;
  $("#back").onclick = () => go("podcasts");
  const local = eps.filter((e) => e.local_path).map((e) => e.local_path!) ;
  $("#edit-eps").onclick = () => local.length ? openFileEdit(local, { title: `${local.length} episódio(s) de ${p.title}`, mode: "podcast" }) : toast("Nenhum episódio baixado.");
  $("#sync").onclick = async () => { await call("set_sync_podcast", { id, on: !p.selected }); refresh(); };
  const saveOpts = async () => {
    await call("set_podcast_options", { id, keep: Number($<HTMLInputElement>("#keep").value) || 3, autoDownload: $<HTMLInputElement>("#auto").checked });
    toast("Preferências do podcast salvas");
  };
  $("#keep").onchange = saveOpts;
  $("#auto").onchange = saveOpts;
  $("#unsub").onclick = async () => {
    const ok = await ask(`Cancelar a assinatura de “${p.title}” e apagar os episódios baixados? — digite SIM`);
    if (ok?.toUpperCase() !== "SIM") return;
    await call("unsubscribe_podcast", { id });
    go("podcasts");
  };
  $$("tr.row").forEach((r) => {
    const e = eps[+r.dataset.i!];
    $$("button[data-a]", r).forEach((b) => (b.onclick = async () => {
      const a = b.dataset.a;
      if (a === "edit") {
        openFileEdit([e.local_path!], { title: e.title, mode: "podcast" });
      } else if (a === "dl") {
        b.textContent = "…";
        b.setAttribute("disabled", "");
        b.dataset.ep = String(e.id);
        await call("download_episode", { id: e.id });
        refresh();
      } else if (a === "rm") {
        await call("delete_episode_download", { id: e.id });
        refresh();
      } else if (a === "played") {
        await call("set_episode_played", { id: e.id, played: !e.played });
        refresh();
      } else if (a === "play" || a === "stream") {
        playQueue([{ kind: "episode", id: e.id, path: e.local_path ?? e.url, title: e.title, sub: p.title, cover: p.image, start_ms: e.position_ms }], 0);
      }
    }));
  });
}

// ---------- Aparelho ----------
let device: DeviceInfo | null = null;
let firstPollDone = false;
async function pollDevice() {
  try {
    const had = !!device?.card;
    device = await invoke<DeviceInfo>("detect_device");
    $("#dev-dot").classList.toggle("on", !!device.card);
    if (!had && device.card && firstPollDone) onConnect();
    firstPollDone = true;
    $("#eject-nav").hidden = !(device.card || device.internal);
  } catch { /* silencioso */ }
}
let syncLog = "";
let syncing = false;
async function viewDevice() {
  await pollDevice();
  const d = device!;
  if (!d.card) {
    main.innerHTML = `<h1>Echo Mini</h1><p class="sub">Aparelho não encontrado.</p>
      <div class="panel"><h3>Como conectar</h3><ol>
      <li>No Echo, deixe <b>Settings → USB mode</b> em <b>Storage</b>.</li>
      <li>Conecte o cabo USB com o cartão microSD dentro do aparelho.</li>
      <li>O K7 reconhece o cartão pela pasta <code>.echo</code> que o EchoPod cria. Ainda nada? Escolha a unidade abaixo.</li></ol>
      <div class="bar">${d.candidates.map((c) => `<button class="btn" data-root="${esc(c.root)}">${esc(c.label)} · ${fmtBytes(c.total)}</button>`).join("")}
      <button class="btn" id="pick">Escolher pasta…</button></div></div>`;
    $$("button[data-root]").forEach((b) => (b.onclick = async () => { await call("set_card_path", { path: b.dataset.root }); refresh(); }));
    $("#pick").onclick = async () => {
      const dir = await openDialog({ directory: true, title: "Raiz do cartão do Echo Mini" });
      if (typeof dir === "string") { await call("set_card_path", { path: dir }); refresh(); }
    };
    return;
  }
  const card = d.card;
  const used = card.total - card.free;
  main.innerHTML = `<h1>${esc(d.model ?? "Echo Mini")}</h1>
    <p class="sub">${d.echopod ? `EchoPod ${d.firmware ? `<b>${esc(d.firmware)}</b>` : "detectado"}` : "Pasta .echo não encontrada (o EchoPod cria ao ligar com o cartão)"} · cartão em ${esc(card.root)} · perfil <b>${esc(d.profile ?? "—")}</b> <span id="fw-badge"></span></p>
    <div class="panel"><h3>Cartão</h3>
      <div class="meter" id="meter"><i style="width:${(used / card.total) * 100}%;background:var(--soft)"></i><i id="m-new" style="width:0;background:var(--accent)"></i></div>
      <div class="legend"><span><i style="background:var(--soft)"></i>Em uso ${fmtBytes(used)}</span><span><i style="background:var(--accent)"></i>A copiar <b id="lg-new">—</b></span><span>Livre ${fmtBytes(card.free)} de ${fmtBytes(card.total)}</span></div>
      ${d.internal ? `<p class="sub" style="margin:10px 0 0">Memória interna (${esc(d.internal.label)}): ${fmtBytes(d.internal.free)} livres de ${fmtBytes(d.internal.total)}. O K7 grava as músicas no cartão.</p>` : ""}
    </div>
    <div class="panel"><h3>Sincronizar</h3><div id="plan">Calculando…</div>
      <div class="progress" id="prog" hidden><i style="width:0"></i></div><div id="prog-t" class="sub" style="margin:0"></div>
      <div class="bar" style="margin:12px 0 0"><button class="btn primary" id="go" disabled>Sincronizar agora</button>
      <button class="btn" id="eject">⏏ Ejetar</button>
      ${d.manual ? `<button class="btn" id="auto">Voltar à detecção automática</button>` : ""}</div>
      ${syncLog ? `<pre class="log">${esc(syncLog)}</pre>` : ""}</div>
    <div class="panel"><h3>Firmware EchoPod</h3><div id="fw"><p class="sub" style="margin:0 0 10px">Procura a versão mais nova do EchoPod, baixa a imagem certa para o seu modelo, confere o SHA-256 e copia para o Echo.</p>
      <button class="btn" id="fw-check">Procurar versão nova</button></div></div>
    <div class="panel"><h3>Perfis</h3><div id="profiles">…</div></div>
    <div class="panel"><h3>Backup do Echo</h3><p class="sub" style="margin:0 0 10px">Guarda no computador os ajustes, favoritos, marcadores de audiolivro, histórico, temas e playlists do Echo (não as músicas).</p><div id="backups">…</div></div>
    <div class="panel"><h3>Relógio do Echo</h3><p class="sub" style="margin:0 0 10px" id="clk">…</p>
      <div class="bar" style="margin:0"><button class="btn" id="clk-set">Acertar com a hora do computador</button></div></div>
    <div class="panel"><h3>Onde o K7 põe as coisas</h3><dl class="kv">
      <dt>Músicas</dt><dd>/Music/Artista/Álbum/</dd><dt>Podcasts</dt><dd>/Podcasts/Programa/</dd>
      <dt>Audiolivros</dt><dd>/Audiobook/Autor/Livro/</dd><dt>Letras</dt><dd>.lrc ao lado de cada música</dd>
      <dt>Playlists</dt><dd>/Playlists/*.m3u8</dd><dt>Temas</dt><dd>/Themes/*.echotheme</dd><dt>Controle do K7</dt><dd>/.k7/manifest.json</dd></dl>
      <p class="sub" style="margin:10px 0 0">O K7 só apaga arquivos que ele mesmo copiou. O que você colocou à mão no cartão fica intacto.</p></div>`;
  $("#eject").onclick = eject;
  $("#fw-check").onclick = firmwarePanel;
  profilesPanel();
  backupsPanel();
  invoke<Fw>("firmware_check").then((fw) => {
    const b = $("#fw-badge");
    if (b && fw.update_available) { b.innerHTML = `<span class="tag hot">EchoPod ${esc(fw.tag)} disponível</span>`; firmwarePanel(); }
  }).catch(() => {});
  const showClock = async () => {
    const c = await invoke<{ computer: string; pending: string | null }>("device_clock").catch(() => null);
    if (c) $("#clk").innerHTML = `Hora do computador: <b>${esc(c.computer)}</b>.<br>${c.pending ? `Gravado no cartão para o Echo: ${esc(c.pending)}. O Echo pega essa hora quando você ejetar.` : "Nenhuma hora pendente no cartão."} Cada sincronização também acerta o relógio.`;
  };
  showClock();
  $("#clk-set").onclick = async () => {
    const t = await call<string>("set_device_clock");
    toast(`Relógio gravado (${t}). Ejete o Echo para ele pegar a hora.`, 6000);
    showClock();
  };
  if (d.manual) $("#auto").onclick = async () => { await call("set_card_path", { path: null }); refresh(); };
  const plan = await call<SyncPlan>("plan_sync");
  const parts = [
    `<b>${plan.copy_files}</b> arquivo(s) para copiar (${fmtBytes(plan.copy_bytes)})`,
    `<b>${plan.delete_files}</b> para remover (${fmtBytes(plan.delete_bytes)})`,
    `<b>${plan.keep_files}</b> já em dia`,
  ];
  $("#plan").innerHTML = `<p style="margin:0 0 6px">${parts.join(" · ")}</p>
    <p class="sub" style="margin:0">${plan.playlists} playlist(s) · ${plan.episodes} episódio(s) de podcast · ${plan.book_files} arquivo(s) de audiolivros
    ${plan.played_from_device ? ` · ${plan.played_from_device} episódio(s) ouvidos no Echo foram marcados como ouvidos` : ""}
    ${plan.skipped_unsupported ? ` · <span class="tag">${plan.skipped_unsupported} em formato que o EchoPod não toca, ficaram de fora</span>` : ""}</p>
    ${plan.fits ? "" : `<p style="color:#c0392b">Não cabe: faltam ${fmtBytes(plan.copy_bytes - plan.free_bytes - plan.delete_bytes)}. Desmarque alguns álbuns.</p>`}`;
  $("#m-new").style.width = `${Math.min(100, (plan.copy_bytes / card.total) * 100)}%`;
  $("#lg-new").textContent = fmtBytes(plan.copy_bytes);
  const go_ = $<HTMLButtonElement>("#go");
  go_.disabled = !plan.fits || syncing || (plan.copy_files + plan.delete_files === 0 && !!syncLog);
  go_.onclick = async () => {
    syncing = true;
    go_.disabled = true;
    $("#prog").hidden = false;
    try {
      const r = await call<{ copied: number; deleted: number; errors: string[]; echo_sync: string; echo_sync_ok: boolean }>("run_sync");
      syncLog = `Copiados: ${r.copied} · removidos: ${r.deleted}${r.errors.length ? `\n\nProblemas:\n${r.errors.join("\n")}` : ""}\n\n— echo-sync —\n${r.echo_sync}`;
      toast(r.errors.length ? "Sincronizado com avisos" : "Echo sincronizado. Ejete com segurança antes de desconectar.", 6000);
      cloudAfterSync();
    } finally {
      syncing = false;
      if (current.view === "device") refresh();
    }
  };
}

// ---------- Temas ----------
async function viewThemes() {
  main.innerHTML = `<h1>Temas</h1><p class="sub">Temas do EchoPod ficam em <code>/Themes</code> no cartão (até 8). No Echo: Settings → Display → Theme.</p>
    <div class="bar"><button class="btn" id="imp">Importar arquivo .echotheme…</button>
    <button class="btn primary" id="ed">Criar tema no editor…</button></div>
    <div class="panel"><h3>No aparelho</h3><div id="mine">Procurando o cartão…</div></div>
    <h3>Galeria</h3><div class="themes" id="gal">Carregando a galeria…</div>`;
  $("#ed").onclick = () => call("open_theme_editor").then(() => toast("No editor, clique em Download: o K7 instala o tema no Echo na hora.", 7000));
  $("#imp").onclick = async () => {
    const f = await openDialog({ multiple: false, filters: [{ name: "Tema EchoPod", extensions: ["echotheme"] }] });
    if (typeof f !== "string") return;
    const name = await call<string>("import_theme_file", { path: f });
    toast(`Tema “${name}” instalado`);
    loadMine();
  };
  const loadMine = async () => {
    const box = $("#mine");
    try {
      const list = await invoke<{ name: string; size: number }[]>("list_device_themes");
      box.innerHTML = list.length
        ? `<table><tbody>${list.map((t) => `<tr><td>${esc(t.name)}</td><td class="num">${fmtBytes(t.size)}</td><td style="text-align:right"><button class="btn danger" data-n="${esc(t.name)}">Remover</button></td></tr>`).join("")}</tbody></table>
           <p class="sub" style="margin:8px 0 0">${list.length} de 8</p>`
        : `<p class="sub" style="margin:0">Nenhum tema instalado.</p>`;
      $$("button[data-n]", box).forEach((b) => (b.onclick = async () => { await call("remove_device_theme", { name: b.dataset.n }); loadMine(); }));
    } catch (e) {
      box.innerHTML = `<p class="sub" style="margin:0">${esc(e)}</p>`;
    }
  };
  loadMine();
  try {
    const gal = await invoke<{ file: string; name: string; author: string; description: string; preview: string }[]>("theme_gallery");
    $("#gal").innerHTML = gal.map((t, i) => `<div class="theme"><img loading="lazy" src="${esc(t.preview)}" alt="" onerror="this.style.visibility='hidden'" />
      <b>${esc(t.name)}</b><p>${esc(t.author)}${t.description ? " — " + esc(t.description) : ""}</p>
      <button class="btn" data-i="${i}">Instalar no Echo</button></div>`).join("");
    $$("#gal button[data-i]").forEach((b) => (b.onclick = async () => {
      const t = gal[+b.dataset.i!];
      const name = await call<string>("install_gallery_theme", { file: t.file, name: t.name });
      toast(`Tema “${name}” instalado no Echo`);
      loadMine();
    }));
  } catch (e) {
    $("#gal").innerHTML = `<div class="empty">${esc(e)}</div>`;
  }
}

// ---------- Ajustes ----------
async function viewSettings() {
  const folders = await call<string[]>("get_library_folders");
  const info = await call<{ version: string; data_dir: string }>("app_info");
  main.innerHTML = `<h1>Ajustes</h1><p class="sub">K7 ${esc(info.version)}</p>
    <div class="panel"><h3>Pastas de música</h3>
      ${folders.length ? `<table><tbody>${folders.map((f, i) => `<tr><td>${esc(f)}</td><td style="text-align:right"><button class="btn" data-i="${i}">Remover</button></td></tr>`).join("")}</tbody></table>` : `<p class="sub">Nenhuma pasta.</p>`}
      <div class="bar" style="margin:12px 0 0"><button class="btn" id="add">Adicionar pasta…</button><button class="btn primary" id="scan">Reler biblioteca</button></div></div>
    <div class="panel"><h3>Pasta de audiolivros</h3>
      <p class="sub" style="margin:0 0 10px">Organizada como <b>Autor/Livro/arquivos</b>. No Echo eles vão para Audiobook/Autor/Livro.</p>
      <div class="bar" style="margin:0"><code id="ab-folder">—</code><button class="btn" id="ab-pick">Escolher pasta…</button></div></div>
    <div class="panel" id="cloud"><h3>Conta K7 Nuvem</h3><div id="cloud-body">Carregando…</div></div>
    <div class="panel"><h3>Automático</h3><div id="opts"></div></div>
    <div class="panel"><h3>Volume por igual (ReplayGain)</h3><p class="sub" style="margin:0 0 10px">Mede o volume de cada música e grava o ReplayGain nas tags. No Echo, ligue em Settings → Sound → ReplayGain.</p>
      <div class="bar" style="margin:0"><button class="btn" id="rg-miss">Medir as que faltam</button><button class="btn" id="rg-all">Medir a biblioteca toda de novo</button></div></div>
    <div class="panel" id="lfm"><h3>Last.fm</h3><div id="lfm-body">Carregando…</div></div>
    <div class="panel"><h3>Atualizações</h3><p class="sub" style="margin:0 0 10px">O K7 procura versões novas ao abrir.</p>
      <button class="btn" id="upd">Procurar atualização agora</button></div>
    <div class="panel"><h3>Ajuda e erros</h3><p class="sub" style="margin:0 0 10px">Achou um problema? Mande um relatório. Ele leva só a versão do K7, o sistema e o registro do app, sem o seu nome de usuário.</p>
      <label class="check"><input type="checkbox" id="err-auto"/> Enviar sozinho um relatório quando o K7 fechar por erro</label>
      <div class="bar" style="margin:10px 0 0"><button class="btn" id="err-rep">Relatar um problema…</button><button class="btn" id="gh">Código-fonte no GitHub ↗</button></div></div>
    <div class="panel"><h3>Sobre</h3><dl class="kv"><dt>Dados do app</dt><dd>${esc(info.data_dir)}</dd>
      <dt>Licença</dt><dd>GPL-3.0 com aviso de crédito (seção 7b) · código em github.com/maybetmarangon/k7</dd><dt>Firmware</dt><dd>EchoPod, de BasilSkyWalk (GPL-3.0)</dd><dt>Biblioteca no Echo</dt><dd>gerada pelo echo-sync do EchoPod</dd></dl>
      <p class="sub" style="margin:12px 0 0">K7 · idealizado por <a id="tm">tmarangon</a></p></div>`;
  $("#add").onclick = addLibraryFolder;
  $("#scan").onclick = scan;
  $("#tm").onclick = () => openUrl("https://tmarangon.com");
  $$("button[data-i]").forEach((b) => (b.onclick = async () => {
    folders.splice(+b.dataset.i!, 1);
    await call("set_library_folders", { folders });
    await scan();
  }));
  $("#upd").onclick = () => updates(true);
  const abf = await invoke<string | null>("get_audiobook_folder");
  $("#ab-folder").textContent = abf ?? "nenhuma";
  $("#ab-pick").onclick = pickAudiobookFolder;
  renderLastfm();
  renderCloud();
  renderOptions();
  $("#err-rep").onclick = () => reportProblem(false);
  $("#gh").onclick = () => openUrl("https://github.com/maybetmarangon/k7");
  invoke<Record<string, string>>("get_options").then((o) => {
    const c = $<HTMLInputElement>("#err-auto");
    c.checked = o.error_reports_auto === "1";
    c.onchange = () => call("set_option", { key: "error_reports_auto", value: c.checked ? "1" : "0" });
  });
  $("#rg-miss").onclick = () => replayGain([], true);
  $("#rg-all").onclick = () => replayGain([], false);
}

async function updates(manual = false) {
  try {
    const u = await checkUpdate();
    if (!u) { if (manual) toast("O K7 está na versão mais recente"); return; }
    const ok = await ask(`K7 ${u.version} disponível. Baixar e instalar agora? — digite SIM`);
    if (ok?.toUpperCase() !== "SIM") return;
    toast("Baixando a atualização…", 60000);
    await u.downloadAndInstall();
    await relaunch();
  } catch (e) {
    if (manual) toast(`Não consegui procurar atualizações: ${e}`, 5000);
  }
}

// ---------- Informações (tags + sobre o arquivo) ----------
type FileInfo = {
  id: number | null; path: string; title: string; artist: string; album_artist: string; album: string; genre: string;
  year: number; disc: number; number: number; duration_ms: number; size: number; modified: number; file_type: string;
  bitrate_kbps: number | null; sample_rate: number | null; bit_depth: number | null; channels: number | null;
  tag_types: string[]; cover: string | null; device_ok: boolean; on_device: string | null;
};
const FIELDS: [keyof FileInfo, string, boolean][] = [
  ["title", "Título", false], ["artist", "Artista", true], ["album_artist", "Artista do álbum", true], ["album", "Álbum", true],
  ["genre", "Gênero", true], ["year", "Ano", true], ["number", "Faixa nº", false], ["disc", "Disco nº", true],
];
function modal(html: string) {
  closeModal();
  const bg = document.createElement("div");
  bg.className = "modal-bg";
  bg.innerHTML = `<div class="modal">${html}</div>`;
  bg.addEventListener("mousedown", (e) => { if (e.target === bg) closeModal(); });
  document.body.appendChild(bg);
  return $(".modal", bg);
}
function closeModal() { $$(".modal-bg").forEach((m) => m.remove()); }
document.addEventListener("keydown", (e) => { if (e.key === "Escape") closeModal(); });

function fileTab(f: FileInfo) {
  const ch = f.channels === 1 ? "mono" : f.channels === 2 ? "estéreo" : f.channels ? `${f.channels} canais` : "—";
  const rows: [string, string][] = [
    ["Formato", `${f.file_type}${f.device_ok ? "" : " — o EchoPod não toca este formato"}`],
    ["Duração", fmtTime(f.duration_ms)],
    ["Bitrate", f.bitrate_kbps ? `${f.bitrate_kbps} kbps` : "—"],
    ["Taxa de amostragem", f.sample_rate ? `${(f.sample_rate / 1000).toLocaleString("pt-BR")} kHz` : "—"],
    ["Resolução", f.bit_depth ? `${f.bit_depth} bits` : "—"],
    ["Canais", ch],
    ["Tamanho", fmtBytes(f.size)],
    ["Modificado em", f.modified ? new Date(f.modified * 1000).toLocaleString("pt-BR") : "—"],
    ["Tags", f.tag_types.join(", ") || "nenhuma"],
    ["Capa", f.cover ?? "sem capa"],
  ];
  if (f.id !== null) rows.push(["No Echo", f.on_device ?? "não"]);
  return `<dl class="kv">${rows.map(([k, v]) => `<dt>${k}</dt><dd>${esc(v)}</dd>`).join("")}
    <dt>Arquivo</dt><dd style="word-break:break-all">${esc(f.path)}</dd></dl>
    <div class="bar" style="margin:14px 0 0"><button class="btn" id="reveal">Mostrar na pasta</button></div>`;
}

async function openInfo(ids: number[], startTab: "tags" | "file" | "cover" | "lyrics" = "tags") {
  if (!ids.length) return;
  const infos = await Promise.all(ids.slice(0, 500).map((id) => call<FileInfo>("track_info", { id })));
  const multi = infos.length > 1;
  const f = infos[0];
  const common = (k: keyof FileInfo) => {
    const v = (x: FileInfo) => (x[k] === 0 ? "" : String(x[k] ?? ""));
    return infos.every((x) => v(x) === v(f)) ? v(f) : null;
  };
  const tabs: [string, string][] = [["tags", "Detalhes"], ["cover", "Capa"], ...(multi ? [] : [["lyrics", "Letra"], ["file", "Sobre o arquivo"]] as [string, string][])];
  if (multi && (startTab === "lyrics" || startTab === "file")) startTab = "tags";
  const m = modal(`<div class="mhead"><div><div class="kicker">${multi ? `${infos.length} músicas` : esc(f.artist)}</div>
      <h2>${multi ? "Editar várias" : esc(f.title)}</h2></div><button class="x" title="Fechar">×</button></div>
    <div class="tabs">${tabs.map(([k, l]) => `<button data-t="${k}" class="${k === startTab ? "on" : ""}">${l}</button>`).join("")}</div>
    <div data-p="tags" ${startTab === "tags" ? "" : "hidden"}><div class="form">${FIELDS.map(([k, label, batch]) => {
      const c = common(k);
      const dis = multi && !batch;
      return `<label>${label}<input class="field" data-k="${k}" value="${esc(dis ? "" : (c ?? ""))}" ${dis ? "disabled" : ""}
        placeholder="${dis ? "uma por vez" : c === null ? "vários valores" : ""}" ${k === "year" || k === "number" || k === "disc" ? 'inputmode="numeric"' : ""}/></label>`;
    }).join("")}</div>
    <p class="sub" style="margin:12px 0 0">${multi ? "Só os campos que você mudar serão gravados nas músicas." : "As tags são gravadas no próprio arquivo."} Na próxima sincronização o Echo recebe a versão nova.</p>
    <div class="bar" style="margin:14px 0 0;justify-content:flex-end"><button class="btn" data-a="cancel">Cancelar</button><button class="btn primary" data-a="save">Salvar</button></div></div>
    <div data-p="cover" ${startTab === "cover" ? "" : "hidden"}><div class="cover-edit"><div class="cover-big" id="cov"><span class="sub">Carregando…</span></div>
      <div><p class="sub" style="margin-top:0">${multi ? `A capa escolhida será gravada nas ${infos.length} músicas.` : "A capa fica gravada dentro do arquivo (frente do álbum)."} Imagens grandes são reduzidas para 1000 px, tamanho que o EchoPod usa bem.</p>
      <div class="bar"><button class="btn primary" id="cov-pick">Escolher imagem…</button><button class="btn danger" id="cov-rm">Remover capa</button></div>
      <p class="sub" id="cov-info">${multi ? "" : esc(f.cover ?? "sem capa")}</p></div></div></div>
    ${multi ? "" : `<div data-p="lyrics" ${startTab === "lyrics" ? "" : "hidden"}>
      <p class="sub" style="margin-top:0" id="lyr-state">Carregando…</p>
      <textarea class="field lyr-edit" id="lyr-text" spellcheck="false" placeholder="Cole a letra aqui. Para letra sincronizada use o formato LRC: [01:23.45] linha"></textarea>
      <div class="bar" style="margin:12px 0 0"><label class="sub" style="margin:0">Gravar como <select class="field small" id="lyr-target">
        <option value="lrc">arquivo .lrc ao lado da música (o EchoPod mostra)</option><option value="embedded">dentro do arquivo (tag)</option><option value="both">os dois</option></select></label>
        <span class="grow"></span><button class="btn" id="lyr-find">Buscar no LRCLIB</button><button class="btn primary" id="lyr-save">Salvar letra</button></div>
      <div id="lyr-results"></div></div>
    <div data-p="file" ${startTab === "file" ? "" : "hidden"}>${fileTab(f)}</div>`}`);
  $(".x", m).onclick = closeModal;
  $$(".tabs button", m).forEach((b) => (b.onclick = () => {
    $$(".tabs button", m).forEach((x) => x.classList.toggle("on", x === b));
    $$("[data-p]", m).forEach((p) => (p.hidden = p.dataset.p !== b.dataset.t));
  }));
  const reveal = $("#reveal", m);
  if (reveal) reveal.onclick = () => revealItemInDir(f.path);
  // detalhes
  const dirty = new Set<string>();
  $$("input[data-k]", m).forEach((i) => (i.oninput = () => dirty.add(i.dataset.k!)));
  $<HTMLButtonElement>("[data-a=cancel]", m).onclick = closeModal;
  $<HTMLButtonElement>("[data-a=save]", m).onclick = async () => {
    if (!dirty.size) return closeModal();
    const edit: Record<string, string> = {};
    $$<HTMLInputElement>("input[data-k]", m).forEach((i) => { if (dirty.has(i.dataset.k!)) edit[i.dataset.k!] = i.value; });
    const n = await call<number>("save_tags", { ids, edit });
    closeModal();
    toast(`Tags gravadas em ${n} música(s)`);
    refresh();
  };
  // capa
  invoke<string | null>("cover_data", { path: f.path }).then((d) => {
    $("#cov", m).innerHTML = d ? `<img src="${d}" alt="" />` : `<span class="sub">Sem capa</span>`;
  });
  $("#cov-pick", m).onclick = async () => {
    const pick = await openDialog({ multiple: false, title: "Imagem da capa", filters: [{ name: "Imagens", extensions: ["jpg", "jpeg", "png", "webp", "bmp"] }] });
    if (typeof pick !== "string") return;
    const n = await call<number>("set_cover", { ids, imagePath: pick });
    toast(`Capa gravada em ${n} música(s)`);
    const d = await invoke<string | null>("cover_data", { path: f.path });
    $("#cov", m).innerHTML = d ? `<img src="${d}" alt="" />` : "";
    coverOf.clear();
  };
  $("#cov-rm", m).onclick = async () => {
    const ok = await ask(`Remover a capa embutida de ${ids.length} música(s)? — digite SIM`);
    if (ok?.toUpperCase() !== "SIM") return;
    await call("set_cover", { ids, imagePath: null });
    $("#cov", m).innerHTML = `<span class="sub">Sem capa embutida</span>`;
    toast("Capa removida");
  };
  // letra
  if (!multi) {
    const l = await invoke<{ text: string; synced: boolean; source: string; has_lrc: boolean; has_embedded: boolean }>("get_lyrics", { path: f.path }).catch(() => null);
    const where = [l?.has_lrc ? "arquivo .lrc" : "", l?.has_embedded ? "embutida no arquivo" : ""].filter(Boolean).join(" e ");
    $("#lyr-state", m).innerHTML = l?.text ? `Letra ${l.synced ? "<b>sincronizada</b>" : "simples"} · ${where}.${l.has_embedded && !l.has_lrc ? " O EchoPod só mostra .lrc: o K7 cria o .lrc no cartão ao sincronizar." : ""}`
      : "Esta música ainda não tem letra.";
    $<HTMLTextAreaElement>("#lyr-text", m).value = l?.text ?? "";
    if (l?.has_embedded && !l.has_lrc) $<HTMLSelectElement>("#lyr-target", m).value = "embedded";
    $("#lyr-find", m).onclick = async () => {
      const box = $("#lyr-results", m);
      box.innerHTML = `<p class="sub">Procurando no LRCLIB…</p>`;
      const res = await invoke<LrcRec[]>("lrclib_search", { title: f.title, artist: f.artist, album: f.album }).catch((e) => { box.innerHTML = `<p class="sub">${esc(e)}</p>`; return null; });
      if (!res) return;
      if (!res.length) { box.innerHTML = `<p class="sub">Nada encontrado no LRCLIB para “${esc(f.artist)} — ${esc(f.title)}”.</p>`; return; }
      box.innerHTML = `<p class="sub" style="margin:14px 0 6px">${res.length} resultado(s). Clique para usar:</p><div class="lrc-list">${res.map((r, i) => `<button data-i="${i}">
        <b>${esc(r.trackName)}</b> <span>${esc(r.artistName)} · ${esc(r.albumName)} · ${fmtTime(r.duration * 1000)}</span>
        <i class="lyrtag">${r.instrumental ? "instrumental" : r.syncedLyrics ? "sincronizada" : "simples"}</i>${Math.abs(r.duration * 1000 - f.duration_ms) <= 2500 ? ' <i class="lyrtag ok">duração confere</i>' : ""}</button>`).join("")}</div>`;
      $$(".lrc-list button", box).forEach((b) => (b.onclick = () => {
        const r = res[+b.dataset.i!];
        $<HTMLTextAreaElement>("#lyr-text", m).value = r.syncedLyrics || r.plainLyrics || "";
        $<HTMLSelectElement>("#lyr-target", m).value = "lrc";
        toast("Letra colocada no campo. Confira e clique em Salvar letra.");
      }));
    };
    $("#lyr-save", m).onclick = async () => {
      await call("save_lyrics", { id: f.id, text: $<HTMLTextAreaElement>("#lyr-text", m).value, target: $<HTMLSelectElement>("#lyr-target", m).value });
      toast("Letra salva");
      lyricsFor = "";
      renderPanel();
      closeModal();
      refresh();
    };
  }
}
async function openFileInfo(path: string) {
  const f = await call<FileInfo>("file_info", { path });
  const m = modal(`<div class="mhead"><div><div class="kicker">${esc(f.artist)} — ${esc(f.album)}</div><h2>${esc(f.title)}</h2></div>
    <button class="x" title="Fechar">×</button></div><div class="tabs"><button class="on">Sobre o arquivo</button></div>${fileTab({ ...f, id: null })}`);
  $(".x", m).onclick = closeModal;
  $("#reveal", m).onclick = () => revealItemInDir(f.path);
}
document.addEventListener("keydown", (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "i" && selection.size && !$(".modal-bg")) {
    e.preventDefault();
    openInfo([...selection]);
  }
});

// ---------- Cover Flow ----------
let cfIndex = 0;
let cfKeys: ((e: KeyboardEvent) => void) | null = null;
function coverFlow(albums: Album[], host: HTMLElement) {
  host.className = "";
  if (!albums.length) { host.innerHTML = `<div class="empty">Nada encontrado.</div>`; return; }
  cfIndex = Math.min(cfIndex, albums.length - 1);
  host.innerHTML = `<div class="cf"><div class="cf-stage"></div>
    <div class="cf-cap"><b></b><span></span>
      <div class="bar" style="justify-content:center;margin:12px 0 0"><button class="btn" data-a="play">▶ Tocar</button><button class="btn" data-a="open">Abrir álbum</button><button class="btn" data-a="sync"></button></div></div>
    <input class="cf-range" type="range" min="0" max="${albums.length - 1}" value="${cfIndex}" /></div>`;
  const stage = $(".cf-stage", host);
  const range = $<HTMLInputElement>(".cf-range", host);
  const els = new Map<number, HTMLElement>();
  const make = (i: number) => {
    const a = albums[i];
    const el = document.createElement("div");
    el.className = "cf-item";
    if (a.cover) el.style.backgroundImage = `url('${img(a.cover)}')`;
    else el.innerHTML = `<span>${initials(a.album)}</span>`;
    el.onclick = () => (i === cfIndex ? go("album", a.album_key) : set(i));
    stage.appendChild(el);
    return el;
  };
  const layout = () => {
    const W = 9;
    for (const [i, el] of els) if (Math.abs(i - cfIndex) > W) { el.remove(); els.delete(i); }
    for (let i = Math.max(0, cfIndex - W); i <= Math.min(albums.length - 1, cfIndex + W); i++) {
      const el = els.get(i) ?? make(i);
      els.set(i, el);
      const off = i - cfIndex, abs = Math.abs(off), sg = Math.sign(off);
      el.style.transform = off === 0
        ? "translateX(-50%)"
        : `translateX(calc(-50% + ${sg * (170 + (abs - 1) * 56)}px)) translateZ(-140px) rotateY(${-sg * 62}deg)`;
      el.style.zIndex = String(100 - abs);
      el.classList.toggle("on", off === 0);
    }
    const a = albums[cfIndex];
    $(".cf-cap b", host).textContent = a.album;
    $(".cf-cap span", host).textContent = `${a.album_artist}${a.year ? " · " + a.year : ""}${a.on_device ? " · no Echo" : ""}`;
    $("[data-a=sync]", host).textContent = a.selected ? "✓ Marcado para o Echo" : "＋ Levar para o Echo";
    range.value = String(cfIndex);
  };
  const set = (i: number) => { cfIndex = Math.max(0, Math.min(albums.length - 1, i)); layout(); };
  range.oninput = () => set(Number(range.value));
  let wheelAcc = 0;
  stage.addEventListener("wheel", (e) => {
    e.preventDefault();
    wheelAcc += Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY;
    if (Math.abs(wheelAcc) > 40) { set(cfIndex + Math.sign(wheelAcc)); wheelAcc = 0; }
  }, { passive: false });
  if (cfKeys) document.removeEventListener("keydown", cfKeys);
  cfKeys = (e: KeyboardEvent) => {
    if (current.view !== "albums" || albumMode !== "flow" || (e.target as HTMLElement).tagName === "INPUT" && e.target !== range) return;
    if (e.key === "ArrowRight") { e.preventDefault(); set(cfIndex + 1); }
    if (e.key === "ArrowLeft") { e.preventDefault(); set(cfIndex - 1); }
    if (e.key === "Enter") go("album", albums[cfIndex].album_key);
  };
  document.addEventListener("keydown", cfKeys);
  $("[data-a=open]", host).onclick = () => go("album", albums[cfIndex].album_key);
  $("[data-a=play]", host).onclick = async () => {
    const t = await call<Track[]>("list_tracks", { albumKey: albums[cfIndex].album_key });
    playTracks(t, 0);
  };
  $("[data-a=sync]", host).onclick = async () => {
    const a = albums[cfIndex];
    a.selected = !a.selected;
    await call("set_sync_album", { albumKey: a.album_key, on: a.selected });
    layout();
  };
  layout();
}

// ---------- No aparelho ----------
type DeviceTrack = {
  rel: string; abs_path: string; drive: string; title: string; artist: string; album_artist: string; album: string;
  year: number; disc: number; number: number; duration_ms: number; size: number; format: string; managed: boolean;
  track_id: number | null; folder: string;
};
type ScanSummary = { files: number; music: number; spoken: number; matched: number; unmatched: number; bytes: number; scanned_at: number };
let devTab = "music";
async function eject() {
  toast("Ejetando o Echo Mini…", 20000);
  try {
    const msg = await invoke<string>("eject_device");
    toast(msg, 5000);
  } catch (e) {
    toast(String(e), 6000);
  }
  await pollDevice();
  if (current.view === "device" || current.view === "ondevice") refresh();
}
$("#eject-nav").onclick = eject;

async function runDeviceScan() {
  toast("Escaneando o Echo…", 60000);
  const s = await call<ScanSummary>("scan_device");
  toast(`Escaneado: ${s.music} músicas e ${s.spoken} episódios`);
  return s;
}
function deviceTable(list: DeviceTrack[], showAlbum = true) {
  const wrap = document.createElement("div");
  wrap.innerHTML = `<table><thead><tr><th class="pp"></th><th>Título</th><th>Artista</th>${showAlbum ? "<th>Álbum</th>" : ""}<th class="num">Tempo</th><th>Biblioteca</th><th></th></tr></thead><tbody>
    ${list.map((t, i) => `<tr class="row" data-i="${i}"><td class="pp"><button class="rowplay" title="Tocar">▶</button></td>
      <td>${esc(t.title)}${t.drive === "internal" ? ' <span class="tag" style="background:var(--panel);color:var(--soft)">memória interna</span>' : ""}</td>
      <td class="muted">${esc(t.artist)}</td>${showAlbum ? `<td class="muted">${esc(t.album)}</td>` : ""}<td class="num">${fmtTime(t.duration_ms)}</td>
      <td class="muted">${t.track_id ? "✓ na biblioteca" : '<span class="tag">só no Echo</span>'}</td>
      <td style="text-align:right"><button class="btn small" data-a="info">Sobre</button></td></tr>`).join("")}</tbody></table>`;
  const items = (): QItem[] => list.map((t) => ({ kind: "device", id: 0, path: t.abs_path, title: t.title, sub: `${t.artist} — ${t.album}` }));
  $$("tr.row", wrap).forEach((r) => {
    const i = +r.dataset.i!;
    r.ondblclick = () => playQueue(items(), i);
    $(".rowplay", r).onclick = () => playQueue(items(), i);
    $("[data-a=info]", r).onclick = () => openFileInfo(list[i].abs_path);
  });
  return wrap;
}
async function viewOnDevice(arg?: { album?: string; artist?: string; playlist?: string }) {
  await pollDevice();
  const d = device!;
  if (!d.card) {
    main.innerHTML = `<h1>No aparelho</h1><div class="empty">Conecte o Echo Mini em modo Armazenamento (Settings → USB mode → Storage) para ver o que está nele.</div>`;
    return;
  }
  let summary = await call<ScanSummary | null>("device_scan_summary");
  if (!summary) summary = await runDeviceScan();
  const tabs: [string, string][] = [["music", "Músicas"], ["albums", "Álbuns"], ["podcasts", "Podcasts"], ["audiobooks", "Audiolivros"], ["playlists", "Playlists"], ["themes", "Temas"]];
  main.innerHTML = `<h1>No aparelho</h1>
    <p class="sub">${summary.music} músicas · ${summary.spoken} episódios · ${fmtBytes(summary.bytes)} · ${summary.unmatched ? `<b>${summary.unmatched}</b> músicas só no Echo (não estão na biblioteca)` : "tudo está na biblioteca"} · escaneado ${new Date(summary.scanned_at * 1000).toLocaleString("pt-BR")}</p>
    <div class="bar"><span class="seg">${tabs.map(([k, l]) => `<button class="btn ${devTab === k ? "on" : ""}" data-tab="${k}">${l}</button>`).join("")}</span>
      <span class="grow"></span><button class="btn" id="rescan">Escanear de novo</button><button class="btn" id="ej">⏏ Ejetar</button></div>
    <div id="devbody"></div>`;
  $$("button[data-tab]").forEach((b) => (b.onclick = () => { devTab = b.dataset.tab!; go("ondevice"); }));
  $("#rescan").onclick = async () => { await runDeviceScan(); refresh(); };
  $("#ej").onclick = eject;
  const body = $("#devbody");
  if (devTab === "music") {
    const list = await call<DeviceTrack[]>("device_tracks", { kind: "music" });
    body.innerHTML = `<div class="bar"><input class="field" id="dq" placeholder="Buscar no aparelho" /><label><input type="checkbox" id="only"/> só o que não está na biblioteca</label><span class="grow"></span><button class="btn" id="bring" title="Copia para o computador as músicas que só existem no Echo">Trazer para o computador (${list.filter((t) => !t.track_id).length})</button></div><div id="dt"></div>`;
    $("#bring").onclick = () => bringHome(list.filter((t) => !t.track_id));
    const draw = () => {
      const q = $<HTMLInputElement>("#dq").value.toLowerCase();
      const only = $<HTMLInputElement>("#only").checked;
      const shown = list.filter((t) => (!only || !t.track_id) && (!q || `${t.title} ${t.artist} ${t.album}`.toLowerCase().includes(q)));
      const box = $("#dt");
      box.innerHTML = "";
      box.appendChild(shown.length ? deviceTable(shown) : Object.assign(document.createElement("div"), { className: "empty", textContent: "Nenhuma música." }));
    };
    $("#dq").oninput = draw;
    $("#only").onchange = draw;
    draw();
  } else if (devTab === "albums") {
    if (arg?.album !== undefined) {
      const list = (await call<DeviceTrack[]>("device_tracks", { kind: "music" }))
        .filter((t) => t.album.toLowerCase() === arg.album!.toLowerCase() && t.album_artist.toLowerCase() === (arg.artist ?? "").toLowerCase());
      body.innerHTML = `<div class="bar"><button class="btn" id="bk">← Álbuns no aparelho</button><b>${esc(arg.album)}</b><span class="muted" style="color:var(--soft)">${esc(arg.artist)}</span></div>`;
      $("#bk").onclick = () => go("ondevice");
      body.appendChild(deviceTable(list, false));
      return;
    }
    const albums = await call<{ album: string; album_artist: string; year: number; tracks: number; size: number; cover: string | null; in_library: number }[]>("device_albums");
    body.innerHTML = albums.length ? `<div class="grid">${albums.map((a, i) => `<div class="card" data-i="${i}">
      <div class="cover" style="${a.cover ? `background-image:url('${img(a.cover)}')` : ""}">${a.cover ? "" : initials(a.album)}</div>
      <b>${esc(a.album)}</b><span>${esc(a.album_artist)} · ${a.tracks} faixas${a.in_library < a.tracks ? ` · <span class="tag">${a.tracks - a.in_library} só no Echo</span>` : ""}</span></div>`).join("")}</div>`
      : `<div class="empty">Nenhum álbum no aparelho.</div>`;
    $$(".card[data-i]", body).forEach((c) => (c.onclick = () => { const a = albums[+c.dataset.i!]; go("ondevice", { album: a.album, artist: a.album_artist }); }));
  } else if (devTab === "podcasts" || devTab === "audiobooks") {
    const books = devTab === "audiobooks";
    const list = await call<DeviceTrack[]>("device_tracks", { kind: books ? "audiobook" : "podcast" });
    const groups = new Map<string, DeviceTrack[]>();
    for (const t of list) { const k = t.folder || "Podcasts"; groups.set(k, [...(groups.get(k) ?? []), t]); }
    body.innerHTML = list.length ? "" : `<div class="empty">${books ? "Nenhum audiolivro no aparelho (pasta Audiobook ou Audiobooks)." : "Nenhum podcast no aparelho (pasta Podcasts)."}</div>`;
    for (const [folder, eps] of groups) {
      body.insertAdjacentHTML("beforeend", `<h3 style="margin:18px 0 6px">${esc(folder.split("/").slice(1).join(" / ") || folder)}</h3>`);
      body.appendChild(deviceTable(eps, false));
    }
  } else if (devTab === "playlists") {
    if (arg?.playlist) {
      const list = await call<DeviceTrack[]>("device_playlist_tracks", { rel: arg.playlist });
      body.innerHTML = `<div class="bar"><button class="btn" id="bk">← Playlists no aparelho</button><b>${esc(arg.playlist)}</b></div>`;
      $("#bk").onclick = () => go("ondevice");
      body.appendChild(list.length ? deviceTable(list) : Object.assign(document.createElement("div"), { className: "empty", textContent: "Nenhuma faixa desta playlist foi encontrada no aparelho." }));
      return;
    }
    const pls = await call<{ name: string; rel: string; entries: number; managed: boolean }[]>("device_playlists");
    body.innerHTML = pls.length ? `<table><thead><tr><th>Playlist</th><th class="num">Faixas</th><th>Origem</th><th>Arquivo</th></tr></thead><tbody>
      ${pls.map((p, i) => `<tr class="row" data-i="${i}" style="cursor:pointer"><td>♫ ${esc(p.name)}</td><td class="num">${p.entries}</td><td class="muted">${p.managed ? "K7" : "outra"}</td><td class="muted">${esc(p.rel)}</td></tr>`).join("")}</tbody></table>`
      : `<div class="empty">Nenhuma playlist (.m3u / .m3u8) no aparelho.</div>`;
    $$("tr.row", body).forEach((r) => (r.onclick = () => go("ondevice", { playlist: pls[+r.dataset.i!].rel })));
  } else {
    const list = await call<{ name: string; size: number }[]>("list_device_themes");
    body.innerHTML = `${list.length ? `<table><tbody>${list.map((t) => `<tr><td>${esc(t.name)}</td><td class="num">${fmtBytes(t.size)}</td></tr>`).join("")}</tbody></table>
      <p class="sub" style="margin:8px 0 0">${list.length} de 8. No Echo: Settings → Display → Theme.</p>` : `<div class="empty">Nenhum tema em /Themes.</div>`}
      <div class="bar" style="margin:14px 0 0"><button class="btn" id="gt">Gerenciar temas…</button></div>`;
    $("#gt").onclick = () => go("themes");
  }
}

// ---------- Audiolivros ----------
type Book = { id: number; author: string; title: string; dir: string; files: number; size: number; duration_ms: number; cover: string | null; selected: boolean; on_device: boolean;
  progress_chapter: number; progress_finished: boolean; progress_ms: number; progress_at: number };
async function pickAudiobookFolder() {
  const dir = await openDialog({ directory: true, multiple: false, title: "Pasta dos audiolivros (Autor/Livro)" });
  if (typeof dir !== "string") return;
  await call("set_audiobook_folder", { folder: dir });
  toast("Lendo os audiolivros…", 60000);
  const n = await call<number>("scan_audiobooks");
  toast(`${n} audiolivro(s) encontrados`);
  go("audiobooks");
}
async function viewAudiobooks() {
  const folder = await call<string | null>("get_audiobook_folder");
  if (!folder) {
    main.innerHTML = `<h1>Audiolivros</h1><div class="empty"><p><b>Onde ficam seus audiolivros no computador?</b></p>
      <p>Escolha a pasta organizada como <b>Autor / Livro / arquivos</b> (um livro também pode ser um único .m4b ou .mp3).<br>No Echo eles vão para <code>Audiobook/Autor/Livro</code> e aparecem na estante Audiobooks.</p>
      <button class="btn primary" id="abp">Escolher a pasta dos audiolivros</button></div>`;
    $("#abp").onclick = pickAudiobookFolder;
    return;
  }
  if (device?.card) await invoke("audiobook_progress").catch(() => {});
  const books = await call<Book[]>("list_audiobooks");
  const authors = new Map<string, Book[]>();
  for (const b of books) authors.set(b.author, [...(authors.get(b.author) ?? []), b]);
  main.innerHTML = `<h1>Audiolivros</h1><p class="sub">${books.length} livros de ${authors.size} autores · ${books.filter((b) => b.selected).length} marcados para o Echo · ${esc(folder)}</p>
    <div class="bar"><input class="field" id="abq" placeholder="Buscar livro ou autor" /><span class="grow"></span>
    <button class="btn" id="abr">Reler a pasta</button><button class="btn" id="abc">Trocar pasta…</button></div><div id="abl"></div>`;
  $("#abr").onclick = async () => { await call("scan_audiobooks"); refresh(); };
  $("#abc").onclick = pickAudiobookFolder;
  const draw = () => {
    const q = $<HTMLInputElement>("#abq").value.toLowerCase();
    const box = $("#abl");
    box.innerHTML = "";
    if (!books.length) { box.innerHTML = `<div class="empty">Nenhum livro encontrado nessa pasta. Confira se está como Autor/Livro.</div>`; return; }
    for (const [author, list] of authors) {
      const shown = list.filter((b) => !q || `${b.author} ${b.title}`.toLowerCase().includes(q));
      if (!shown.length) continue;
      box.insertAdjacentHTML("beforeend", `<h3 class="author">${esc(author)}</h3><div class="grid">${shown.map((b) => `<div class="card" data-id="${b.id}">
        <div class="cover book" style="${b.cover ? `background-image:url('${img(b.cover)}')` : ""}">${b.cover ? "" : initials(b.title)}${progressText(b) ? `<div class="bprog"><i style="width:${b.progress_finished ? 100 : Math.round(((b.progress_chapter + 0.5) / Math.max(1, b.files)) * 100)}%"></i></div>` : ""}</div>
        <button class="chk ${b.selected ? "on" : ""}" title="${b.selected ? "Marcado para o Echo" : "Levar para o Echo"}">${b.selected ? "✓" : "＋"}</button>
        ${b.on_device ? `<i class="devbadge">no Echo</i>` : ""}
        <b>${esc(b.title)}</b><span>${progressText(b) ? esc(progressText(b)) : `${b.files} ${b.files === 1 ? "arquivo" : "capítulos"} · ${fmtLong(b.duration_ms)}`}</span></div>`).join("")}</div>`);
    }
    $$(".card[data-id]", box).forEach((c) => {
      const b = books.find((x) => x.id === Number(c.dataset.id))!;
      c.onclick = () => go("book", b.id);
      $(".chk", c).onclick = async (e) => {
        e.stopPropagation();
        b.selected = !b.selected;
        await call("set_sync_book", { id: b.id, on: b.selected });
        draw();
      };
    });
  };
  $("#abq").oninput = draw;
  draw();
}
async function viewBook(id: number) {
  const books = await call<Book[]>("list_audiobooks");
  const b = books.find((x) => x.id === id);
  if (!b) return go("audiobooks");
  const ch = await call<{ path: string; title: string; duration_ms: number }[]>("book_chapters", { id });
  main.innerHTML = `<div class="bar"><button class="btn" id="back">← Audiolivros</button></div>
    <div class="album-head"><div class="cover book" style="${b.cover ? `background-image:url('${img(b.cover)}')` : ""}">${b.cover ? "" : initials(b.title)}</div>
    <div><div class="kicker">Audiolivro · ${esc(b.author)}</div><h1>${esc(b.title)}</h1>
    <p class="sub">${ch.length} ${ch.length === 1 ? "arquivo" : "capítulos"} · ${fmtLong(b.duration_ms)} · ${fmtBytes(b.size)}</p>
    <div class="bar"><button class="btn primary" id="play">▶ Ouvir</button><button class="btn" id="sync">${b.selected ? "✓ No Echo" : "＋ Levar para o Echo"}</button>
    <button class="btn" id="edit-book">Editar livro…</button></div>${progressText(b) ? `<p class="sub" style="margin:10px 0 0">No Echo: <b>${progressText(b)}</b></p>` : ""}</div></div>
    <table><thead><tr><th class="pp"></th><th>Capítulo</th><th class="num">Tempo</th><th></th></tr></thead><tbody>
    ${ch.map((c, i) => `<tr class="row ${i === b.progress_chapter && !b.progress_finished ? "playing" : ""}" data-i="${i}"><td class="pp"><button class="rowplay">▶</button></td><td>${esc(c.title)}${i === b.progress_chapter && !b.progress_finished ? ' <span class="lyrtag">parou aqui</span>' : ""}</td><td class="num">${fmtTime(c.duration_ms)}</td><td style="text-align:right"><button class="btn small" data-a="ed">Editar</button></td></tr>`).join("")}</tbody></table>`;
  const items = (): QItem[] => ch.map((c) => ({ kind: "episode" as const, id: -1, path: c.path, title: c.title, sub: `${b.title} — ${b.author}`, cover: b.cover }));
  $("#back").onclick = () => go("audiobooks");
  $("#play").onclick = () => playQueue(items(), 0);
  $("#sync").onclick = async () => { await call("set_sync_book", { id, on: !b.selected }); refresh(); };
  $$("tr.row").forEach((r) => {
    const i = +r.dataset.i!;
    r.ondblclick = () => playQueue(items(), i);
    $(".rowplay", r).onclick = () => playQueue(items(), i);
    $("[data-a=ed]", r).onclick = () => openFileEdit([ch[i].path], { title: ch[i].title, mode: "chapter", onSaved: () => refresh() });
  });
  $("#edit-book").onclick = () => openFileEdit(ch.map((c) => c.path), { title: `${b.title} — ${b.author}`, mode: "book", onSaved: () => refresh() });
}
function progressText(b: Book) {
  if (b.progress_finished) return "terminado";
  if (b.progress_chapter < 0) return "";
  return `${b.files > 1 ? `capítulo ${b.progress_chapter + 1} de ${b.files}` : "começado"} · ${fmtTime(b.progress_ms)}`;
}

// ---------- Last.fm (Ajustes) ----------
type LfmStatus = { configured: boolean; connected: boolean; user: string | null; pending: number; sent: number; ignored: number; auto: boolean; clear_log: boolean; last_error: string | null; last_sent: string | null };
async function renderLastfm() {
  const box = $("#lfm-body");
  if (!box) return;
  const st = await call<LfmStatus>("lastfm_status");
  if (!st.configured) {
    box.innerHTML = `<p class="sub" style="margin:0 0 10px">O Last.fm pede uma chave própria de cada app. Crie a sua (é grátis, leva 1 minuto) em
      <a id="lfm-new">last.fm/api/account/create</a> e cole aqui a <b>API key</b> e o <b>Shared secret</b>.</p>
      <div class="form"><label>API key<input class="field" id="lfm-key" /></label><label>Shared secret<input class="field" id="lfm-sec" type="password" /></label></div>
      <div class="bar" style="margin:12px 0 0"><button class="btn primary" id="lfm-save">Salvar</button></div>`;
    $("#lfm-new").onclick = () => openUrl("https://www.last.fm/api/account/create");
    $("#lfm-save").onclick = async () => {
      await call("lastfm_set_keys", { key: $<HTMLInputElement>("#lfm-key").value, secret: $<HTMLInputElement>("#lfm-sec").value });
      renderLastfm();
    };
    return;
  }
  if (!st.connected) {
    box.innerHTML = `<p class="sub" style="margin:0 0 10px">Falta autorizar o K7 na sua conta. Clique em <b>Conectar</b>, confirme no site do Last.fm e volte aqui para clicar em <b>Já autorizei</b>.</p>
      <div class="bar" style="margin:0"><button class="btn primary" id="lfm-con">Conectar ao Last.fm</button><button class="btn" id="lfm-done" disabled>Já autorizei</button>
      <span class="grow"></span><button class="btn" id="lfm-keys">Trocar chaves</button></div>
      ${st.pending ? `<p class="sub" style="margin:10px 0 0">${st.pending} reprodução(ões) esperando para subir.</p>` : ""}`;
    $("#lfm-con").onclick = async () => {
      const url = await call<string>("lastfm_begin_auth");
      openUrl(url);
      $<HTMLButtonElement>("#lfm-done").disabled = false;
    };
    $("#lfm-done").onclick = async () => {
      const user = await call<string>("lastfm_finish_auth");
      toast(`Conectado como ${user}`);
      renderLastfm();
    };
    $("#lfm-keys").onclick = async () => { await call("lastfm_set_keys", { key: "", secret: "" }); renderLastfm(); };
    return;
  }
  const list = await call<{ artist: string; title: string; ts: number; source: string; status: number; message: string }[]>("list_scrobbles", { limit: 40 });
  box.innerHTML = `<p style="margin:0 0 6px">Conectado como <b>${esc(st.user)}</b>${st.last_sent ? ` · último envio ${esc(st.last_sent)}` : ""}</p>
    <p class="sub" style="margin:0 0 10px"><b>${st.pending}</b> na fila · ${st.sent} enviados · ${st.ignored} não aceitos${st.last_error ? ` · <span style="color:#c0392b">${esc(st.last_error)}</span>` : ""}</p>
    <label><input type="checkbox" id="lfm-auto" ${st.auto ? "checked" : ""}/> Enviar sozinho (ao sincronizar, ao ouvir no K7 e ao abrir o app)</label><br>
    <label><input type="checkbox" id="lfm-clear" ${st.clear_log ? "checked" : ""}/> Apagar o .scrobbler.log do Echo depois de guardar (ele recomeça só com as próximas músicas)</label>
    <div class="bar" style="margin:12px 0 0"><button class="btn primary" id="lfm-imp">Ler o Echo e enviar agora</button><span class="grow"></span><button class="btn" id="lfm-out">Desconectar</button></div>
    <p class="sub" style="margin:10px 0 6px">Cada reprodução sobe uma vez só. Puladas, músicas com menos de 30 s e reproduções com mais de 14 dias o Last.fm não aceita.</p>
    ${list.length ? `<table><thead><tr><th>Música</th><th>Quando</th><th>Origem</th><th>Situação</th></tr></thead><tbody>${list.map((x) => `<tr>
      <td>${esc(x.artist)} — ${esc(x.title)}</td><td class="muted">${new Date(x.ts * 1000).toLocaleString("pt-BR")}</td><td class="muted">${x.source === "echo" ? "Echo" : "K7"}</td>
      <td class="muted" title="${esc(x.message)}">${x.status === 1 ? "✓ enviado" : x.status === 0 ? "na fila" : "não aceito"}</td></tr>`).join("")}</tbody></table>` : ""}`;
  const saveOpts = () => call("lastfm_set_options", { auto: $<HTMLInputElement>("#lfm-auto").checked, clearLog: $<HTMLInputElement>("#lfm-clear").checked });
  $("#lfm-auto").onchange = saveOpts;
  $("#lfm-clear").onchange = saveOpts;
  $("#lfm-out").onclick = async () => { await call("lastfm_disconnect"); renderLastfm(); };
  $("#lfm-imp").onclick = async () => {
    let n = 0;
    try { n = await invoke<number>("lastfm_import_device"); } catch { /* sem Echo: só envia a fila */ }
    const r = await call<{ sent: number; ignored: number; too_old: number; error: string | null }>("lastfm_submit");
    toast(r.error ? `Lidas ${n} do Echo. Envio: ${r.error}` : `Lidas ${n} do Echo · ${r.sent} enviadas${r.ignored + r.too_old ? ` · ${r.ignored + r.too_old} não aceitas` : ""}`, 6000);
    renderLastfm();
  };
}

// ---------- Playlists inteligentes ----------
type Cond = { field: string; op: string; value: string };
type Rules = { match: "all" | "any"; conditions: Cond[]; limit: number | null; order: string };
const SMART_FIELDS: [string, string, "text" | "num" | "bool"][] = [
  ["artist", "Artista", "text"], ["album_artist", "Artista do álbum", "text"], ["album", "Álbum", "text"], ["title", "Título", "text"],
  ["genre", "Gênero", "text"], ["format", "Formato", "text"], ["year", "Ano", "num"], ["plays", "Vezes tocada", "num"], ["rating", "Nota (estrelas)", "num"],
  ["last_played_days", "Dias desde a última vez", "num"], ["added_days", "Dias desde que entrou", "num"], ["duration_min", "Duração (min)", "num"],
  ["on_device", "Está no Echo", "bool"], ["has_lyrics", "Tem letra", "bool"], ["favorite", "Álbum favorito", "bool"],
];
const OPS: Record<string, [string, string][]> = {
  text: [["contains", "contém"], ["not_contains", "não contém"], ["is", "é"], ["is_not", "não é"], ["starts", "começa com"]],
  num: [["gt", "maior que"], ["lt", "menor que"], ["eq", "igual a"], ["gte", "a partir de"], ["lte", "até"]],
  bool: [["is_true", "sim"], ["is_false", "não"]],
};
async function smartEditor(id: number | null) {
  const pls = await call<Playlist[]>("list_playlists");
  const pl = id ? pls.find((p) => p.id === id) : null;
  const rules: Rules = (id ? await call<Rules | null>("get_smart_rules", { id }) : null) ??
    { match: "all", conditions: [{ field: "genre", op: "contains", value: "" }], limit: null, order: "artist" };
  const m = modal(`<div class="mhead"><div><div class="kicker">Playlist inteligente</div><h2>${pl ? esc(pl.name) : "Nova playlist inteligente"}</h2></div><button class="x">×</button></div>
    <div class="form" style="margin-top:16px"><label>Nome<input class="field" id="sp-name" value="${esc(pl?.name ?? "")}" placeholder="ex.: Mais tocadas do ano"/></label></div>
    <p style="margin:16px 0 8px">Músicas que atendem a <select class="field small" id="sp-match"><option value="all">todas</option><option value="any">qualquer uma</option></select> das condições:</p>
    <div id="sp-conds"></div><button class="btn small" id="sp-add">＋ Condição</button>
    <div class="bar" style="margin:16px 0 0"><label class="sub" style="margin:0">Ordem <select class="field small" id="sp-order">
      <option value="artist">artista e álbum</option><option value="plays">mais tocadas</option><option value="last_played">tocadas há menos tempo</option>
      <option value="added">adicionadas recentemente</option><option value="year">mais novas</option><option value="random">aleatória (muda 1× por dia)</option></select></label>
      <label class="sub" style="margin:0">Limite <input class="field small" id="sp-limit" type="number" min="0" style="width:80px" value="${rules.limit ?? ""}" placeholder="sem"/> músicas</label></div>
    <p class="sub" id="sp-prev" style="margin:14px 0 0"></p>
    <div class="bar" style="margin:14px 0 0;justify-content:flex-end"><button class="btn" id="sp-cancel">Cancelar</button><button class="btn primary" id="sp-save">Salvar</button></div>`);
  $<HTMLSelectElement>("#sp-match", m).value = rules.match;
  $<HTMLSelectElement>("#sp-order", m).value = rules.order || "artist";
  const box = $("#sp-conds", m);
  const kindOf = (f: string) => SMART_FIELDS.find((x) => x[0] === f)?.[2] ?? "text";
  const read = (): Rules => ({
    match: $<HTMLSelectElement>("#sp-match", m).value as "all" | "any",
    order: $<HTMLSelectElement>("#sp-order", m).value,
    limit: Number($<HTMLInputElement>("#sp-limit", m).value) || null,
    conditions: $$(".cond", box).map((c) => ({ field: $<HTMLSelectElement>(".spf", c).value, op: $<HTMLSelectElement>(".spo", c).value, value: $<HTMLInputElement>(".spv", c)?.value ?? "" })),
  });
  let t = 0;
  const preview = () => { clearTimeout(t); t = window.setTimeout(async () => {
    const [n, ms] = await invoke<[number, number]>("preview_smart", { rules: read() }).catch(() => [0, 0]);
    $("#sp-prev", m).textContent = `Agora: ${n} música(s) · ${fmtLong(ms)}`;
  }, 250); };
  const draw = () => {
    box.innerHTML = rules.conditions.map((c, i) => {
      const k = kindOf(c.field);
      return `<div class="cond" data-i="${i}"><select class="field small spf">${SMART_FIELDS.map(([f, l]) => `<option value="${f}" ${f === c.field ? "selected" : ""}>${l}</option>`).join("")}</select>
        <select class="field small spo">${OPS[k].map(([o, l]) => `<option value="${o}" ${o === c.op ? "selected" : ""}>${l}</option>`).join("")}</select>
        ${k === "bool" ? "" : `<input class="field small spv" value="${esc(c.value)}" ${k === "num" ? 'inputmode="decimal" style="width:90px"' : ""}/>`}
        <button class="x" title="Tirar">×</button></div>`;
    }).join("");
    $$(".cond", box).forEach((row) => {
      const i = +row.dataset.i!;
      $<HTMLSelectElement>(".spf", row).onchange = (e) => { rules.conditions = read().conditions; const f = (e.target as HTMLSelectElement).value; rules.conditions[i] = { field: f, op: OPS[kindOf(f)][0][0], value: "" }; draw(); };
      $(".x", row).onclick = () => { rules.conditions = read().conditions; rules.conditions.splice(i, 1); draw(); };
      $$("select, input", row).forEach((x) => x.addEventListener("input", preview));
    });
    preview();
  };
  $("#sp-add", m).onclick = () => { rules.conditions = read().conditions; rules.conditions.push({ field: "artist", op: "contains", value: "" }); draw(); };
  ["#sp-match", "#sp-order", "#sp-limit"].forEach((s) => $(s, m).addEventListener("input", preview));
  $(".x", m).onclick = closeModal;
  $("#sp-cancel", m).onclick = closeModal;
  $("#sp-save", m).onclick = async () => {
    const newId = await call<number>("save_smart_playlist", { id, name: $<HTMLInputElement>("#sp-name", m).value, rules: read() });
    closeModal();
    await loadPlaylistsNav();
    go("playlist", newId);
  };
  draw();
}

// ---------- editar tags de podcasts e audiolivros (por arquivo) ----------
async function openFileEdit(paths: string[], opt: { title: string; mode: "podcast" | "book" | "chapter"; onSaved?: () => void }) {
  const infos = await Promise.all(paths.slice(0, 300).map((p) => call<FileInfo>("file_info", { path: p })));
  const f = infos[0];
  const multi = infos.length > 1;
  const fields: [keyof FileInfo, string, boolean][] = opt.mode === "book"
    ? [["artist", "Autor", true], ["album", "Livro", true], ["genre", "Gênero", true], ["year", "Ano", true]]
    : opt.mode === "chapter"
      ? [["title", "Título do capítulo", false], ["number", "Nº", false], ["artist", "Autor", true], ["album", "Livro", true]]
      : [["title", "Título do episódio", false], ["artist", "Programa / apresentador", true], ["album", "Programa (álbum)", true], ["genre", "Gênero", true], ["year", "Ano", true], ["number", "Nº do episódio", false]];
  const common = (k: keyof FileInfo) => {
    const v = (x: FileInfo) => (x[k] === 0 ? "" : String(x[k] ?? ""));
    return infos.every((x) => v(x) === v(f)) ? v(f) : null;
  };
  const m = modal(`<div class="mhead"><div><div class="kicker">${opt.mode === "podcast" ? "Podcast" : "Audiolivro"}${multi ? ` · ${infos.length} arquivos` : ""}</div><h2>${esc(opt.title)}</h2></div><button class="x">×</button></div>
    <div class="tabs"><button class="on" data-t="tags">Detalhes</button><button data-t="cover">Capa</button>${multi ? "" : '<button data-t="file">Sobre o arquivo</button>'}</div>
    <div data-p="tags"><div class="form">${fields.map(([k, l, batch]) => { const c = common(k); const dis = multi && !batch;
      return `<label>${l}<input class="field" data-k="${k}" value="${esc(dis ? "" : c ?? "")}" ${dis ? "disabled" : ""} placeholder="${dis ? "um por vez" : c === null ? "vários valores" : ""}"/></label>`; }).join("")}</div>
      ${opt.mode === "book" ? `<p class="sub" style="margin:12px 0 0">Autor vai para Artista e Artista do álbum; Livro vai para Álbum. No K7 e no Echo o livro continua na pasta Autor/Livro do computador.</p>` : ""}
      <div class="bar" style="margin:14px 0 0;justify-content:flex-end"><button class="btn" data-a="c">Cancelar</button><button class="btn primary" data-a="s">Salvar</button></div></div>
    <div data-p="cover" hidden><div class="cover-edit"><div class="cover-big" id="cov"></div><div><p class="sub" style="margin-top:0">A capa fica gravada dentro de ${multi ? `cada um dos ${infos.length} arquivos` : "o arquivo"}.</p>
      <div class="bar"><button class="btn primary" id="cov-pick">Escolher imagem…</button><button class="btn danger" id="cov-rm">Remover capa</button></div></div></div></div>
    ${multi ? "" : `<div data-p="file" hidden>${fileTab({ ...f, id: null })}</div>`}`);
  $(".x", m).onclick = closeModal;
  $$(".tabs button", m).forEach((b) => (b.onclick = () => {
    $$(".tabs button", m).forEach((x) => x.classList.toggle("on", x === b));
    $$("[data-p]", m).forEach((p) => (p.hidden = p.dataset.p !== b.dataset.t));
  }));
  const rv = $("#reveal", m);
  if (rv) rv.onclick = () => revealItemInDir(f.path);
  invoke<string | null>("cover_data", { path: f.path }).then((d) => ($("#cov", m).innerHTML = d ? `<img src="${d}" alt=""/>` : `<span class="sub">Sem capa</span>`));
  const dirty = new Set<string>();
  $$("input[data-k]", m).forEach((i) => (i.oninput = () => dirty.add(i.dataset.k!)));
  $("[data-a=c]", m).onclick = closeModal;
  $("[data-a=s]", m).onclick = async () => {
    if (!dirty.size) return closeModal();
    const edit: Record<string, string> = {};
    $$<HTMLInputElement>("input[data-k]", m).forEach((i) => { if (dirty.has(i.dataset.k!)) edit[i.dataset.k!] = i.value; });
    if (opt.mode === "book" && edit.artist !== undefined) edit.album_artist = edit.artist;
    const n = await call<number>("save_tags_files", { paths, edit });
    closeModal();
    toast(`Tags gravadas em ${n} arquivo(s)`);
    opt.onSaved?.();
  };
  $("#cov-pick", m).onclick = async () => {
    const pick = await openDialog({ multiple: false, filters: [{ name: "Imagens", extensions: ["jpg", "jpeg", "png", "webp", "bmp"] }] });
    if (typeof pick !== "string") return;
    await call("set_cover_files", { paths, imagePath: pick });
    const d = await invoke<string | null>("cover_data", { path: f.path });
    $("#cov", m).innerHTML = d ? `<img src="${d}" alt=""/>` : "";
    toast("Capa gravada");
    opt.onSaved?.();
  };
  $("#cov-rm", m).onclick = async () => {
    await call("set_cover_files", { paths, imagePath: null });
    $("#cov", m).innerHTML = `<span class="sub">Sem capa</span>`;
    toast("Capa removida");
  };
}

// ---------- LRCLIB em lote ----------
type LrcRec = { id: number; trackName: string; artistName: string; albumName: string; duration: number; instrumental: boolean; plainLyrics: string | null; syncedLyrics: string | null };
async function fetchLyrics(ids: number[]) {
  toast(`Buscando letras no LRCLIB (${ids.length})…`, 60000);
  const r = await call<{ synced: number; plain: number; instrumental: number; not_found: number; errors: string[] }>("lrclib_fetch_missing", { ids, overwrite: false });
  const got = r.synced + r.plain;
  toast(`${got} letra(s) salva(s)${r.synced ? ` (${r.synced} sincronizadas)` : ""}${r.not_found ? ` · ${r.not_found} não encontradas` : ""}${r.instrumental ? ` · ${r.instrumental} instrumentais` : ""}${r.errors.length ? ` · ${r.errors[0]}` : ""}`, 7000);
  lyricsFor = "";
  renderPanel();
  refresh();
}

// ---------- Firmware ----------
type Fw = { tag: string; name: string; published: string; notes: string; page: string; model: string; asset: string | null; size: number; installed_by_k7: string | null; pending_on_device: string | null; on_device: string | null; update_available: boolean };
async function firmwarePanel() {
  const box = $("#fw");
  box.innerHTML = `<p class="sub" style="margin:0">Consultando o GitHub do EchoPod…</p>`;
  const fw = await invoke<Fw>("firmware_check").catch((e) => { box.innerHTML = `<p class="sub" style="margin:0">${esc(e)}</p>`; return null; });
  if (!fw) return;
  const notes = fw.notes.split(/\r?\n/).filter((l) => l.trim()).slice(0, 8).map((l) => esc(l.replace(/^#+\s*/, ""))).join("<br>");
  box.innerHTML = `<dl class="kv"><dt>Modelo</dt><dd>${esc(fw.model)}</dd><dt>No seu Echo</dt><dd>${esc(fw.on_device ?? "desconhecida")}${fw.update_available ? ` <span class="tag hot">atualização disponível</span>` : fw.on_device ? " · em dia" : ""}</dd><dt>Versão mais nova</dt><dd>${esc(fw.tag)} · ${esc(fw.published)}</dd>
    <dt>Imagem para o seu modelo</dt><dd>${fw.asset ? `${esc(fw.asset)} · ${fmtBytes(fw.size)}` : "não disponível nesta versão"}</dd>
    <dt>Instalada pelo K7</dt><dd>${esc(fw.installed_by_k7 ?? "nenhuma ainda")}</dd>${fw.pending_on_device ? `<dt>Esperando no Echo</dt><dd>${esc(fw.pending_on_device)} (instala ao ejetar)</dd>` : ""}</dl>
    ${notes ? `<details style="margin:12px 0 0"><summary class="sub">Novidades desta versão</summary><p class="sub" style="margin:8px 0 0">${notes}</p></details>` : ""}
    <div class="bar" style="margin:14px 0 0">${fw.asset ? `<button class="btn primary" id="fw-go">Instalar ${esc(fw.tag)} no Echo</button>` : ""}
      ${fw.pending_on_device ? `<button class="btn" id="fw-cancel">Desistir (apagar a imagem)</button>` : ""}<button class="btn" id="fw-page">Ver no GitHub ↗</button></div>
    <p class="sub" id="fw-msg" style="margin:10px 0 0"></p>`;
  $("#fw-page").onclick = () => openUrl(fw.page);
  const c = $("#fw-cancel");
  if (c) c.onclick = async () => { await call("firmware_cancel"); toast("Imagem apagada; nada será instalado."); firmwarePanel(); };
  const g = $("#fw-go");
  if (g) g.onclick = async () => {
    const ok = await ask(`Instalar o EchoPod ${fw.tag} no seu ${fw.model}? Depois de ejetar, o Echo instala sozinho (não desligue durante a instalação). Digite INSTALAR`);
    if (ok?.toUpperCase() !== "INSTALAR") return;
    g.setAttribute("disabled", "");
    const msg = await call<string>("firmware_install").catch(() => null);
    if (!msg) { g.removeAttribute("disabled"); return; }
    $("#fw-msg").innerHTML = `<b>${esc(msg)}</b> Agora clique em <b>⏏ Ejetar</b> e desconecte. O Echo mostra “Checking…”, depois “Installing update” e “Update installed”. Não desligue até terminar.`;
    toast("Imagem copiada. Ejete o Echo para instalar.", 6000);
  };
}

// ---------- player ----------
const audio = $<HTMLAudioElement>("#audio");
let queue: QItem[] = [];
let original: QItem[] | null = null; // ordem antes do aleatório
let qi = -1;
let shuffleOn = false;
let repeat: "off" | "all" | "one" = "off";
let startedAt = 0;
let scrobbled = false;
const trackItem = (t: Track): QItem => ({
  kind: "track", id: t.id, path: t.path, title: t.title, sub: `${t.artist} — ${t.album}`, cover: coverOf.get(t.album_key),
  album_key: t.album_key, artist: t.artist, album: t.album, duration_ms: t.duration_ms,
});
function playTracks(tracks: Track[], i: number) {
  playQueue(tracks.map(trackItem), i);
}
function queueNext(tracks: Track[]) {
  queue.splice(qi + 1, 0, ...tracks.map(trackItem));
  if (qi < 0) playQueue(queue, 0);
  else { toast(`${tracks.length} faixa(s) tocam em seguida`); renderPanel(); }
}
function playQueue(q: QItem[], i: number) {
  queue = q;
  original = null;
  if (shuffleOn) applyShuffle(i); else load(i);
}
function applyShuffle(startAt: number) {
  original = queue.slice();
  const first = queue[startAt];
  const rest = queue.filter((_, k) => k !== startAt).sort(() => Math.random() - 0.5);
  queue = first ? [first, ...rest] : rest;
  load(0);
}
async function load(i: number) {
  if (i < 0 || i >= queue.length) return;
  savePosition();
  qi = i;
  const it = queue[i];
  audio.src = it.path.startsWith("http") ? it.path : convertFileSrc(it.path);
  if (it.kind === "track" && it.cover === undefined && it.album_key) {
    it.cover = await invoke<string | null>("album_cover", { albumKey: it.album_key }).catch(() => null);
  }
  audio.onloadedmetadata = () => { if (it.start_ms) audio.currentTime = it.start_ms / 1000; };
  audio.playbackRate = it.kind === "track" || it.kind === "device" ? 1 : speed;
  audio.play().catch(() => toast("Não consegui tocar este arquivo aqui no computador."));
  $("#player").hidden = false;
  $("#np-title").textContent = it.title;
  $("#np-sub").textContent = it.sub;
  $<HTMLImageElement>("#np-cover").src = img(it.cover ?? null);
  $$("tr.row[data-tid]").forEach((r) => r.classList.toggle("playing", it.kind === "track" && r.dataset.tid === String(it.id)));
  startedAt = Math.floor(Date.now() / 1000);
  scrobbled = false;
  if (it.artist && (it.kind === "track" || it.kind === "device")) {
    invoke("lastfm_now_playing", { artist: it.artist, title: it.title, album: it.album ?? "", durationS: Math.round((it.duration_ms ?? 0) / 1000) }).catch(() => {});
  }
  lyricsFor = "";
  renderPanel();
}
function savePosition() {
  const it = queue[qi];
  if (it?.kind === "episode" && audio.currentTime > 5) {
    invoke("set_episode_position", { id: it.id, positionMs: Math.floor(audio.currentTime * 1000) }).catch(() => {});
  }
}
function next(auto = false) {
  if (auto && repeat === "one") { audio.currentTime = 0; audio.play(); return; }
  if (qi + 1 < queue.length) load(qi + 1);
  else if (repeat === "all" && queue.length) load(0);
}
$("#btn-play").onclick = () => {
  if (qi < 0) return;
  audio.paused ? audio.play() : audio.pause();
};
$("#btn-next").onclick = () => next();
$("#btn-prev").onclick = () => (audio.currentTime > 3 ? (audio.currentTime = 0) : load(qi - 1));
audio.onplay = () => ($("#btn-play").textContent = "⏸");
audio.onpause = () => { $("#btn-play").textContent = "▶"; savePosition(); };
audio.onended = async () => {
  const it = queue[qi];
  if (it?.kind === "episode") await invoke("set_episode_played", { id: it.id, played: true }).catch(() => {});
  next(true);
};
const seek = $<HTMLInputElement>("#seek");
let seeking = false;
seek.oninput = () => (seeking = true);
seek.onchange = () => {
  if (audio.duration) audio.currentTime = (Number(seek.value) / 1000) * audio.duration;
  seeking = false;
};
audio.ontimeupdate = () => {
  if (!seeking && audio.duration) seek.value = String((audio.currentTime / audio.duration) * 1000);
  $("#np-pos").textContent = fmtTime(audio.currentTime * 1000);
  $("#np-dur").textContent = fmtTime((audio.duration || 0) * 1000);
  // scrobble: regra do Last.fm — música com mais de 30 s, ouvida até a metade ou por 4 minutos
  const it = queue[qi];
  if (!scrobbled && it?.artist && (it.kind === "track" || it.kind === "device") && audio.duration > 30 &&
      (audio.currentTime >= audio.duration / 2 || audio.currentTime >= 240)) {
    scrobbled = true;
    invoke("lastfm_scrobble_app", { artist: it.artist, title: it.title, album: it.album ?? "", durationS: Math.round(audio.duration), startedAt }).catch(() => {});
  }
  syncLyrics();
};
const vol = $<HTMLInputElement>("#vol");
vol.value = localStorage.getItem("k7-vol") ?? "80";
audio.volume = Number(vol.value) / 100;
vol.oninput = () => { audio.volume = Number(vol.value) / 100; try { localStorage.setItem("k7-vol", vol.value); } catch { /* ok */ } };
document.addEventListener("keydown", (e) => {
  const tag = (e.target as HTMLElement).tagName;
  if (tag === "INPUT" || tag === "TEXTAREA") return;
  if (e.code === "Space") { e.preventDefault(); $("#btn-play").click(); }
});
setInterval(savePosition, 15000);

const btnShuffle = $("#btn-shuffle"), btnRepeat = $("#btn-repeat");
btnShuffle.onclick = () => {
  shuffleOn = !shuffleOn;
  btnShuffle.classList.toggle("on", shuffleOn);
  if (qi >= 0) {
    const cur = queue[qi];
    if (shuffleOn) {
      original = queue.slice();
      const rest = queue.filter((_, k) => k !== qi).sort(() => Math.random() - 0.5);
      queue = [cur, ...rest];
      qi = 0;
    } else if (original) {
      queue = original;
      original = null;
      qi = Math.max(0, queue.indexOf(cur));
    }
    renderPanel();
  }
  toast(shuffleOn ? "Aleatório ligado" : "Aleatório desligado", 1500);
};
btnRepeat.onclick = () => {
  repeat = repeat === "off" ? "all" : repeat === "all" ? "one" : "off";
  btnRepeat.classList.toggle("on", repeat !== "off");
  btnRepeat.textContent = repeat === "one" ? "↻¹" : "↻";
  toast(repeat === "off" ? "Repetir desligado" : repeat === "all" ? "Repetir a fila" : "Repetir esta música", 1500);
};
let speed = 1;

// ---------- Tocando agora (letra e fila) ----------
let panelTab: "lyrics" | "queue" = "lyrics";
let lyricsFor = "";
let lrc: { t: number; text: string }[] = [];
let lastLine = -1;
function parseLrc(text: string) {
  let offset = 0;
  const out: { t: number; text: string }[] = [];
  for (const raw of text.split(/\r?\n/)) {
    const off = raw.match(/^\[offset:\s*([+-]?\d+)\]/i);
    if (off) { offset = Number(off[1]) / 1000; continue; }
    const times = [...raw.matchAll(/\[(\d{1,3}):(\d{1,2}(?:[.:]\d{1,3})?)\]/g)];
    if (!times.length) continue;
    const line = raw.replace(/\[[^\]]*\]/g, "").replace(/<\d+:\d+(?:\.\d+)?>/g, "").trim();
    for (const m of times) out.push({ t: Number(m[1]) * 60 + Number(m[2].replace(":", ".")) - offset, text: line });
  }
  return out.sort((a, b) => a.t - b.t);
}
function syncLyrics() {
  if (!lrc.length || panelTab !== "lyrics" || $("#np-panel").hidden) return;
  const t = audio.currentTime;
  let k = -1;
  for (let i = 0; i < lrc.length; i++) { if (lrc[i].t <= t + 0.15) k = i; else break; }
  if (k === lastLine) return;
  lastLine = k;
  $$(".lyr p").forEach((p, i) => p.classList.toggle("on", i === k));
  const el = $$(".lyr p")[k];
  if (el) el.scrollIntoView({ block: "center", behavior: "smooth" });
}
async function renderPanel() {
  const panel = $("#np-panel");
  if (panel.hidden) return;
  const it = queue[qi];
  $$(".np-tabs button", panel).forEach((b) => b.classList.toggle("on", b.dataset.t === panelTab));
  $("#npp-cover", panel).style.backgroundImage = it?.cover ? `url('${img(it.cover)}')` : "";
  $("#npp-title", panel).textContent = it?.title ?? "Nada tocando";
  $("#npp-sub", panel).textContent = it?.sub ?? "";
  const body = $("#npp-body", panel);
  $<HTMLSelectElement>("#npp-speed", panel).value = String(speed);
  if (panelTab === "queue") {
    body.innerHTML = queue.length ? `<ol class="queue">${queue.map((q, i) => `<li class="${i === qi ? "on" : ""}" data-i="${i}">
      <span>${esc(q.title)}</span><small>${esc(q.sub)}</small>${i !== qi ? `<button class="x" data-rm="${i}" title="Tirar da fila">×</button>` : ""}</li>`).join("")}</ol>`
      : `<p class="sub">A fila está vazia.</p>`;
    $$("li[data-i]", body).forEach((li) => (li.onclick = (e) => {
      const rm = (e.target as HTMLElement).dataset.rm;
      if (rm !== undefined) { queue.splice(+rm, 1); if (+rm < qi) qi--; renderPanel(); return; }
      load(+li.dataset.i!);
    }));
    $("li.on", body)?.scrollIntoView({ block: "center" });
    return;
  }
  if (!it) { body.innerHTML = ""; return; }
  if (it.path.startsWith("http")) { body.innerHTML = `<p class="sub">Sem letra para episódios em streaming.</p>`; return; }
  if (lyricsFor !== it.path) {
    lyricsFor = it.path;
    lrc = [];
    lastLine = -1;
    body.innerHTML = `<p class="sub">Procurando a letra…</p>`;
    const l = await invoke<{ text: string; synced: boolean; source: string }>("get_lyrics", { path: it.path }).catch(() => null);
    if (lyricsFor !== it.path) return;
    if (!l || !l.text.trim()) {
      body.innerHTML = `<div class="lyr-empty"><p>Esta música não tem letra.</p>
        ${it.kind === "track" ? `<button class="btn primary" id="find-lyr">Buscar no LRCLIB</button> <button class="btn" id="add-lyr">Colar letra…</button>` : ""}</div>`;
      const fb = $("#find-lyr", body);
      if (fb) fb.onclick = async () => {
        fb.textContent = "Procurando…";
        const r = await call<{ synced: number; plain: number; instrumental: number; not_found: number }>("lrclib_fetch_missing", { ids: [it.id], overwrite: false });
        if (r.synced + r.plain) { toast(r.synced ? "Letra sincronizada encontrada e salva" : "Letra encontrada e salva"); lyricsFor = ""; renderPanel(); }
        else { toast(r.instrumental ? "O LRCLIB marca esta música como instrumental" : "Não achei a letra exata. Tente em Informações → Letra para escolher entre os resultados.", 5000); fb.textContent = "Buscar no LRCLIB"; }
      };
      const b = $("#add-lyr", body);
      if (b) b.onclick = () => openInfo([it.id], "lyrics");
      return;
    }
    const src = l.source === "lrc" ? "arquivo .lrc" : "embutida no arquivo";
    if (l.synced) {
      lrc = parseLrc(l.text);
      body.innerHTML = `<div class="lyr synced">${lrc.map((x) => `<p>${esc(x.text) || "♪"}</p>`).join("")}</div><small class="lyr-src">Letra sincronizada · ${src}</small>`;
      $$(".lyr p", body).forEach((p, i) => (p.onclick = () => { audio.currentTime = lrc[i].t; }));
      syncLyrics();
    } else {
      body.innerHTML = `<div class="lyr">${l.text.split(/\r?\n/).map((x) => `<p>${esc(x) || "&nbsp;"}</p>`).join("")}</div><small class="lyr-src">Letra ${src}</small>`;
    }
  }
}
function togglePanel(tab: "lyrics" | "queue") {
  const panel = $("#np-panel");
  if (!panel.hidden && panelTab === tab) { panel.hidden = true; return; }
  panelTab = tab;
  panel.hidden = false;
  lyricsFor = "";
  renderPanel();
}
$("#btn-lyrics").onclick = () => togglePanel("lyrics");
$("#btn-queue").onclick = () => togglePanel("queue");
$("#np-cover").onclick = () => togglePanel("lyrics");
$(".np-text").onclick = () => togglePanel("lyrics");
$$("#np-panel .np-tabs button").forEach((b) => (b.onclick = () => { panelTab = b.dataset.t as "lyrics" | "queue"; lyricsFor = ""; renderPanel(); }));
$("#npp-close").onclick = () => ($("#np-panel").hidden = true);
$("#npp-info").onclick = () => {
  const it = queue[qi];
  if (!it) return;
  if (it.kind === "track") openInfo([it.id]); else if (!it.path.startsWith("http")) openFileInfo(it.path);
};
$<HTMLSelectElement>("#npp-speed").onchange = (e) => {
  speed = Number((e.target as HTMLSelectElement).value);
  audio.playbackRate = speed;
};

// ---------- progresso na barra lateral ----------
let sideHide = 0;
function sideProgress(label: string, done: number, total: number, finished = false) {
  const box = $("#side-prog");
  box.hidden = false;
  clearTimeout(sideHide);
  $("#side-prog i").style.width = `${total ? Math.min(100, (done / total) * 100) : 100}%`;
  $("#side-prog-t").textContent = label;
  if (finished) sideHide = window.setTimeout(() => (box.hidden = true), 2500);
}

// ---------- eventos do backend ----------
listen<{ done: number; total: number }>("scan-progress", (e) => {
  const { done, total } = e.payload;
  if (total) sideProgress(done >= total ? "Biblioteca atualizada" : `Lendo a biblioteca · ${done} de ${total}`, done, total, done >= total);
});
listen<{ phase: string; done: number; total: number; current: string }>("sync-progress", (e) => {
  const p = e.payload;
  const bar = $("#prog i");
  if (bar) bar.style.width = `${p.total ? (p.done / p.total) * 100 : 100}%`;
  const t = $("#prog-t");
  if (t) t.textContent = `${p.phase}${p.current ? " · " + p.current : ""}`;
  const name = p.current ? p.current.split("/").pop() : "";
  const label = p.phase === "Pronto" ? "Sincronização concluída"
    : p.phase === "Copiando" || p.phase === "Removendo" ? `${p.phase} ${p.done} de ${p.total}${name ? " · " + name : ""}` : p.phase;
  sideProgress(label, p.done, p.total, p.phase === "Pronto");
});
listen<{ done: number; total: number }>("device-scan-progress", (e) => {
  const { done, total } = e.payload;
  if (total) sideProgress(done >= total ? "Echo escaneado" : `Escaneando o Echo · ${done} de ${total}`, done, total, done >= total);
});
listen<{ done: number; total: number }>("audiobook-scan-progress", (e) => {
  const { done, total } = e.payload;
  if (total) sideProgress(done >= total ? "Audiolivros lidos" : `Lendo audiolivros · ${done} de ${total}`, done, total, done >= total);
});
listen<{ done: number; total: number; current: string }>("lyrics-progress", (e) => {
  const { done, total, current } = e.payload;
  if (total) sideProgress(done >= total ? "Busca de letras concluída" : `Letras · ${done + 1} de ${total}${current ? " · " + current : ""}`, done, total, done >= total);
});
listen<{ phase: string; done: number; total: number }>("firmware-progress", (e) => {
  const p = e.payload;
  sideProgress(p.phase === "Baixando" && p.total ? `Firmware · baixando ${Math.round((p.done / p.total) * 100)}%` : `Firmware · ${p.phase}`, p.done, p.total, p.phase === "Conferindo a cópia");
});
listen<{ episode_id: number; done: number; total: number }>("download-progress", (e) => {
  const b = $(`button[data-ep="${e.payload.episode_id}"]`);
  if (b && e.payload.total) b.textContent = `${Math.round((e.payload.done / e.payload.total) * 100)}%`;
  if (e.payload.total) sideProgress(e.payload.done >= e.payload.total ? "Episódio baixado" : `Baixando episódio · ${Math.round((e.payload.done / e.payload.total) * 100)}%`, e.payload.done, e.payload.total, e.payload.done >= e.payload.total);
});

// ---------- início ----------
(async () => {
  await loadPlaylistsNav();
  await pollDevice();
  setInterval(pollDevice, 4000);
  go("albums");
  const opts = await invoke<Record<string, string>>("get_options").catch(() => ({} as Record<string, string>));
  if (opts.onboarded !== "1") {
    const folders = await invoke<string[]>("get_library_folders").catch(() => []);
    if (folders.length) await invoke("set_option", { key: "onboarded", value: "1" }).catch(() => {}); // quem já usava não vê o assistente
    else welcome();
  } else {
    const sent = await invoke<boolean>("error_report_auto").catch(() => false);
    if (!sent) {
      const d = await invoke<{ crash: string | null }>("error_report_draft").catch(() => null);
      if (d?.crash) reportProblem(true);
    }
  }
  setTimeout(() => updates(false), 4000);
  // relê a biblioteca em segundo plano (rápido: só o que mudou) e envia scrobbles pendentes
  setTimeout(async () => {
    const folders = await invoke<string[]>("get_library_folders").catch(() => []);
    if (folders.length) { await invoke("scan_library").catch(() => {}); if (current.view === "albums" || current.view === "songs") refresh(); }
    const lf = await invoke<{ connected: boolean; auto: boolean; pending: number }>("lastfm_status").catch(() => null);
    if (lf?.connected && lf.auto && lf.pending) invoke("lastfm_submit").catch(() => {});
    cloudSync(false, true);
  }, 1500);
})();

// =====================================================================
// 0.5 — notas, ReplayGain, MusicBrainz, perfis, backup, trazer do Echo,
// estatísticas, automações, conta K7 Nuvem e interface em inglês
// =====================================================================
function stars(n: number) {
  return [1, 2, 3, 4, 5].map((i) => `<i data-n="${i}" class="${i <= n ? "on" : ""}">★</i>`).join("");
}

async function replayGain(albumKeys: string[], onlyMissing: boolean) {
  toast("Medindo o volume… (pode levar alguns minutos)", 8000);
  try {
    const r = await call<{ tracks: number; albums: number; skipped: number; errors: string[] }>("replaygain_scan", { albumKeys, onlyMissing });
    toast(`ReplayGain gravado em ${r.tracks} música(s) de ${r.albums} álbum(ns)${r.skipped ? ` · ${r.skipped} puladas (formato)` : ""}${r.errors.length ? ` · ${r.errors.length} com erro` : ""}. Sincronize para levar ao Echo.`, 7000);
    if (current.view === "album" || current.view === "songs") refresh();
  } catch { /* toast já mostrado */ }
}

type Release = { id: string; title: string; artist: string; date: string; country: string; tracks: number; label: string; format: string; score: number };
async function musicBrainz(key: string) {
  modal(`<h2>MusicBrainz</h2><p class="sub">Procurando este álbum no MusicBrainz…</p>`);
  let list: Release[];
  try { list = await call<Release[]>("mb_search", { albumKey: key }); } catch { closeModal(); return; }
  const tracks = await call<Track[]>("list_tracks", { albumKey: key });
  closeModal();
  const m = modal(`<h2>MusicBrainz</h2><p class="sub">Escolha o lançamento certo. O K7 grava álbum, artista do álbum, ano, gênero e, se quiser, títulos/números das faixas e a capa.</p>
    ${list.length ? `<div class="mb-list">${list.map((r, i) => `<label class="mb-item"><input type="radio" name="rel" value="${i}" ${i === 0 ? "checked" : ""}/>
      <span><b>${esc(r.title)}</b> — ${esc(r.artist)}<br><span class="sub">${esc([r.date, r.country, r.format, r.label].filter(Boolean).join(" · "))} · ${r.tracks} faixas${r.tracks === tracks.length ? " ✓" : ` (aqui: ${tracks.length})`}</span></span></label>`).join("")}</div>
      <label class="check"><input type="checkbox" id="mb-titles" checked/> Corrigir títulos e números das faixas</label>
      <label class="check"><input type="checkbox" id="mb-cover" checked/> Baixar a capa (Cover Art Archive)</label>
      <div class="bar end"><button class="btn" id="mb-x">Cancelar</button><button class="btn" id="mb-open">Ver no site ↗</button><button class="btn primary" id="mb-ok">Aplicar</button></div>`
      : `<div class="empty">Nada encontrado. Confira o nome do álbum e do artista.</div><div class="bar end"><button class="btn" id="mb-x">Fechar</button></div>`}`);
  $("#mb-x", m).onclick = closeModal;
  if (!list.length) return;
  const chosen = () => list[Number($<HTMLInputElement>("input[name=rel]:checked", m).value)];
  $("#mb-open", m).onclick = () => openUrl(`https://musicbrainz.org/release/${chosen().id}`);
  $("#mb-ok", m).onclick = async () => {
    const r = chosen();
    $("#mb-ok", m).setAttribute("disabled", "");
    try {
      const a = await call<{ tracks: number; unmatched: number; cover: boolean }>("mb_apply", { albumKey: key, releaseId: r.id, withCover: $<HTMLInputElement>("#mb-cover", m).checked, withTitles: $<HTMLInputElement>("#mb-titles", m).checked });
      closeModal();
      toast(`${a.tracks} faixa(s) atualizadas${a.unmatched ? ` · ${a.unmatched} sem par` : ""}${a.cover ? " · capa nova" : ""}`, 6000);
      await call("scan_library");
      const nk = (await call<Album[]>("list_albums")).find((x) => x.album.toLowerCase() === r.title.toLowerCase());
      go("album", nk?.album_key ?? key);
    } catch { $("#mb-ok", m).removeAttribute("disabled"); }
  };
}

type Profile = { id: number; name: string; device_uuid: string | null; model: string; active: boolean; albums: number };
async function profilesPanel() {
  const box = $("#profiles");
  if (!box) return;
  const list = await call<Profile[]>("list_profiles");
  box.innerHTML = `<p class="sub" style="margin:0 0 10px">Cada player tem a sua seleção de álbuns, playlists, podcasts e audiolivros. O K7 troca de perfil sozinho quando reconhece o Echo conectado.</p>
    <table><tbody>${list.map((p) => `<tr><td>${p.active ? "● " : ""}<b>${esc(p.name)}</b> <span class="muted">${esc(p.model || "")}${p.device_uuid ? "" : " · ainda sem player"}</span></td><td class="muted">${p.albums} álbum(ns)</td>
      <td style="text-align:right">${p.active ? "" : `<button class="btn" data-sw="${p.id}">Usar</button>`}<button class="btn" data-rn="${p.id}">Renomear</button>${list.length > 1 && !p.active ? `<button class="btn danger" data-rm="${p.id}">Apagar</button>` : ""}</td></tr>`).join("")}</tbody></table>
    <div class="bar" style="margin:10px 0 0"><button class="btn" id="pf-new">Novo perfil…</button></div>`;
  $$("button[data-sw]", box).forEach((b) => (b.onclick = async () => { await call("switch_profile", { id: +b.dataset.sw! }); refresh(); }));
  $$("button[data-rn]", box).forEach((b) => (b.onclick = async () => {
    const p = list.find((x) => x.id === +b.dataset.rn!)!;
    const name = await ask("Nome do perfil", p.name);
    if (name) { await call("rename_profile", { id: p.id, name }); refresh(); }
  }));
  $$("button[data-rm]", box).forEach((b) => (b.onclick = async () => {
    const ok = await ask("Apagar este perfil e a seleção dele? Digite APAGAR");
    if (ok?.toUpperCase() === "APAGAR") { await call("delete_profile", { id: +b.dataset.rm! }); profilesPanel(); }
  }));
  $("#pf-new", box).onclick = async () => {
    const name = await ask("Nome do novo perfil (ex.: Echo do carro)");
    if (!name) return;
    const copy = (await ask("Começar com a mesma seleção do perfil atual? (S/N)", "S"))?.toUpperCase().startsWith("S") ?? false;
    await call("create_profile", { name, copyCurrent: copy });
    profilesPanel();
  };
}

type BackupInfo = { name: string; size: number; created: number; files: number };
async function backupsPanel() {
  const box = $("#backups");
  if (!box) return;
  const list = await call<BackupInfo[]>("list_backups");
  box.innerHTML = `${list.length ? `<table><tbody>${list.slice(0, 8).map((b) => `<tr><td>${new Date(b.created * 1000).toLocaleString("pt-BR")}</td><td class="muted">${b.files} arquivos · ${fmtBytes(b.size)}</td>
      <td style="text-align:right"><button class="btn" data-rs="${esc(b.name)}">Restaurar</button><button class="btn danger" data-del="${esc(b.name)}">Apagar</button></td></tr>`).join("")}</tbody></table>` : `<p class="sub" style="margin:0">Nenhum backup ainda.</p>`}
    <div class="bar" style="margin:10px 0 0"><button class="btn primary" id="bk-now">Fazer backup agora</button><button class="btn" id="bk-cloud">Cópias na nuvem…</button></div>`;
  $("#bk-now", box).onclick = async () => { const b = await call<BackupInfo>("backup_device"); toast(`Backup feito · ${b.files} arquivos`); backupsPanel(); };
  $$("button[data-rs]", box).forEach((b) => (b.onclick = async () => {
    const ok = await ask("Restaurar este backup no Echo? Os arquivos atuais são guardados num backup antes. Digite RESTAURAR");
    if (ok?.toUpperCase() !== "RESTAURAR") return;
    const n = await call<number>("restore_backup", { name: b.dataset.rs });
    toast(`${n} arquivo(s) restaurados. Ejete o Echo para ele ler.`, 6000);
    backupsPanel();
  }));
  $$("button[data-del]", box).forEach((b) => (b.onclick = async () => { await call("delete_backup", { name: b.dataset.del }); backupsPanel(); }));
  $("#bk-cloud", box).onclick = cloudEchoCopies;
}

async function bringHome(list: DeviceTrack[]) {
  if (!list.length) { toast("Tudo o que está no Echo já está na biblioteca"); return; }
  const opts = await call<Record<string, string>>("get_options");
  const folders = await call<string[]>("get_library_folders");
  const dest = opts.import_folder || (folders[0] ? `${folders[0]}/Do Echo` : "");
  const m = modal(`<h2>Trazer para o computador</h2><p>${list.length} música(s) estão só no Echo. O K7 copia para <code id="imp-dest">${esc(dest || "escolha uma pasta")}</code> em Artista/Álbum, com letra e capa, e põe na biblioteca.</p>
    <div class="bar end"><button class="btn" id="imp-pick">Outra pasta…</button><button class="btn" id="imp-x">Cancelar</button><button class="btn primary" id="imp-ok" ${dest ? "" : "disabled"}>Copiar</button></div>`);
  $("#imp-x", m).onclick = closeModal;
  $("#imp-pick", m).onclick = async () => {
    const dir = await openDialog({ directory: true, title: "Para onde copiar as músicas do Echo" });
    if (typeof dir !== "string") return;
    await call("set_import_folder", { folder: dir });
    $("#imp-dest", m).textContent = dir;
    $("#imp-ok", m).removeAttribute("disabled");
  };
  $("#imp-ok", m).onclick = async () => {
    closeModal();
    const n = await call<number>("import_from_device", { rels: list.map((t) => t.rel) });
    toast(`${n} música(s) trazidas do Echo`, 5000);
    await call("scan_library");
    await call("scan_device").catch(() => {});
    refresh();
  };
}

// ---------- estatísticas ----------
type StatRow = { label: string; sub: string; plays: number; album_key: string | null };
type Stats = { plays: number; minutes: number; artists: number; first: number; top_artists: StatRow[]; top_albums: StatRow[]; top_tracks: StatRow[];
  by_month: [string, number][]; by_hour: number[]; by_weekday: number[]; from_echo: number; from_k7: number };
let statDays = 0;
async function viewStats() {
  const s = await call<Stats>("listening_stats", { days: statDays || null });
  const periods: [number, string][] = [[7, "7 dias"], [30, "30 dias"], [365, "12 meses"], [0, "Tudo"]];
  const bars = (vals: number[], labels: string[]) => {
    const max = Math.max(1, ...vals);
    return `<div class="bars">${vals.map((v, i) => `<div title="${esc(labels[i])}: ${v}"><i style="height:${(v / max) * 100}%"></i><span>${esc(labels[i])}</span></div>`).join("")}</div>`;
  };
  const top = (rows: StatRow[], title: string, link = false) => `<div class="panel"><h3>${title}</h3>${rows.length ? `<ol class="top">${rows.slice(0, 10).map((r) =>
    `<li ${link && r.album_key ? `data-k="${esc(r.album_key)}" style="cursor:pointer"` : ""}><b>${esc(r.label)}</b>${r.sub ? ` <span class="muted">${esc(r.sub)}</span>` : ""}<em>${r.plays}</em></li>`).join("")}</ol>` : `<p class="sub" style="margin:0">Nada ainda.</p>`}</div>`;
  const wd = ["dom", "seg", "ter", "qua", "qui", "sex", "sáb"];
  main.innerHTML = `<h1>Estatísticas</h1><p class="sub">Tudo o que você ouviu no Echo (pelo .scrobbler.log) e no K7.</p>
    <div class="bar"><span class="seg">${periods.map(([d, l]) => `<button class="btn ${statDays === d ? "on" : ""}" data-d="${d}">${l}</button>`).join("")}</span></div>
    ${s.plays ? `<div class="kpis"><div><b>${s.plays.toLocaleString("pt-BR")}</b><span>músicas ouvidas</span></div><div><b>${Math.round(s.minutes / 60).toLocaleString("pt-BR")} h</b><span>de música</span></div>
      <div><b>${s.artists}</b><span>artistas</span></div><div><b>${s.from_echo}</b><span>no Echo · ${s.from_k7} no K7</span></div></div>
    <div class="two">${top(s.top_artists, "Artistas")}${top(s.top_albums, "Álbuns", true)}</div>${top(s.top_tracks, "Músicas")}
    <div class="panel"><h3>Por mês</h3>${bars(s.by_month.map((m) => m[1]), s.by_month.map((m) => m[0]))}</div>
    <div class="two"><div class="panel"><h3>Por hora do dia</h3>${bars(s.by_hour, s.by_hour.map((_, i) => String(i)))}</div>
      <div class="panel"><h3>Por dia da semana</h3>${bars(s.by_weekday, wd)}</div></div>`
    : `<div class="empty">Ainda não há nada para contar. Ouça no Echo e sincronize: o K7 lê o .scrobbler.log do aparelho.</div>`}`;
  $$("button[data-d]").forEach((b) => (b.onclick = () => { statDays = +b.dataset.d!; refresh(); }));
  $$("li[data-k]").forEach((li) => (li.onclick = () => go("album", li.dataset.k)));
}

// ---------- automático ----------
async function renderOptions() {
  const box = $("#opts");
  if (!box) return;
  const o = await call<Record<string, string>>("get_options");
  const items: [string, string, string, boolean][] = [
    ["auto_sync", "Sincronizar sozinho ao conectar o Echo", "Assim que o cartão aparece, o K7 sincroniza (e envia à conta, se ligada).", false],
    ["watch_folders", "Vigiar as pastas de música", "Música nova nas pastas entra na biblioteca sem precisar reler.", false],
    ["auto_lyrics", "Buscar letra das músicas novas", "Procura no LRCLIB a letra de cada música que entra na biblioteca.", false],
    ["favorites_to_echo", "Levar os álbuns favoritos para o Echo", "Grava os favoritos do K7 no favorites.bin do Echo ao sincronizar (os do Echo sempre vêm para cá).", true],
  ];
  box.innerHTML = items.map(([k, t, d, def]) => `<label class="opt"><input type="checkbox" data-k="${k}" ${(o[k] ?? (def ? "1" : "0")) === "1" ? "checked" : ""}/><span><b>${t}</b><br><span class="sub">${d}</span></span></label>`).join("")
    + `<label class="opt"><span><b>Idioma / Language</b></span><select id="lang"><option value="pt">Português</option><option value="en" ${lang === "en" ? "selected" : ""}>English</option></select></label>`;
  $$<HTMLInputElement>("input[data-k]", box).forEach((c) => (c.onchange = async () => {
    const k = c.dataset.k!;
    if (k === "watch_folders") await call("set_watch", { enabled: c.checked });
    else await call("set_option", { key: k, value: c.checked ? "1" : "0" });
    toast("Salvo");
  }));
  $<HTMLSelectElement>("#lang", box).onchange = async (e) => {
    const v = (e.target as HTMLSelectElement).value;
    await call("set_option", { key: "lang", value: v });
    setLang(v);
    refresh();
  };
}

async function autoLyrics(since: number) {
  const o = await invoke<Record<string, string>>("get_options").catch(() => ({} as Record<string, string>));
  if (o.auto_lyrics !== "1") return;
  const ids = await invoke<number[]>("new_without_lyrics", { since }).catch(() => []);
  if (ids.length) invoke("lrclib_fetch_missing", { ids, overwrite: false }).catch(() => {});
}

let autoSyncing = false;
async function onConnect() {
  const o = await invoke<Record<string, string>>("get_options").catch(() => ({} as Record<string, string>));
  if (o.auto_sync !== "1" || autoSyncing || syncing) { if (current.view === "device") refresh(); return; }
  autoSyncing = true;
  syncing = true;
  toast("Echo conectado — sincronizando…", 5000);
  try {
    const plan = await call<SyncPlan>("plan_sync");
    if (!plan.fits) { toast("Não cabe tudo no cartão; abra a tela do Echo para ajustar.", 7000); return; }
    const r = await call<{ copied: number; deleted: number; errors: string[] }>("run_sync");
    toast(`Echo em dia · ${r.copied} copiado(s), ${r.deleted} removido(s). Ejete antes de desconectar.`, 7000);
    cloudAfterSync();
  } catch { /* toast já mostrado */ } finally {
    autoSyncing = false;
    syncing = false;
    if (current.view === "device") refresh();
  }
}

// ---------- conta K7 Nuvem ----------
type CloudStatus = { url: string; connected: boolean; email: string | null; last_sync: string | null; used: number; quota: number; twofa: boolean; auto: boolean };
async function renderCloud() {
  const box = $("#cloud-body");
  if (!box) return;
  const c = await call<CloudStatus>("cloud_status");
  if (c.connected) {
    box.innerHTML = `<p style="margin:0 0 8px">Conectado como <b>${esc(c.email)}</b>${c.twofa ? ' <span class="tag">2FA</span>' : ""}</p>
      <p class="sub" style="margin:0 0 10px">Na nuvem: perfis e ajustes, dados do Echo e estatísticas/notas · ${fmtBytes(c.used)} de ${fmtBytes(c.quota)} · ${c.last_sync ? `última vez ${esc(c.last_sync)}` : "ainda não sincronizado"}</p>
      <label class="check"><input type="checkbox" id="cl-auto" ${c.auto ? "checked" : ""}/> Sincronizar sozinho ao abrir o K7 e depois de cada sincronização do Echo</label>
      <div class="bar" style="margin:10px 0 0"><button class="btn primary" id="cl-sync">Sincronizar agora</button><button class="btn" id="cl-echo">Cópias do Echo…</button><button class="btn" id="cl-site">Minha conta ↗</button><button class="btn" id="cl-out">Sair</button></div>`;
    $("#cl-sync", box).onclick = () => cloudSync(true, false);
    $("#cl-echo", box).onclick = cloudEchoCopies;
    $("#cl-site", box).onclick = () => openUrl(`${c.url}/?p=conta`);
    $("#cl-out", box).onclick = async () => { await call("cloud_logout"); renderCloud(); };
    $<HTMLInputElement>("#cl-auto", box).onchange = (e) => call("cloud_set_auto", { on: (e.target as HTMLInputElement).checked });
    return;
  }
  box.innerHTML = `<p class="sub" style="margin:0 0 10px">Guarde seus perfis, ajustes, dados do Echo, estatísticas e notas numa conta, para usar o K7 em mais de um computador. As músicas continuam só no seu computador.</p>
    <div class="form2"><label>E-mail<input class="field" id="cl-email" type="email" autocomplete="username"/></label>
    <label>Senha<input class="field" id="cl-pass" type="password" autocomplete="current-password"/></label>
    <label id="cl-code-l" hidden>Código do autenticador (2FA)<input class="field" id="cl-code" inputmode="numeric"/></label></div>
    <details style="margin:8px 0"><summary class="sub">Servidor</summary><input class="field" id="cl-url" value="${esc(c.url)}" style="width:100%;margin-top:6px"/></details>
    <div class="bar" style="margin:6px 0 0"><button class="btn primary" id="cl-in">Entrar</button><button class="btn" id="cl-reg">Criar conta</button></div>`;
  const send = async (register: boolean) => {
    const input = { url: $<HTMLInputElement>("#cl-url").value, email: $<HTMLInputElement>("#cl-email").value.trim(), password: $<HTMLInputElement>("#cl-pass").value,
      code: $<HTMLInputElement>("#cl-code").value.trim() || null, name: null, register };
    if (!input.email || !input.password) { toast("Preencha e-mail e senha"); return; }
    if (register && input.password.length < 8) { toast("A senha precisa de 8 ou mais caracteres"); return; }
    const r = await call<string>("cloud_login", { input }).catch(() => null);
    if (r === "2fa") { $("#cl-code-l").hidden = false; $("#cl-code").focus(); toast("Digite o código do seu app autenticador"); return; }
    if (r === "ok") { toast(register ? "Conta criada" : "Conectado"); await cloudSync(true, false); renderCloud(); }
  };
  $("#cl-in", box).onclick = () => send(false);
  $("#cl-reg", box).onclick = () => send(true);
}

async function cloudSync(upload: boolean, quiet: boolean) {
  if (quiet) {
    const c = await invoke<CloudStatus>("cloud_status").catch(() => null);
    if (!c?.connected || !c.auto) return;
  }
  try {
    const r = await invoke<{ pulled_k7: boolean; new_plays: number; pushed: string[] }>("cloud_sync", { upload: upload || quiet });
    if (r.pulled_k7) { await loadPlaylistsNav(); if (["albums", "playlist", "podcasts", "device"].includes(current.view)) refresh(); }
    if (!quiet || r.pulled_k7) toast(`Conta em dia${r.pulled_k7 ? " · trouxe as mudanças de outro computador" : ""}${r.new_plays ? ` · ${r.new_plays} reprodução(ões) novas` : ""}`, 5000);
    if (current.view === "settings") renderCloud();
  } catch (e) {
    if (!quiet) toast(String(e), 6000);
  }
}
const cloudAfterSync = () => cloudSync(true, true);

async function cloudEchoCopies() {
  const list = await call<{ uuid: string; name: string; model: string; firmware: string | null; updated: number; files: number }[]>("cloud_echo_list").catch(() => null);
  if (!list) return;
  const m = modal(`<h2>Cópias do Echo na nuvem</h2><p class="sub">Ajustes, favoritos, marcadores, histórico, temas e playlists de cada player, enviados depois de cada sincronização.</p>
    ${list.length ? `<table><tbody>${list.map((d, i) => `<tr><td><b>${esc(d.name || "Echo")}</b> <span class="muted">${esc(d.model)}${d.firmware ? " · " + esc(d.firmware) : ""}</span></td>
      <td class="muted">${new Date(d.updated * 1000).toLocaleString("pt-BR")} · ${d.files} arquivos</td><td style="text-align:right"><button class="btn" data-i="${i}">Gravar no Echo</button></td></tr>`).join("")}</tbody></table>`
      : `<div class="empty">Nenhuma cópia ainda. Sincronize o Echo com a conta ligada.</div>`}
    <div class="bar end"><button class="btn" id="ce-x">Fechar</button></div>`);
  $("#ce-x", m).onclick = closeModal;
  $$("button[data-i]", m).forEach((b) => (b.onclick = async () => {
    const ok = await ask("Gravar esta cópia no Echo conectado? O K7 faz um backup local antes. Digite GRAVAR");
    if (ok?.toUpperCase() !== "GRAVAR") return;
    const n = await call<number>("cloud_echo_restore", { uuid: list[+b.dataset.i!].uuid });
    closeModal();
    toast(`${n} arquivo(s) gravados. Ejete o Echo para ele ler.`, 6000);
  }));
}

// ---------- eventos novos ----------
listen<{ done: number; total: number; current: string }>("rg-progress", (e) => {
  const { done, total, current: c } = e.payload;
  if (total) sideProgress(done >= total ? "ReplayGain gravado" : `ReplayGain · ${done + 1} de ${total}${c ? " · " + c : ""}`, done, total, done >= total);
});
listen<{ done: number; total: number; current: string }>("import-progress", (e) => {
  const { done, total, current: c } = e.payload;
  if (total) sideProgress(done >= total ? "Músicas trazidas do Echo" : `Trazendo do Echo · ${done + 1} de ${total}${c ? " · " + c.split("/").pop() : ""}`, done, total, done >= total);
});
listen<string>("theme-installed", (e) => {
  toast(e.payload, 6000);
  if (current.view === "themes") refresh();
});
let libTimer = 0;
listen("library-changed", () => {
  clearTimeout(libTimer);
  libTimer = window.setTimeout(async () => {
    const since = Math.floor(Date.now() / 1000) - 10;
    await invoke("scan_library").catch(() => {});
    await invoke("scan_audiobooks").catch(() => {});
    autoLyrics(since);
    if (["albums", "songs", "album", "audiobooks"].includes(current.view)) refresh();
  }, 1500);
});

// ---------- interface em inglês ----------
let lang = "pt";
const EN: Record<string, string> = {
  "Biblioteca": "Library", "Álbuns": "Albums", "Músicas": "Songs", "Podcasts": "Podcasts", "Audiolivros": "Audiobooks", "Playlists": "Playlists",
  "Estatísticas": "Statistics", "Aparelho": "Device", "No aparelho": "On device", "Temas": "Themes", "Ajustes": "Settings", "Nenhuma ainda": "None yet",
  "Grade": "Grid", "Marcar todos": "Select all", "Desmarcar todos": "Clear all", "Marcar os que faltam no Echo": "Select what's missing on the Echo",
  "Filtrar álbuns ou artistas": "Filter albums or artists", "▶ Tocar": "▶ Play", "Tocar": "Play", "Aleatório": "Shuffle", "✓ No Echo": "✓ On Echo",
  "＋ Levar para o Echo": "＋ Send to Echo", "Editar álbum…": "Edit album…", "Buscar letras": "Find lyrics", "Trocar capa…": "Change cover…",
  "← Álbuns": "← Albums", "Título": "Title", "Artista": "Artist", "Álbum": "Album", "Tempo": "Time", "Nota": "Rating", "Gênero": "Genre", "Ano": "Year",
  "Tocar em seguida": "Play next", "Informações…": "Info…", "Capa…": "Cover…", "Letra…": "Lyrics…", "Buscar letra no LRCLIB": "Find lyrics on LRCLIB",
  "Nova playlist com a seleção…": "New playlist from selection…", "Remover da playlist": "Remove from playlist", "Nova playlist": "New playlist",
  "Nova playlist inteligente…": "New smart playlist…", "Medir volume (ReplayGain)": "Measure loudness (ReplayGain)",
  "Sincronizar": "Sync", "Sincronizar agora": "Sync now", "⏏ Ejetar": "⏏ Eject", "Cartão": "Card", "Perfis": "Profiles", "Backup do Echo": "Echo backup",
  "Firmware EchoPod": "EchoPod firmware", "Procurar versão nova": "Check for new version", "Relógio do Echo": "Echo clock",
  "Acertar com a hora do computador": "Set to computer time", "Onde o K7 põe as coisas": "Where K7 puts things", "Calculando…": "Calculating…",
  "Fazer backup agora": "Back up now", "Restaurar": "Restore", "Apagar": "Delete", "Renomear": "Rename", "Usar": "Use", "Novo perfil…": "New profile…",
  "Cópias na nuvem…": "Cloud copies…", "Nenhum backup ainda.": "No backups yet.", "Escanear de novo": "Scan again", "Buscar no aparelho": "Search device",
  "só o que não está na biblioteca": "only what isn't in the library", "Importar arquivo .echotheme…": "Import .echotheme file…",
  "Criar tema no editor…": "Create theme in editor…", "Galeria": "Gallery", "Instalar no Echo": "Install on Echo", "Remover": "Remove",
  "Pastas de música": "Music folders", "Adicionar pasta…": "Add folder…", "Reler biblioteca": "Rescan library", "Pasta de audiolivros": "Audiobook folder",
  "Escolher pasta…": "Choose folder…", "Atualizações": "Updates", "Procurar atualização agora": "Check for updates now", "Sobre": "About",
  "Conta K7 Nuvem": "K7 Cloud account", "Automático": "Automatic", "Entrar": "Sign in", "Criar conta": "Create account", "Sair": "Sign out",
"Minha conta ↗": "My account ↗", "Cópias do Echo…": "Echo copies…", "E-mail": "Email", "Senha": "Password", "Servidor": "Server",
  "Volume por igual (ReplayGain)": "Even loudness (ReplayGain)", "Medir as que faltam": "Measure missing", "Medir a biblioteca toda de novo": "Re-measure whole library",
  "Sincronizar sozinho ao conectar o Echo": "Sync automatically when the Echo connects", "Vigiar as pastas de música": "Watch music folders",
  "Buscar letra das músicas novas": "Fetch lyrics for new songs", "Levar os álbuns favoritos para o Echo": "Send favorite albums to the Echo",
  "Artistas": "Artists", "Por mês": "By month", "Por hora do dia": "By hour", "Por dia da semana": "By weekday", "7 dias": "7 days", "30 dias": "30 days",
  "12 meses": "12 months", "Tudo": "All", "músicas ouvidas": "songs played", "de música": "of music", "artistas": "artists", "Nada ainda.": "Nothing yet.",
  "Cancelar": "Cancel", "Fechar": "Close", "Salvar": "Save", "Aplicar": "Apply", "Copiar": "Copy", "Outra pasta…": "Another folder…", "Ver no site ↗": "View on site ↗",
  "Trazer para o computador": "Bring to computer", "Letras": "Lyrics", "Fila": "Queue", "Detalhes": "Details", "Capa": "Cover", "Letra": "Lyrics",
  "Sobre o arquivo": "About the file", "Editar regras…": "Edit rules…", "Assinar podcast…": "Subscribe to podcast…", "Atualizar": "Refresh",
  "Echo Mini": "Echo Mini", "idealizado por": "created by",
  "Procura a versão mais nova do EchoPod, baixa a imagem certa para o seu modelo, confere o SHA-256 e copia para o Echo.": "Finds the newest EchoPod, downloads the right image for your model, checks its SHA-256 and copies it to the Echo.",
  "Cada player tem a sua seleção de álbuns, playlists, podcasts e audiolivros. O K7 troca de perfil sozinho quando reconhece o Echo conectado.": "Each player has its own selection of albums, playlists, podcasts and audiobooks. K7 switches profile by itself when it recognizes the connected Echo.",
  "Guarda no computador os ajustes, favoritos, marcadores de audiolivro, histórico, temas e playlists do Echo (não as músicas).": "Saves the Echo's settings, favorites, audiobook bookmarks, history, themes and playlists on the computer (not the music).",
  "Voltar à detecção automática": "Back to automatic detection", "EchoPod detectado": "EchoPod detected", "ainda sem player": "no player yet",
  "Em uso": "Used", "A copiar": "To copy", "Livre": "Free", "já em dia": "up to date", "para remover": "to remove",
  "Assim que o cartão aparece, o K7 sincroniza (e envia à conta, se ligada).": "As soon as the card shows up, K7 syncs (and uploads to your account, if on).",
  "Música nova nas pastas entra na biblioteca sem precisar reler.": "New music in the folders joins the library without a rescan.",
  "Procura no LRCLIB a letra de cada música que entra na biblioteca.": "Looks up lyrics on LRCLIB for every song added to the library.",
  "Grava os favoritos do K7 no favorites.bin do Echo ao sincronizar (os do Echo sempre vêm para cá).": "Writes K7 favorites to the Echo's favorites.bin when syncing (the Echo's always come here).",
  "Mede o volume de cada música e grava o ReplayGain nas tags. No Echo, ligue em Settings → Sound → ReplayGain.": "Measures each song's loudness and writes ReplayGain to the tags. On the Echo, turn on Settings → Sound → ReplayGain.",
  "Guarde seus perfis, ajustes, dados do Echo, estatísticas e notas numa conta, para usar o K7 em mais de um computador. As músicas continuam só no seu computador.": "Keep your profiles, settings, Echo data, statistics and ratings in an account to use K7 on more than one computer. Your music stays only on your computer.",
  "Sincronizar sozinho ao abrir o K7 e depois de cada sincronização do Echo": "Sync automatically when K7 opens and after each Echo sync",
  "Código do autenticador (2FA)": "Authenticator code (2FA)", "Nenhuma pasta.": "No folders.", "nenhuma": "none",
  "O K7 procura versões novas ao abrir.": "K7 checks for new versions when it opens.", "Dados do app": "App data",
  "Controle do K7": "K7 control", "Nenhuma música.": "No songs.",
  "Escaneado": "Scanned", "Favorito (vai para os favoritos do Echo)": "Favorite (goes to the Echo's favorites)",
  "Corrigir tags e capa pelo MusicBrainz": "Fix tags and cover from MusicBrainz", "Mede o volume e grava o ReplayGain": "Measure loudness and write ReplayGain",
  "Vezes tocada (no Echo e no K7)": "Times played (Echo and K7)", "Está no Echo": "On the Echo",
};
const EN_RE: [RegExp, string][] = [
  [/^(\d+) álbuns · (\d+) marcados para o Echo$/, "$1 albums · $2 selected for the Echo"],
  [/^no Echo$/, "on Echo"], [/^(\d+)\/(\d+) no Echo$/, "$1/$2 on Echo"],
  [/^Trazer para o computador \((\d+)\)$/, "Bring to computer ($1)"],
  [/^(.*) · (\d+) faixas · (.*)$/, "$1 · $2 tracks · $3"],
  [/^(\d+) arquivo\(s\) para copiar$/, "$1 file(s) to copy"], [/^(\d+) álbum\(ns\)$/, "$1 album(s)"],
  [/^Conectado como$/, "Signed in as"], [/^Lendo a biblioteca · (\d+) de (\d+)$/, "Reading library · $1 of $2"],
  [/^Biblioteca atualizada$/, "Library updated"], [/^Sincronização concluída$/, "Sync complete"], [/^Salvo$/, "Saved"],
  [/^Tudo o que você ouviu no Echo \(pelo \.scrobbler\.log\) e no K7\.$/, "Everything you played on the Echo (from .scrobbler.log) and in K7."],
  [/^no Echo · (\d+) no K7$/, "on the Echo · $1 in K7"],
  [/^Em uso (.+)$/, "Used $1"], [/^Livre (.+) de (.+)$/, "Free $1 of $2"],
  [/^arquivo\(s\) para copiar \((.+)\) ·$/, "file(s) to copy ($1) ·"], [/^para remover \((.+)\) ·$/, "to remove ($1) ·"],
  [/^(\d+) playlist\(s\) · (\d+) episódio\(s\) de podcast · (\d+) arquivo\(s\) de audiolivros$/, "$1 playlist(s) · $2 podcast episode(s) · $3 audiobook file(s)"],
  [/^EchoPod detectado · cartão em (.+) · perfil$/, "EchoPod detected · card at $1 · profile"], [/^· cartão em (.+) · perfil$/, "· card at $1 · profile"],
  [/^· ainda sem player$/, "· no player yet"], [/^Álbum( · .*)?$/, "Album$1"], [/^(\d+) faixas · (.+)$/, "$1 tracks · $2"],
  [/^(\d+) faixas$/, "$1 tracks"], [/^Playlist inteligente$/, "Smart playlist"], [/^Para Echo Mini$/i, "for Echo Mini"],
  [/^(\d+) playlist\(s\) importadas$/, "$1 playlist(s) imported"],
];
const PT: Record<string, string> = Object.fromEntries(Object.entries(EN).map(([k, v]) => [v, k]));
const ATTRS = ["placeholder", "title"];
function translateNode(root: Node) {
  const dict = lang === "en" ? EN : PT;
  const walk = (n: Node) => {
    if (n.nodeType === 3) {
      if (n.parentElement?.closest("tr.row td, .card b, .card span")) return; // nomes de música/álbum
      const raw = n.nodeValue ?? "";
      const t = raw.trim();
      if (t && dict[t]) n.nodeValue = raw.replace(t, dict[t]);
      else if (lang === "en") { for (const [re, to] of EN_RE) if (re.test(t)) { n.nodeValue = raw.replace(t, t.replace(re, to)); break; } }
      return;
    }
    if (n.nodeType !== 1) return;
    const el = n as HTMLElement;
    if (el.closest("#audio, .lrc-list, #np-lyrics")) return;
    for (const a of ATTRS) { const v = el.getAttribute(a); if (v && dict[v]) el.setAttribute(a, dict[v]); }
    el.childNodes.forEach(walk);
  };
  walk(root);
}
const observer = new MutationObserver((muts) => {
  if (lang === "pt") return;
  observer.disconnect();
  muts.forEach((m) => m.addedNodes.forEach(translateNode));
  observer.observe(document.body, { childList: true, subtree: true });
});
function setLang(v: string) {
  const old = lang;
  lang = v === "en" ? "en" : "pt";
  document.documentElement.lang = lang === "en" ? "en" : "pt-BR";
  if (old !== lang) translateNode(document.body);
  if (lang === "en") { observer.observe(document.body, { childList: true, subtree: true }); translateNode(document.body); } else observer.disconnect();
}
invoke<Record<string, string>>("get_options").then((o) => setLang(o.lang ?? "pt")).catch(() => {});

// =====================================================================
// 0.6 — relatório de erro, importar playlists, abertura guiada
// =====================================================================
async function reportProblem(crashed: boolean) {
  const d = await call<{ version: string; os: string; log: string; crash: string | null }>("error_report_draft");
  const m = modal(`<h2>${crashed ? "O K7 fechou de forma inesperada" : "Relatar um problema"}</h2>
    <p class="sub">${crashed ? "Da última vez o K7 fechou por um erro. Mandar o relatório ajuda a corrigir rápido." : "Conte o que aconteceu e o que você estava fazendo."}</p>
    <textarea class="field" id="rp-desc" rows="4" placeholder="Ex.: cliquei em Sincronizar e o app fechou" style="width:100%"></textarea>
    <input class="field" id="rp-contact" placeholder="E-mail para resposta (opcional)" style="width:100%;margin-top:8px"/>
    <label class="check"><input type="checkbox" id="rp-log" checked/> Incluir o registro do app (versão, sistema e últimos eventos, sem o seu nome de usuário)</label>
    <details><summary class="sub">Ver o que vai junto</summary><pre class="log">K7 ${esc(d.version)} · ${esc(d.os)}\n\n${esc(d.crash ?? "")}${d.crash ? "\n\n" : ""}${esc(d.log || "(registro vazio)")}</pre></details>
    <div class="bar end"><button class="btn" id="rp-x">${crashed ? "Agora não" : "Cancelar"}</button><button class="btn" id="rp-gh">Abrir no GitHub ↗</button><button class="btn primary" id="rp-send">Enviar</button></div>`);
  const desc = () => $<HTMLTextAreaElement>("#rp-desc", m).value.trim();
  const withLog = () => $<HTMLInputElement>("#rp-log", m).checked;
  $("#rp-x", m).onclick = () => { closeModal(); if (crashed) invoke("error_report_dismiss").catch(() => {}); };
  $("#rp-gh", m).onclick = async () => {
    const url = await call<string>("error_report_github_url", { description: desc() || "Bug", includeLog: withLog() });
    openUrl(url);
  };
  $("#rp-send", m).onclick = async () => {
    if (!desc() && !crashed) { toast("Escreva o que aconteceu"); return; }
    $("#rp-send", m).setAttribute("disabled", "");
    try {
      const id = await call<string>("error_report_send", { description: desc(), contact: $<HTMLInputElement>("#rp-contact", m).value.trim(), includeLog: withLog() });
      closeModal();
      toast(`Relatório enviado (código ${id}). Obrigado!`, 6000);
    } catch { $("#rp-send", m).removeAttribute("disabled"); }
  };
}

type ImpItem = { title: string; artist: string; album: string; duration_ms: number; track_id: number | null };
type Imported = { name: string; source: string; items: ImpItem[]; matched: number };
async function importPlaylists() {
  const m = modal(`<h2>Importar playlists</h2>
    <p class="sub">O K7 lê o arquivo exportado pelo serviço e monta a playlist com as músicas que você já tem na biblioteca.</p>
    <div class="how">
      <details><summary><b>Spotify</b></summary><p>No site do Spotify: Conta → Privacidade → <i>Baixar seus dados</i> (dados da conta). Chega por e-mail; importe <code>Playlist1.json</code> e <code>YourLibrary.json</code>. Mais rápido: exporte em CSV pelo <b>Exportify</b> (exportify.app).</p></details>
      <details><summary><b>Apple Music / iTunes</b></summary><p>No app Música ou iTunes: Arquivo → Biblioteca → <i>Exportar Biblioteca…</i> (todas as playlists) ou <i>Exportar Playlist…</i> (.xml ou .txt).</p></details>
      <details><summary><b>YouTube Music (antigo Google Music)</b></summary><p>O Google Takeout só traz o código dos vídeos, sem o nome das músicas. Exporte a playlist em CSV pelo <b>TuneMyMusic</b> ou <b>Soundiiz</b> e importe esse arquivo. O CSV antigo do Google Play Music também funciona.</p></details>
      <details><summary><b>Amazon Music, Deezer, Tidal…</b></summary><p>Exporte em CSV pelo <b>TuneMyMusic</b> ou <b>Soundiiz</b>. Arquivos .m3u, .m3u8 e .xspf de qualquer player também valem.</p></details>
    </div>
    <div id="imp-body"></div>
    <div class="bar end"><button class="btn" id="imp-x">Fechar</button><button class="btn primary" id="imp-pick">Escolher arquivos…</button></div>`);
  $("#imp-x", m).onclick = closeModal;
  $("#imp-pick", m).onclick = async () => {
    const files = await openDialog({ multiple: true, title: "Arquivos exportados", filters: [{ name: "Playlists", extensions: ["json", "xml", "csv", "txt", "tsv", "m3u", "m3u8", "xspf"] }] });
    if (!files || (Array.isArray(files) && !files.length)) return;
    const paths = Array.isArray(files) ? files : [files];
    $("#imp-body", m).innerHTML = `<p class="sub">Lendo e procurando na biblioteca…</p>`;
    let lists: Imported[];
    try { lists = await call<Imported[]>("playlist_import_preview", { paths }); } catch { $("#imp-body", m).innerHTML = ""; return; }
    $(".how", m).hidden = true;
    const total = lists.reduce((s, l) => s + l.items.length, 0), found = lists.reduce((s, l) => s + l.matched, 0);
    $("#imp-body", m).innerHTML = `<p><b>${lists.length}</b> playlist(s) · <b>${found}</b> de ${total} músicas encontradas na sua biblioteca.</p>
      <div class="imp-list">${lists.map((l, i) => `<div class="imp-row"><label class="check"><input type="checkbox" data-i="${i}" ${l.matched ? "checked" : ""}/>
        <input class="field" data-n="${i}" value="${esc(l.name)}"/></label><span class="sub">${esc(l.source)} · ${l.matched} de ${l.items.length}</span>
        ${l.matched < l.items.length ? `<details><summary class="sub">${l.items.length - l.matched} não encontradas</summary><ul>${l.items.filter((x) => x.track_id == null).slice(0, 60).map((x) => `<li>${esc(x.artist)} — ${esc(x.title)}</li>`).join("")}${l.items.length - l.matched > 60 ? "<li>…</li>" : ""}</ul></details>` : ""}</div>`).join("")}</div>`;
    if (!$("#imp-go", m)) {
      const bar = $(".bar.end", m);
      const pick = $("#imp-pick", m), x = $("#imp-x", m);
      pick.textContent = "Outros arquivos…";
      pick.classList.remove("primary");
      bar.innerHTML = `<button class="btn" id="imp-miss">Lista do que falta…</button><span class="grow"></span>`;
      bar.append(pick, x);
      bar.insertAdjacentHTML("beforeend", `<button class="btn primary" id="imp-go">Importar selecionadas</button>`);
    }
    $("#imp-miss", m).onclick = async () => {
      const p = await saveDialog({ title: "Músicas que faltam", defaultPath: "musicas-que-faltam.txt", filters: [{ name: "Texto", extensions: ["txt"] }] });
      if (!p) return;
      const n = await call<number>("playlist_import_missing", { path: p, lists });
      toast(`${n} música(s) salvas na lista`);
    };
    $("#imp-go", m).onclick = async () => {
      const chosen = $$<HTMLInputElement>("input[data-i]", m).filter((c) => c.checked).map((c) => +c.dataset.i!);
      if (!chosen.length) { toast("Marque ao menos uma playlist"); return; }
      const payload = chosen.map((i) => ({ name: $<HTMLInputElement>(`input[data-n="${i}"]`, m).value, trackIds: lists[i].items.filter((x) => x.track_id != null).map((x) => x.track_id!) }))
        .map((x) => ({ name: x.name, track_ids: x.trackIds }));
      await call("playlist_import_apply", { lists: payload });
      closeModal();
      await loadPlaylistsNav();
      toast(`${chosen.length} playlist(s) importadas`, 5000);
    };
  };
}

// ---------- abertura guiada ----------
async function welcome() {
  let step = 0;
  const steps = 4;
  const bg = document.createElement("div");
  bg.className = "welcome";
  document.body.appendChild(bg);
  const finish = async () => {
    await invoke("set_option", { key: "onboarded", value: "1" }).catch(() => {});
    bg.remove();
    refresh();
  };
  const dots = () => `<div class="wdots">${Array.from({ length: steps }, (_, i) => `<i class="${i === step ? "on" : ""}"></i>`).join("")}</div>`;
  const draw = async () => {
    const nav = (next = "Continuar", back = true) => `<div class="wnav">${back && step ? `<button class="btn" id="w-back">Voltar</button>` : `<button class="btn" id="w-skip">Pular</button>`}<span class="grow"></span>${dots()}<span class="grow"></span><button class="btn primary" id="w-next">${next}</button></div>`;
    let html = "";
    if (step === 0) {
      html = `<img src="/app-icon.png" class="wlogo" alt=""/><h1>Bem-vindo ao K7</h1>
        <p>O companheiro do seu <b>Snowsky Echo Mini</b> com EchoPod: biblioteca no computador, sincronização com o cartão, podcasts, audiolivros, letras e temas.</p>
        <label class="opt"><span><b>Idioma / Language</b></span><select id="w-lang"><option value="pt">Português</option><option value="en" ${lang === "en" ? "selected" : ""}>English</option></select></label>
        ${nav("Começar")}`;
    } else if (step === 1) {
      const folders = await invoke<string[]>("get_library_folders").catch(() => []);
      html = `<h2>1. Onde estão suas músicas?</h2><p class="sub">Escolha a pasta (ou pastas) de música do computador. O K7 só lê; nada é movido.</p>
        <div class="wbox">${folders.length ? folders.map((f) => `<div>📁 ${esc(f)}</div>`).join("") : `<div class="sub">Nenhuma pasta ainda.</div>`}</div>
        <div class="bar"><button class="btn" id="w-add">Adicionar pasta…</button><button class="btn" id="w-ab">Pasta de audiolivros (opcional)…</button></div>
        <p class="sub" id="w-count"></p>${nav()}`;
    } else if (step === 2) {
      await pollDevice();
      html = `<h2>2. Conecte o Echo</h2>
        <ol class="sub"><li>No Echo: <b>Settings → USB mode → Storage</b>.</li><li>Ligue o cabo com o cartão microSD dentro.</li></ol>
        <div class="wbox" id="w-dev">${device?.card ? `✅ <b>${esc(device.model ?? "Echo")}</b> encontrado em ${esc(device.card.root)}${device.firmware ? ` · EchoPod ${esc(device.firmware)}` : ""}` : `⏳ Esperando o Echo… (pode pular e conectar depois)`}</div>
        ${nav()}`;
    } else {
      const o = await invoke<Record<string, string>>("get_options").catch(() => ({} as Record<string, string>));
      const opt = (k: string, t: string, d: string, def = false) => `<label class="opt"><input type="checkbox" data-k="${k}" ${(o[k] ?? (def ? "1" : "0")) === "1" ? "checked" : ""}/><span><b>${t}</b><br><span class="sub">${d}</span></span></label>`;
      html = `<h2>3. Do seu jeito</h2>
        ${opt("auto_sync", "Sincronizar sozinho ao conectar o Echo", "Conectou, sincronizou.")}
        ${opt("watch_folders", "Vigiar as pastas de música", "Música nova entra na biblioteca sozinha.", true)}
        ${opt("auto_lyrics", "Buscar letra das músicas novas", "No LRCLIB, de graça.", true)}
        ${opt("error_reports_auto", "Enviar relatório quando o K7 fechar por erro", "Só versão, sistema e registro do app, sem o seu nome de usuário.")}
        <p class="sub">Quer usar em mais de um computador? Crie uma conta depois em <b>Ajustes → Conta K7 Nuvem</b>. Tem playlists no Spotify ou Apple Music? Use <b>＋ → Importar playlists</b>.</p>
        ${nav("Pronto!")}`;
    }
    bg.innerHTML = `<div class="wcard">${html}</div>`;
    if (lang === "en") translateNode(bg);
    const skip = bg.querySelector<HTMLElement>("#w-skip");
    if (skip) skip.onclick = finish;
    const back = bg.querySelector<HTMLElement>("#w-back");
    if (back) back.onclick = () => { step--; draw(); };
    $("#w-next", bg).onclick = async () => {
      if (step === 3) {
        for (const c of $$<HTMLInputElement>("input[data-k]", bg)) {
          if (c.dataset.k === "watch_folders") await invoke("set_watch", { enabled: c.checked }).catch(() => {});
          else await invoke("set_option", { key: c.dataset.k, value: c.checked ? "1" : "0" }).catch(() => {});
        }
        return finish();
      }
      step++;
      draw();
    };
    if (step === 0) $<HTMLSelectElement>("#w-lang", bg).onchange = async (e) => {
      const v = (e.target as HTMLSelectElement).value;
      await invoke("set_option", { key: "lang", value: v });
      setLang(v);
      draw();
    };
    if (step === 1) {
      $("#w-add", bg).onclick = async () => {
        const dir = await openDialog({ directory: true, title: "Pasta de músicas" });
        if (typeof dir !== "string") return;
        const folders = await call<string[]>("get_library_folders");
        if (!folders.includes(dir)) folders.push(dir);
        await call("set_library_folders", { folders });
        $("#w-count", bg).textContent = "Lendo a biblioteca…";
        const n = await call<number>("scan_library");
        await draw();
        $("#w-count", bg).textContent = `${n} arquivos na biblioteca.`;
      };
      $("#w-ab", bg).onclick = async () => { await pickAudiobookFolder(); };
    }
    if (step === 2) {
      const t = window.setInterval(async () => {
        if (step !== 2 || !document.body.contains(bg)) return clearInterval(t);
        await pollDevice();
        const box = bg.querySelector("#w-dev");
        if (box && device?.card) box.innerHTML = `✅ <b>${esc(device.model ?? "Echo")}</b> encontrado em ${esc(device.card.root)}${device.firmware ? ` · EchoPod ${esc(device.firmware)}` : ""}`;
      }, 2000);
    }
  };
  draw();
}
