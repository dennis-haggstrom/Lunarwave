# What is changed here

This is media_kit_video 2.0.1 from pub.dev (MIT, see LICENSE) without its example. Only `linux/` differs:

- `video_output.cc`: with Flutter 3.50 the plugin found no OpenGL context and let the processor draw the picture, in 1080p at most. Now it asks EGL for the display itself. It no longer hands mpv the Wayland or X11 display, which crashed computers without a graphics card and is only needed for decoding without a copy.
- `texture_gl.cc`: Flutter draws on a thread of its own, so closing a film waits for the picture being drawn, and Flutter's textures are deleted on that thread.

When a newer media_kit_video says "H/W rendering" on Linux with our Flutter version, delete this folder and its line under `dependency_overrides` in `app/pubspec.yaml`.
