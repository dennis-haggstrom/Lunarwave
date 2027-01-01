import 'package:flutter/foundation.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import 'attach_options.dart';
import 'controller.dart';
import 'playback_session_policy.dart';
import 'surface_platform.dart';

/// The mpv video surface: mpv's gpu-next output under Flutter's subtitles and
/// chrome. On macOS and iOS it is a platform view; on Windows it is a host
/// window behind the Flutter window; on Linux it is a Wayland subsurface the
/// plugin places under the Flutter view, behind a transparent box that
/// reports where it is.
///
/// The widget only provides the surface. The app calls
/// [HdrVideoController.attach] once the widget is on screen, and draws
/// subtitles and controls over it; nothing opaque may sit over it on Windows
/// and Linux, where the video shows through transparent pixels.
///
/// While built it also holds the screen wakelock during playback and pauses
/// when the app goes to the background, which media_kit's `Video` does itself
/// but this surface bypasses. See [wakelock] and
/// [pauseUponEnteringBackgroundMode].
class HdrVideo extends StatefulWidget {
  /// Creates the surface for [controller].
  const HdrVideo({
    super.key,
    required this.controller,
    this.fit = HdrVideoFit.contain,
    this.wakelock = true,
    this.pauseUponEnteringBackgroundMode = true,
  });

  /// The controller that attaches mpv's output to this surface.
  final HdrVideoController controller;

  /// How the picture fills the box, applied as mpv's `panscan`.
  final HdrVideoFit fit;

  /// Keep the screen on while the player is playing.
  final bool wakelock;

  /// Pause playback when the app enters the background.
  final bool pauseUponEnteringBackgroundMode;

  @override
  State<HdrVideo> createState() => _HdrVideoState();
}

class _HdrVideoState extends State<HdrVideo> {
  // The policy's lifetime is this State's. Moving the widget to another
  // parent in one frame does not preserve the State (only the platform view
  // survives, through controller.viewKey): the new State's initState runs
  // during build and acquires the ref-counted wakelock before the old one's
  // dispose releases it in finalizeTree, so the screen stays on. A move
  // across frames does toggle it.
  PlaybackSessionPolicy? _policy;

  @override
  void initState() {
    super.initState();
    _createPolicy();
    widget.controller.setFit(widget.fit);
  }

  @override
  void didUpdateWidget(HdrVideo old) {
    super.didUpdateWidget(old);
    if (old.controller != widget.controller ||
        old.wakelock != widget.wakelock ||
        old.pauseUponEnteringBackgroundMode !=
            widget.pauseUponEnteringBackgroundMode) {
      _disposePolicy();
      _createPolicy();
    }
    widget.controller.setFit(widget.fit);
  }

  @override
  void dispose() {
    _disposePolicy();
    super.dispose();
  }

  void _createPolicy() {
    if (!widget.wakelock && !widget.pauseUponEnteringBackgroundMode) return;
    _policy = PlaybackSessionPolicy(
      player: widget.controller.player,
      holdWakelock: widget.wakelock,
      pauseOnBackground: widget.pauseUponEnteringBackgroundMode,
    );
  }

  void _disposePolicy() {
    _policy?.dispose();
    _policy = null;
  }

  @override
  Widget build(BuildContext context) {
    final controller = widget.controller;
    // No native surface on the web: a black box, never a platform view.
    if (kIsWeb) return const ColoredBox(color: Color(0xFF000000));
    return switch (defaultTargetPlatform) {
      // Nothing opaque here or above: the subsurface is below the Flutter
      // view and shows only through transparent pixels.
      TargetPlatform.linux => _SurfaceRectBox(
          key: controller.viewKey,
          devicePixelRatio: View.of(context).devicePixelRatio,
          onRect: controller.onRect,
        ),
      // On Windows mpv draws behind the Flutter window, which shows through
      // wherever Flutter paints nothing.
      TargetPlatform.windows => const ColoredBox(color: Color(0x00000000)),
      TargetPlatform.iOS => ColoredBox(
          color: const Color(0xFF000000),
          child: UiKitView(
            key: controller.viewKey,
            viewType: hdrSurfaceViewType,
            creationParamsCodec: const StandardMessageCodec(),
            onPlatformViewCreated: controller.onViewCreated,
          ),
        ),
      TargetPlatform.macOS => ColoredBox(
          color: const Color(0xFF000000),
          child: AppKitView(
            key: controller.viewKey,
            viewType: hdrSurfaceViewType,
            creationParamsCodec: const StandardMessageCodec(),
            onPlatformViewCreated: controller.onViewCreated,
          ),
        ),
      // Android and Fuchsia have no surface: a black box, as on the web.
      TargetPlatform.android ||
      TargetPlatform.fuchsia =>
        const ColoredBox(color: Color(0xFF000000)),
    };
  }
}

/// Linux: the box under the chrome, transparent, reporting its global rect
/// once per frame that laid it out or painted it.
///
/// A leaf render object rather than a widget-level callback, so a move that
/// only repaints (the box shifted by its parent, the window resized) is seen
/// as well as a relayout. The report is a post-frame callback, so several
/// changes in one frame make one report, and the rect is the one that frame
/// put on screen.
class _SurfaceRectBox extends LeafRenderObjectWidget {
  const _SurfaceRectBox({
    super.key,
    required this.devicePixelRatio,
    required this.onRect,
  });

  final double devicePixelRatio;
  final void Function(Rect rect, double devicePixelRatio) onRect;

  @override
  RenderObject createRenderObject(BuildContext context) =>
      _RenderSurfaceRectBox(devicePixelRatio, onRect: onRect);

  @override
  void updateRenderObject(
    BuildContext context,
    _RenderSurfaceRectBox renderObject,
  ) {
    renderObject
      ..devicePixelRatio = devicePixelRatio
      ..onRect = onRect;
  }
}

class _RenderSurfaceRectBox extends RenderBox {
  _RenderSurfaceRectBox(this._devicePixelRatio, {required this.onRect});

  void Function(Rect rect, double devicePixelRatio) onRect;

  double get devicePixelRatio => _devicePixelRatio;
  double _devicePixelRatio;
  set devicePixelRatio(double value) {
    if (value == _devicePixelRatio) return;
    _devicePixelRatio = value;
    markNeedsPaint();
  }

  bool _reportScheduled = false;

  @override
  bool get sizedByParent => true;

  @override
  Size computeDryLayout(BoxConstraints constraints) =>
      constraints.hasBoundedWidth && constraints.hasBoundedHeight
          ? constraints.biggest
          : constraints.smallest;

  @override
  void performResize() {
    super.performResize();
    _scheduleReport();
  }

  // Only layout and paint report. A move that changes nothing but an
  // ancestor layer's offset (a route transition, a scroll in a repaint
  // boundary) repaints neither this box nor its layout, so the subsurface
  // keeps its last rect until the next layout or paint of this box.
  @override
  void paint(PaintingContext context, Offset offset) => _scheduleReport();

  void _scheduleReport() {
    if (_reportScheduled) return;
    _reportScheduled = true;
    SchedulerBinding.instance.addPostFrameCallback((_) {
      _reportScheduled = false;
      if (!attached || !hasSize) return;
      onRect(localToGlobal(Offset.zero) & size, _devicePixelRatio);
    }, debugLabel: 'media_kit_hdr surface rect');
  }
}
