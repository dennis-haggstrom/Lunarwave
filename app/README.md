# The Lunarwave apps

One Flutter app for Android phones and tablets, Google TV, Windows and Linux. What it looks like and how to build it is in the [main README](../README.md#build-it-yourself).

- `lib/src/ui/` is what you see; `lib/src/` is the rest (casting, downloads, updates, the player on Android TV).
- `rust/` connects the app to `core/`, the Rust code that talks to the server.
- `assets/changes.json` is the "What's new" list in the apps and on the server's web page.
- `lib/src/swedish.dart` holds every text in Swedish. A new text needs one there, and `flutter test` checks it.
