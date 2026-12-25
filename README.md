# Lunarwave

One self-hosted home for films, shows, requests and live TV.

- `server/` is the Lunarwave server, written in Rust. It runs as a Docker container on Unraid, reads the media folders (never changes them) and serves the apps.
- `core/` is the shared Rust code the apps use to talk to the server.
- `app/` (coming) holds the Flutter apps for Android TV, Android, Windows and Linux, playing video with mpv.

## Run the server locally

```sh
PALANTIRI_DATA=./data LUNARWAVE_MOVIES=/path/to/movies \
LUNARWAVE_ADMIN_USER=Admin LUNARWAVE_ADMIN_PASSWORD=change-me \
TMDB_API_KEY=your-key cargo run -p palantiri-server
```

The server listens on port 8420.

| Setting | Meaning | Default |
| --- | --- | --- |
| `LUNARWAVE_MOVIES` | Movie folders, separated by `:` | `/media/movies` |
| `PALANTIRI_DATA` | Database and artwork | `/data` |
| `TMDB_API_KEY` | TMDB key for posters and details (free at themoviedb.org) | none |
| `LUNARWAVE_ADMIN_USER` / `LUNARWAVE_ADMIN_PASSWORD` | First Keeper (admin) account | none, set up from the app |
| `LUNARWAVE_SCAN_INTERVAL_MIN` | Rescan every N minutes, 0 = only on start | 60 |
| `PALANTIRI_LISTEN` | Address and port | `0.0.0.0:8420` |

The `LUNARWAVE_` settings also work by their old names, `PALANTIRI_…`.

## Two-step sign-in

A Keeper turns it on under Account (app or web page). If the phone with the
authenticator app is lost, any of these gets you back in:

- one of the ten recovery codes shown when it was turned on;
- "Sign in with a code" on the new device, approved on one still signed in;
- another Keeper turns it off for you under People on the web page;
- in the server's console (Unraid: click the container, Console):
  `palantiri-server two-step-off "<name>"`.

## Updating the server

In the container, `palantiri-server launch` (server/src/launcher.rs) starts the server. The **Update** button on the web page (server/src/updates.rs) downloads the last layer of the newest `:latest` image, which holds the server and the apps, into `<data>/versions`, and the launcher switches to it. It needs no access to Docker.

- The database is copied before a new version starts. If the new version stops, or doesn't answer, the old version and that copy come back by themselves.
- **Go back** returns to the version before. The copy is only put back if the newer version changed the database's structure; what was there is kept in `<data>/backups/undone-version-<build>.db`.
- The launcher starts as root and goes on as user 99:100 (`PUID`, `PGID`; server/src/rights.rs). The first time, it hands over what the container made as root. If a media folder belongs to someone else, it stays root and says why under Activity.
- A change to `Dockerfile`, `launcher.rs` or `rights.rs` can't travel this way. The page then asks for a Force update in Unraid. A Force update always wins over what the button installed.
- In the `Dockerfile`, the `COPY` of the release must stay the last step that adds files.
