# State and backup

The player keeps two directories. Both can be copied while the player runs; each file is replaced atomically (written to a temporary file, synced, renamed), so a copy never holds half a file.

## `STATE_DIR` (default `/config`)

| File | Content |
| --- | --- |
| `show.json` | the show: outputs, players, cues, banks (written after every change) |
| `outputs.json` | the published outputs (kept for a start before a show exists) |
| `downmix.json` | the downmix preset of the monitor |
| `nmos-connections.json` | IS-05 connections to restore |

No file is only valid together with another one: each is read on its own at start. A missing file means defaults. Back up the directory as a whole. The files carry no secrets and use library files by relative name only, never by absolute path.

## `LIBRARY_DIR` (default `/data/library`)

The original audio files. Back it up on its own (it can be large). The hidden `.uploads` directory holds uploads and packages in flight; it is emptied at start and does not need a backup.

## Why not SQLite

State is a handful of small JSON files, written atomically, so a plain copy is consistent per file and no online-backup API is needed. If a database is added later, it must be copied with SQLite's online backup, never as a plain copy of the running `.db` file.
