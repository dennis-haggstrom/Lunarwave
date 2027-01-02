---
name: code-map
description: Where things are in Lunarwave's code (server, web pages, apps, CI). Read before searching or changing the code.
---
# Lunarwave code map

Go straight to the file below, then `grep` inside it. Every `.rs` and most
`.dart` files start with a comment saying what they do. Inner names still say
`palantiri` (crate, database, packages): that is the same app.

## Top level
- `server/` server and web pages (Rust: axum, SQLite, ffmpeg). `core/src/lib.rs` is the apps' Rust client for it.
- `app/` Flutter apps (Android, Google TV, Windows, Linux). `ci/` test and packaging scripts.
- `Dockerfile`, `unraid/`, `.github/workflows/` (`app.yml`, then `server.yml` packs the apps into the image).

## Server (`server/src/`)
- Start and background loops `main.rs`; `AppState` and modules `lib.rs`; settings from env `config.rs`.
- Routes: `api.rs` `router()` merges each module's `routes()`. Sign-in `auth.rs` (`CurrentUser`, `AdminUser`), `safety.rs`.
- `api_*.rs`: accounts, admin, shows, livetv, requests, hooks (Radarr/Sonarr webhooks). Which seasons can be asked for: `seasons.rs`.
- Library: `scanner.rs` (films), `shows.rs`, `names.rs`, `tmdb.rs`, `extras.rs`, `details.rs`, `find.rs`, `formats.rs`.
- New files: `prepare.rs` (hidden until checked), `versions.rs`, `originals.rs`, `removal.rs`, `cleanup.rs`.
- Playing: `media.rs`, `keyframes.rs`, `thumbs.rs`, `small.rs`, `markers.rs`, `recap.rs`.
- Subtitles: `subcheck.rs` (the rules), `subfix.rs`, `subquality.rs`, `ocr.rs`, `subtitles.rs`.
- Converting: `processing/` (`mod.rs` queue, `flows.rs`, `dolby.rs`, `quality.rs`, `probe.rs`, `audio_check.rs`, `listen.rs`, `api.rs`); flow nodes in `processing/boxes/` (`catalog.txt` lists them).
- Radarr/Sonarr: `arr.rs` (send), `arr_view.rs` (read their queue and history), `manage.rs` (the Manage page: every title's state, stuck downloads, quality and seasons).
- Live TV `iptv.rs`, `countries.rs`. Updates `launcher.rs`, `updates.rs`, `version.rs`, `app_updates.rs`, `rights.rs`.
- Migrations: `server/migrations/NNNN_name.sql`. Never edit an applied one.

## Web pages (`server/src/web/`)
- `index.html` is the whole web page (pages are picked by `location.hash`); `tv.html` is the Samsung TV app (`tizen.rs`).

## Apps (`app/lib/`)
- `main.dart`; `src/session.dart` sign-in and server; `src/` holds logic, `src/ui/` the pages.
- Pages: `ui/home.dart`, `film_page.dart`, `show_page.dart`, `discover.dart` (requests), `season_picker.dart`, `search.dart`, `livetv.dart`, `account.dart` (settings), `server_page.dart`, `server_work.dart` and `manage.dart` (Admin), `tv.dart`.
- Player: `ui/player.dart`, `player_controls.dart`; `src/exo_player.dart`, `hdr_out.dart` (HDR on Windows), `cast.dart`, `device.dart`, `reconnect.dart`.
- Looks: `ui/theme.dart`, `widgets.dart`, `wave.dart`, `screen_scale.dart`.
- Android native code: `app/android/app/src/main/kotlin/app/palantiri/palantiri/`.
- App to server call: `core/src/lib.rs` → `app/rust/src/api/palantiri.rs` → generated `src/rust/` (never edit by hand; flutter_rust_bridge 2.13.0).

## Adding things
- **Server address:** add it to the module's `routes()` and to `PUBLIC` or `MEMBER` in `access_tests.rs`, unless Admin-only.
- **Visible text (English and Swedish):** app `tr()`/`count()` + `app/lib/src/swedish.dart`; web and TV `tr()` + `web/swedish.txt`; server messages `server/src/swedish.txt` (translated by `words.rs`). Say "Admin", never "Keeper".
- **What's new:** `app/assets/changes.json`, newest first, with `sv`.

## Checking
- Rust: `cargo test --workspace` (needs ffmpeg and the packages listed in `server.yml`). One module: `cargo test -p palantiri-server <name>`.
- App: `flutter analyze --no-fatal-infos` and `flutter test` in `app/`, Flutter version as in `app.yml`. If Flutter is missing, download that version's `flutter_linux_<version>-stable.tar.xz` from Google's Flutter storage (about 1.5 GB).
- Layout and TV remote: `ci/every-screen.sh`, `ci/tv-smoke.sh` (both run in CI).

Update this map in the same change when you add, move or rename a module or page.
