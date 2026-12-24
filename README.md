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

## Two-step sign-in

A Keeper turns it on under Account (app or web page). If the phone with the
authenticator app is lost, any of these gets you back in:

- one of the ten recovery codes shown when it was turned on;
- "Sign in with a code" on the new device, approved on one still signed in;
- another Keeper turns it off for you under People on the web page;
- in the server's console (Unraid: click the container, Console):
  `palantiri-server two-step-off "<name>"`.
