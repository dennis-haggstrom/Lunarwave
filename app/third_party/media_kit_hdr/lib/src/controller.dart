/// The controller that attaches mpv's output to the surface, one per
/// [Player].
library;

import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:media_kit/media_kit.dart';

import 'attach_options.dart';
import 'surface_platform.dart';

/// How long the platform view (macOS, iOS) or the box's first rect (Linux)
/// may take to appear before the surface counts as failed. Either is one
/// frame or one round trip to AppKit, so reaching this means the plugin is
/// missing, not slow.
const _viewCreationTimeout = Duration(seconds: 5);

/// How long a detach waits for the plugin's reply.
///
/// The plugin runs every call on one serial queue, so the reply can sit
/// behind an `awaitVideoOutput` still polling (up to 2 seconds) before the
/// detach's own `current-vo` poll (up to 3 seconds) even starts. 7 seconds
/// is that 2 + 3 plus slack for the writes around them. Expiring sooner
/// would let the caller dispose the player, freeing the mpv handle, while
/// the queue is still reading properties of it. Past this bound the queue
/// is stuck on an mpv core that stopped answering; the plugin keeps the
/// host views alive, so the player may still be disposed.
const _detachReplyTimeout = Duration(seconds: 7);

/// How long the attach writes may take. They are a handful of option
/// writes; no reply by then means the plugin's queue is stuck, and the
/// app should fall back instead of waiting on it.
const _attachReplyTimeout = Duration(seconds: 5);

/// What [HdrVideoController.attach] came to.
enum HdrAttachResult {
  /// The output is in the surface.
  attached,

  /// mpv or the compositor refused an attach write: this libmpv cannot run
  /// the surface as configured. On Windows and Linux the next attach is
  /// refused the same way, so an app may remember it; on macOS and iOS it
  /// costs this playback only.
  refused,

  /// The surface could not be used this time, for a reason that says
  /// nothing about the libmpv: the platform view (or, on Linux, the box's
  /// first rect) never appeared, the plugin did not reply in time, was
  /// unavailable, or failed outside mpv (the Windows host window, a Linux
  /// window already gone).
  unavailable,

  /// The Linux plugin lost the surface between the attach writes and their
  /// reply, and has already torn it down. Not a failure of this app version.
  lost,

  /// [HdrVideoController.detach] ran first.
  cancelled,
}

/// The surface's hold on one [Player]: its platform view (or, on Linux, the
/// box's rect), its handle while attached, and the panscan it last sent.
///
/// One per player. The view is keyed globally so it survives the app moving
/// it between layouts: a new view would be a new native view, and the old
/// one leaving its window detaches the output.
class HdrVideoController {
  /// [attachOptions] replaces [defaultHdrAttachOptions] as what every attach
  /// writes, after `wid` and before `vid=auto`.
  HdrVideoController(
    this.player, {
    List<(String, String)>? attachOptions,
    @visibleForTesting HdrSurfacePlatform? platform,
  })  : _platform = platform ?? HdrSurfaceChannel(attachOptions: attachOptions),
        _attachOptions = attachOptions {
    // Without a platform view there is nothing to wait for: the plugin
    // ignores the view id. Completed here, not when the surface widget is
    // built, so an attach whose widget is not on screen (a minimized
    // window) does not wait for a view that never comes. Linux has no view
    // either, but its attach needs the box's rect, so the first rect
    // completes it instead (see [onRect]).
    final target = defaultTargetPlatform;
    if (!surfaceUsesPlatformView(target) && target != TargetPlatform.linux) {
      _viewId.complete(0);
    }
    _colorspaceHint = (attachOptions ?? defaultHdrAttachOptions())
        .firstWhere(
          (o) => o.$1 == 'target-colorspace-hint',
          orElse: () => ('target-colorspace-hint', 'auto'),
        )
        .$2;
  }

  /// The player whose output this controller attaches.
  final Player player;

  final HdrSurfacePlatform _platform;
  final List<(String, String)>? _attachOptions;

  final _viewKey = GlobalKey(debugLabel: 'media_kit_hdr surface');

  /// The key the surface widget carries. Not for apps: [HdrVideo] uses it.
  @internal
  GlobalKey get viewKey => _viewKey;

  final _viewId = Completer<int>();
  final _cancelled = Completer<void>();
  final _lost = Completer<void>();
  int? _handle;
  HdrVideoFit? _fit;
  Future<void>? _detaching;

  /// Linux: the box's latest global rect and device pixel ratio, and the
  /// pair the plugin last got (with the attach, or through `setRect`).
  Rect? _rect;
  double? _devicePixelRatio;
  Rect? _sentRect;
  double? _sentDevicePixelRatio;
  StreamSubscription<int>? _lostEvents;

  /// Completes when the Linux plugin reports it lost this player's surface
  /// (a failed swap or a lost EGL context on its render thread). The plugin
  /// has torn the surface down by then and leaves mpv alone from there on,
  /// so the playback may go on with the texture. A lost surface is not a
  /// refusal: nothing says the next one would fail. Never completes on
  /// macOS, iOS or Windows.
  Future<void> get lost => _lost.future;

  /// Whether [lost] has completed.
  bool get isLost => _lost.isCompleted;

  /// The host window's screen, on every change of screen or headroom.
  Stream<HdrDisplayInfo> get display => _platform.display;

  /// The `target-colorspace-hint` mpv has: the attach options' until the
  /// source's gamma is known.
  late String _colorspaceHint;
  StreamSubscription<VideoParams>? _videoParams;

  /// The platform view's creation (macOS, iOS). Not for apps.
  @internal
  void onViewCreated(int id) {
    if (!_viewId.isCompleted) _viewId.complete(id);
  }

  /// Linux: the box's global rect in logical pixels, after a frame laid it
  /// out or painted it. The first one stands in for the platform view's
  /// creation (view id 0); later ones move the subsurface, each only when it
  /// differs from what the plugin last got. Not for apps.
  @internal
  void onRect(Rect rect, double devicePixelRatio) {
    _rect = rect;
    _devicePixelRatio = devicePixelRatio;
    if (!_viewId.isCompleted) {
      _viewId.complete(0);
      return;
    }
    final handle = _handle;
    // No handle yet: the attach sends the latest rect itself.
    if (handle == null || _cancelled.isCompleted || isLost) return;
    if (rect == _sentRect && devicePixelRatio == _sentDevicePixelRatio) {
      return;
    }
    _sentRect = rect;
    _sentDevicePixelRatio = devicePixelRatio;
    unawaited(_sendRect(handle, rect, devicePixelRatio));
  }

  Future<void> _sendRect(int handle, Rect rect, double dpr) async {
    try {
      await _platform.setRect(handle, rect, dpr);
    } on PlatformException catch (e) {
      debugPrint('[media_kit_hdr] setRect failed: ${e.code} ${e.message}');
    }
  }

  /// Linux: follows the plugin's `surfaceLost` for [handle]. Subscribed
  /// before the attach call, so a loss straight after it is not missed.
  void _followLoss(int handle) {
    if (defaultTargetPlatform != TargetPlatform.linux) return;
    // A second attach replaces the first one's subscription, not leaks it.
    unawaited(_lostEvents?.cancel());
    _lostEvents = _platform.surfaceLost.listen(
      (lostHandle) {
        if (lostHandle != handle || _lost.isCompleted) return;
        debugPrint('[media_kit_hdr] the plugin lost the surface');
        _lost.complete();
      },
      onError: (Object e) => debugPrint('[media_kit_hdr] event stream: $e'),
    );
  }

  /// Waits for the platform view (on Linux, the box's first rect) and the
  /// player's handle, then attaches. Anything but [HdrAttachResult.attached]
  /// means the surface cannot be used for this playback. Never throws.
  Future<HdrAttachResult> attach() async {
    final int viewId;
    final int handle;
    try {
      final view = await _unlessCancelled(
        _viewId.future,
      ).timeout(_viewCreationTimeout);
      if (view == null) return HdrAttachResult.cancelled;
      viewId = view;
      final resolved = await _unlessCancelled(player.handle);
      if (resolved == null) return HdrAttachResult.cancelled;
      handle = resolved;
    } on TimeoutException {
      debugPrint('[media_kit_hdr] platform view never appeared');
      return HdrAttachResult.unavailable;
    }
    if (_cancelled.isCompleted) return HdrAttachResult.cancelled;
    // Before the call, so a detach racing this attach still detaches it:
    // the plugin runs both on one serial queue, in the order they arrive.
    _handle = handle;
    _followLoss(handle);
    final rect = _rect;
    _sentRect = rect;
    _sentDevicePixelRatio = _devicePixelRatio;
    try {
      await _platform
          .attach(
            handle,
            viewId,
            rect: rect,
            devicePixelRatio: _devicePixelRatio,
            options: _attachOptions,
          )
          .timeout(_attachReplyTimeout);
    } on PlatformException catch (e) {
      debugPrint('[media_kit_hdr] attach failed: ${e.code} ${e.message}');
      if (isLost) return HdrAttachResult.lost;
      return e.code == attachRefusedCode
          ? HdrAttachResult.refused
          : HdrAttachResult.unavailable;
    } on MissingPluginException {
      debugPrint('[media_kit_hdr] no native surface plugin on this platform');
      return HdrAttachResult.unavailable;
    } on TimeoutException {
      // The caller's teardown detaches whatever the writes got to.
      debugPrint(
        '[media_kit_hdr] attach got no reply within '
        '${_attachReplyTimeout.inSeconds}s',
      );
      return HdrAttachResult.unavailable;
    }
    // A detach sent while the attach was in flight is already queued behind
    // it: nothing more may go to a handle on its way out.
    if (_cancelled.isCompleted) return HdrAttachResult.cancelled;
    // Lost between the writes and here: the plugin has already torn the
    // surface down.
    if (isLost) return HdrAttachResult.lost;
    final fit = _fit;
    if (fit != null) await _sendFit(handle, fit);
    if (_cancelled.isCompleted) return HdrAttachResult.cancelled;
    _followColorspace(handle);
    return HdrAttachResult.attached;
  }

  /// Turns `target-colorspace-hint` on for an HDR source and off for SDR,
  /// as the source's gamma becomes known or changes. See `colorspaceHintFor`.
  void _followColorspace(int handle) {
    void apply(VideoParams params) {
      final hint = colorspaceHintFor(params.gamma);
      if (hint == null || hint == _colorspaceHint || _cancelled.isCompleted) {
        return;
      }
      _colorspaceHint = hint;
      unawaited(_sendOption(handle, 'target-colorspace-hint', hint));
    }

    _videoParams = player.stream.videoParams.listen(apply);
    apply(player.state.videoParams);
  }

  /// [future]'s value, or null once [detach] has run.
  Future<T?> _unlessCancelled<T extends Object>(Future<T> future) =>
      Future.any<T?>([future, _cancelled.future.then((_) => null)]);

  /// How mpv's output came up. Call once the source's tracks are known.
  ///
  /// A check that could not run reads as [HdrOutputStart.timedOut]: it says
  /// nothing about whether gpu-next works on this machine. A surface the
  /// plugin lost reads as [HdrOutputStart.lost], whatever the plugin
  /// answered: with nothing attached it answers `failed`, which would
  /// otherwise be taken for a failure of this app version.
  Future<HdrOutputStart> awaitVideoOutput() async {
    final handle = _handle;
    if (handle == null) return HdrOutputStart.timedOut;
    if (isLost) return HdrOutputStart.lost;
    final HdrOutputStart start;
    try {
      start = await _platform.awaitVideoOutput(handle);
    } on PlatformException catch (e) {
      debugPrint('[media_kit_hdr] start check failed: ${e.code} ${e.message}');
      return isLost ? HdrOutputStart.lost : HdrOutputStart.timedOut;
    } on MissingPluginException {
      return HdrOutputStart.timedOut;
    }
    // The plugin sends `surfaceLost` before it answers a check on a surface
    // it has just torn down, and both arrive here in that order.
    return isLost ? HdrOutputStart.lost : start;
  }

  /// Linux: the colour target the plugin last applied to this surface. Null
  /// before the attach, after a loss, elsewhere, and when the plugin does
  /// not answer.
  Future<HdrAppliedTarget?> appliedTarget() async {
    final handle = _handle;
    if (handle == null || isLost) return null;
    return _platform.appliedTarget(handle);
  }

  /// Sends `panscan` for [fit] now, or on attach.
  void setFit(HdrVideoFit fit) {
    if (fit == _fit) return;
    _fit = fit;
    final handle = _handle;
    if (handle != null && !_cancelled.isCompleted) {
      unawaited(_sendFit(handle, fit));
    }
  }

  Future<void> _sendFit(int handle, HdrVideoFit fit) =>
      _sendOption(handle, 'panscan', panscanFor(fit));

  /// Writes an mpv option on the attached surface. A refusal is logged. Does
  /// nothing before the attach or after a detach; on Linux the plugin also
  /// leaves mpv alone for a lost surface.
  Future<void> setOption(String name, String value) async {
    final handle = _handle;
    if (handle == null || _cancelled.isCompleted) return;
    await _sendOption(handle, name, value);
  }

  Future<void> _sendOption(int handle, String name, String value) async {
    try {
      await _platform.setOption(handle, name, value);
    } on PlatformException catch (e) {
      debugPrint('[media_kit_hdr] $name failed: ${e.code} ${e.message}');
    } on MissingPluginException {
      debugPrint('[media_kit_hdr] $name: no native surface plugin');
    }
  }

  /// Takes the output out of the view. Completes before the player may be
  /// disposed, within 7 seconds, and never throws. Idempotent. On Linux,
  /// with no live surface (never attached, or lost) it leaves mpv alone, so
  /// a texture fallback keeps its video.
  Future<void> detach() => _detaching ??= _detach();

  Future<void> _detach() async {
    if (!_cancelled.isCompleted) _cancelled.complete();
    unawaited(_videoParams?.cancel());
    _videoParams = null;
    unawaited(_lostEvents?.cancel());
    _lostEvents = null;
    final handle = _handle;
    if (handle == null || isLost) return;
    try {
      await _platform.detach(handle).timeout(_detachReplyTimeout);
    } on TimeoutException {
      debugPrint(
        '[media_kit_hdr] detach got no reply within '
        '${_detachReplyTimeout.inSeconds}s; disposing anyway',
      );
    } catch (e) {
      debugPrint('[media_kit_hdr] detach failed: $e');
    }
  }
}
