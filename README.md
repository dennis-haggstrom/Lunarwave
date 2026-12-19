# Palantíri

One self-hosted home for films, shows, requests and live TV.

- `server/` is the Palantíri server, written in Rust. It runs as a Docker container on Unraid, reads the media folders (never changes them) and serves the apps.
- `core/` is the shared Rust code the apps use to talk to the server.
- `app/` (coming) holds the Flutter apps for Android TV, Android, Windows and Linux, playing video with mpv.

## Run the server locally

```sh
PALANTIRI_DATA=./data PALANTIRI_MOVIES=/path/to/movies \
PALANTIRI_ADMIN_USER=Admin PALANTIRI_ADMIN_PASSWORD=change-me \
TMDB_API_KEY=your-key cargo run -p palantiri-server
```

The server listens on port 8420.

| Setting | Meaning | Default |
| --- | --- | --- |
| `PALANTIRI_MOVIES` | Movie folders, separated by `:` | `/media/movies` |
| `PALANTIRI_DATA` | Database and artwork | `/data` |
| `TMDB_API_KEY` | TMDB key for posters and details (free at themoviedb.org) | none |
| `PALANTIRI_ADMIN_USER` / `PALANTIRI_ADMIN_PASSWORD` | First Keeper (admin) account | none, set up from the app |
| `PALANTIRI_SCAN_INTERVAL_MIN` | Rescan every N minutes, 0 = only on start | 60 |
| `PALANTIRI_LISTEN` | Address and port | `0.0.0.0:8420` |
