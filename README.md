<p align="center">
  <img src=".github/images/banner.jpg" alt="Lunarwave: films, shows, requests and live TV. One server of your own, on every screen." width="100%">
</p>

<p align="center">
  <a href="https://github.com/dennis-haggstrom/Lunarwave/actions/workflows/server.yml"><img src="https://github.com/dennis-haggstrom/Lunarwave/actions/workflows/server.yml/badge.svg" alt="Server build"></a>
  <a href="https://github.com/dennis-haggstrom/Lunarwave/actions/workflows/app.yml"><img src="https://github.com/dennis-haggstrom/Lunarwave/actions/workflows/app.yml/badge.svg" alt="App build"></a>
</p>

Lunarwave is a media server you run at home, with its own apps for TV, phone and computer. It plays your films and shows, takes requests from the family, shows live TV from your own IPTV provider, and keeps the files and subtitles in order.

It is made for a household, not for the public: everyone has an account, and one or more **Admins** look after the server.

> [!WARNING]
> **Lunarwave is in alpha.** It is used every day, but things still change and can break. Keep your own backup of anything you can't lose.

[What it does](#what-it-does) · [Apps](#apps) · [Install](#install) · [Settings](#settings) · [Update](#update) · [Security](#security) · [Build it yourself](#build-it-yourself)

<p align="center">
  <img src=".github/images/screens.jpg" alt="Lunarwave on a TV, a computer and a phone" width="100%">
</p>

<p align="center"><sub>The films, shows and people in the pictures are made up.</sub></p>

## What it does

**Watch**
- Films and shows with posters and cast, and your place kept on every device
- Skip intro and recap, next episode, small preview pictures on the timeline, sleep timer
- Cast to a Chromecast or Google TV, use the phone as a remote, or watch together from different places
- Night mode, which evens out loud and quiet sound
- Downloads for offline on Android phones
- The file plays as it is when the device can, and is converted while you watch when it can't

**Request**
- Search for a film or show and ask for it. The request goes to Radarr or Sonarr, and the person who asked is told when it has arrived

**Live TV**
- An M3U or Xtream playlist from your own provider, with a programme guide
- Channels sorted by country, favourites, and catch-up where the provider has it

**Family**
- An account for each person, with their own language (English or Swedish), subtitles, list and history
- Choose who sees films, shows and live TV, set an age limit, and lock a profile with a PIN
- "See it as …" shows an Admin exactly what someone else sees

**Look after the library**
- Conversion flows you build from nodes. A new file is checked before it replaces the old one. More codecs and more nodes are on the way
- Subtitles: finds missing ones, checks that they are in sync, and turns subtitles stored as pictures into text
- Clean-up suggestions for films nobody has watched. Nothing is removed until an Admin says so
- A nightly copy of the database, kept for two weeks

<table>
  <tr>
    <td width="50%"><img src=".github/images/home.jpg" alt="Home in the app"><br><sub>Home</sub></td>
    <td width="50%"><img src=".github/images/films.jpg" alt="The film library"><br><sub>Films</sub></td>
  </tr>
  <tr>
    <td><img src=".github/images/server.jpg" alt="The server's overview page"><br><sub>The server's web page</sub></td>
    <td><img src=".github/images/film-page.jpg" alt="The page of a film"><br><sub>A film</sub></td>
  </tr>
</table>

## Apps

The server carries the apps that fit it. Sign in to its web page, open **Settings**, and download the one for your device. After that the apps get their new versions from your server.

| Device | How to get it |
| --- | --- |
| Android phone or tablet | `Lunarwave-android-arm64.apk` |
| Android TV or Google TV (32-bit) | `Lunarwave-android-arm32.apk` |
| Slower Android TV or Google TV (32-bit) | `Lunarwave-android-arm32lite.apk`, a lighter version |
| Windows | `Lunarwave-windows.zip`. Unpack it and start `lunarwave.exe` |
| Samsung TV from 2017 on | `Lunarwave.wgt`, installed once with Apps2Samsung and the TV in Developer Mode |
| Ubuntu 24.04 or newer, or a Linux built on it | `Lunarwave-ubuntu.deb`. Double-click it and choose Install, or run `sudo apt install ./Lunarwave-ubuntu.deb` |
| Other Linux | [Build it yourself](#build-it-yourself) |
| Web browser | Open the server's address |

Android needs version 7 or newer. There is no iPhone app.

## Install

You need a 64-bit Intel or AMD computer with Docker. The folders with films and shows can be anywhere on it.

### Unraid

1. Open the **Docker** tab and choose **Add Container**.
2. Set **Repository** to `ghcr.io/dennis-haggstrom/lunarwave-server:latest`.
3. Add port `8420`, and the paths `/data`, `/media/movies` and `/media/tv`.
4. For an Intel or AMD graphics card, add the device `/dev/dri`.
5. Add the [settings](#settings) you want as variables, and press **Apply**.

[`unraid/lunarwave-server.xml`](unraid/lunarwave-server.xml) is a template with all of this filled in.

### Docker Compose

```yaml
services:
  lunarwave:
    image: ghcr.io/dennis-haggstrom/lunarwave-server:latest
    container_name: lunarwave
    restart: unless-stopped
    ports:
      - "8420:8420"
    environment:
      TMDB_API_KEY: your-key
      PUID: 1000
      PGID: 1000
    volumes:
      - ./data:/data
      - /path/to/movies:/media/movies
      - /path/to/shows:/media/tv
    devices:
      - /dev/dri:/dev/dri   # remove this line without an Intel or AMD graphics card
```

### First start

Open `http://<your server>:8420` and make the first Admin account. The library is scanned by itself. Live TV and the other people are added on the web page.

Lunarwave only writes in the media folders when you use something that has to: converting, fixing subtitles, or removing a film. If you want none of that, add `:ro` to the media folders.

## Settings

Set these as environment variables. All of them are optional.

| Setting | What it is | Default |
| --- | --- | --- |
| `TMDB_API_KEY` | Posters, descriptions and search. Free from [themoviedb.org](https://www.themoviedb.org/settings/api) | none |
| `RADARR_URL`, `RADARR_API_KEY` | Where film requests go | none |
| `SONARR_URL`, `SONARR_API_KEY` | Where show requests go | none |
| `RADARR_ROOT_FOLDER`, `RADARR_QUALITY_PROFILE` | Folder and quality for new films. The same two exist for `SONARR_` | the first ones |
| `OPENSUBTITLES_API_KEY`, `OPENSUBTITLES_USER`, `OPENSUBTITLES_PASSWORD` | Fetches missing subtitles | none |
| `PUID`, `PGID` | The user and group the server runs as | `99`, `100` |
| `LUNARWAVE_ADMIN_USER`, `LUNARWAVE_ADMIN_PASSWORD` | Makes the first Admin without the web page | none |
| `LUNARWAVE_HWACCEL` | `auto`, `qsv` (Intel), `vaapi` (Intel, AMD), `nvenc` (NVIDIA) or `none` | `auto` |
| `LUNARWAVE_RENDER_DEVICE` | Which graphics card to use | `/dev/dri/renderD128` |
| `LUNARWAVE_RECYCLE` | Where replaced and removed files go. Empty means they are deleted | none |
| `LUNARWAVE_SCRIPTS` | `1` lets the script boxes in flows run commands in the container. With it on, anyone who gets into an Admin account can do so too | off |
| `LUNARWAVE_MOVIES`, `LUNARWAVE_SHOWS` | Media folders inside the container, separated by `:` | `/media/movies`, `/media/tv` |
| `LUNARWAVE_SCAN_INTERVAL_MIN` | Minutes between library scans. `0` is only at start | `60` |
| `TV_DEFAULT_COUNTRIES` | Which countries' channels are shown first | `SE` |

Outside Docker, `LUNARWAVE_DATA` is the folder for the database and pictures, and `LUNARWAVE_LISTEN` is the address and port.

## Update

**With Docker or Unraid:** fetch the new image and restart the container. In Unraid, choose **Check for Updates** and then **apply update**.

**From the web page:** press **Update** on the Overview. Now and then a new version changes the container itself, and the page then asks for an update through Docker instead.

Either way, the database is copied before a new version starts. If the new version doesn't work, the old one and that copy come back by themselves. **Go back**, on the Overview, returns to the version before.

## Security

- To reach the server from outside your home, put it behind a reverse proxy with HTTPS. Don't open port 8420 to the internet.
- Turn on **two-step sign-in** under Settings, for every Admin.
- A new sign-in shows up under Activity, and each device can be signed out on its own.
- The server steps down from root when it starts. If a media folder can't be reached that way, it stays root and says why under Activity.

**Lost the phone with the authenticator app?** Any of these gets you back in:

- one of the ten recovery codes from when you turned it on
- **Sign in with a code** on the new device, approved on one that is still signed in
- another Admin turns it off for you, under People on the web page
- in the container's console: `lunarwave-server two-step-off "<name>"`

## Build it yourself

| Folder | What is in it |
| --- | --- |
| `server/` | The server and its web pages, in Rust (axum, SQLite, ffmpeg) |
| `core/` | Rust code the apps use to talk to the server |
| `app/` | The apps, in Flutter. They play with mpv or, for some files on Android TV, ExoPlayer |
| `unraid/` | The Unraid template |
| `ci/` | Scripts for the automatic builds and tests |

**The server** needs Rust and ffmpeg:

```sh
LUNARWAVE_DATA=./data LUNARWAVE_MOVIES=/path/to/movies LUNARWAVE_SHOWS=/path/to/shows \
TMDB_API_KEY=your-key cargo run --manifest-path server/Cargo.toml
```

**The app** needs Flutter and Rust. On Linux it also needs `ninja-build libgtk-3-dev libmpv-dev cmake clang`:

```sh
cd app
flutter pub get
flutter run
```

**The tests:** `cargo test --workspace`, and `flutter test` in `app/`.

<details>
<summary>How updates work, for anyone changing the code</summary>

<br>

The container starts the launcher ([`launcher.rs`](server/src/launcher.rs)), which runs the version in the image or a newer one in `<data>/versions`. The Update button ([`updates.rs`](server/src/updates.rs)) downloads only the last layer of the newest `:latest` image, which holds the server and the apps. It needs no access to Docker.

- In the `Dockerfile`, the `COPY` of the release must stay the last step that adds files.
- A change to `Dockerfile`, `launcher.rs` or `rights.rs` can't travel this way, so the web page asks for an update through Docker. That always wins over what the button installed.
- **Go back** only puts the copied database back if the newer version changed its structure. What was there is kept in `<data>/backups/undone-version-<build>.db`.
- Some names inside still say `palantiri`, which is what Lunarwave was called at first. Installed apps and servers depend on them, so they stay.

</details>

## Thanks to

[TMDB](https://www.themoviedb.org/) for posters and descriptions, [OpenSubtitles](https://www.opensubtitles.com/) for subtitles, [mpv](https://mpv.io/), [ffmpeg](https://ffmpeg.org/) as built by [Jellyfin](https://jellyfin.org/), [Tesseract](https://github.com/tesseract-ocr/tesseract), and [Whisper](https://github.com/openai/whisper) run by [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx).

<sub>This product uses the TMDB API but is not endorsed or certified by TMDB. Lunarwave comes with no films, shows or channels, only what you add yourself.</sub>
