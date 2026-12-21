# Privacy

K7 runs on your computer. Your music never leaves it.
The app only talks to other computers in these cases:

| When | Where | What is sent |
|---|---|---|
| On start (update check) | `k7.tmarangon.com/update/latest.json` | the request itself (no data about you) |
| You open **Themes** or the theme editor | EchoPod theme gallery on GitHub Pages | the request itself |
| You open the **Echo** screen (firmware check) | GitHub API (`BasilSkyWalk/echopod` releases) | the request itself |
| You search lyrics, or turn on automatic lyrics | LRCLIB | artist, title, album and length of the song |
| You use **MusicBrainz** | MusicBrainz and Cover Art Archive | artist and album name |
| You subscribe to podcasts | the podcast feed you added | the request itself |
| You connect **Last.fm** | Last.fm | your plays (scrobbles) |
| You sign in to a **K7 Cloud** account | the server you chose (default `k7.tmarangon.com/conta`) | profiles and settings, Echo data (settings, favorites, bookmarks, themes, playlists), statistics and ratings |
| You send an **error report** (or turn on automatic crash reports) | the K7 Cloud server and/or a GitHub issue you open | K7 version, operating system, your description and, if you keep it ticked, the app log with your user folder replaced by `~` |

Nothing else is collected. There is no analytics or tracking.
