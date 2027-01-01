# What is changed here

This is media_kit_hdr 0.1.0 from pub.dev (MIT, see LICENSE), sha256 of the archive
`4babdc1b7f094bfca1ecbe31b7449a9967930bd974af6e3fb88c0d0cacc94dfd`, without its example, tests and
the parts for Linux, macOS and iOS. It draws HDR films on Windows: mpv draws in a window of its own
behind the app's (`windows/src/host_window.h`), and the app is see-through where the picture is.

- `pubspec.yaml`: only Windows. The Linux part needs a newer mpv than Ubuntu has and would break that build.
- `windows/CMakeLists.txt`: the tests are left out.
- `lib/media_kit_hdr.dart` also exports `HdrSurfaceChannel`, to ask about the screen before there is a player.

It brings no libmpv. The Windows job in `.github/workflows/app.yml` already puts in a full, new one,
so `media_kit_hdr_libs_windows` is not needed.
