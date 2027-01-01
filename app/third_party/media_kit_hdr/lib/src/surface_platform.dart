/// The Dart side of the native plugin: `macos/`, `ios/`, `windows/` and
/// `linux/` of this package.
library;

import 'dart:async';

import 'package:flutter/foundation.dart'
    show TargetPlatform, debugPrint, immutable, internal;
import 'package:flutter/services.dart';

import 'attach_options.dart';
import 'eligibility.dart';

/// The platform view type the plugin registers.
const hdrSurfaceViewType = 'media_kit_hdr/surface-view';

/// `attach` error code: mpv or the compositor refused a write.
const attachRefusedCode = 'attach-failed';

/// `attach` error code (Windows): the host window could not be created.
const hostFailedCode = 'host-failed';

/// `attach` error code (Linux): the window was already destroyed.
const windowGoneCode = 'window-gone';

/// Whether the surface on [platform] is a Flutter platform view.
///
/// False on Windows, where mpv draws into a host window behind the
/// transparent Flutter window, and on Linux, where it draws into a Wayland
/// subsurface under the Flutter view: there is no view, and the plugin
/// ignores the attach's `viewId` (sent as 0).
bool surfaceUsesPlatformView(TargetPlatform platform) =>
    platform != TargetPlatform.windows && platform != TargetPlatform.linux;

/// What the host window's screen offers, as the plugin reports it.
///
/// macOS, iOS and Windows fill the EDR fields; Linux fills [hdr] and the
/// output's colour description instead and leaves the headroom at 1.
@immutable
class HdrDisplayInfo {
  /// Creates the description of a screen.
  const HdrDisplayInfo({
    required this.edrHeadroom,
    required this.potentialHeadroom,
    required this.screenName,
    this.hdr = false,
    this.transfer,
    this.primaries,
    this.maxLuminance,
    this.referenceLuminance,
  });

  /// How far above SDR white the screen can draw right now. 1 means no
  /// headroom.
  final double edrHeadroom;

  /// The most headroom the screen can ever offer.
  final double potentialHeadroom;

  /// The screen's name as the system reports it; empty when it does not.
  final String screenName;

  /// Linux: whether the output is in HDR mode (a PQ description).
  final bool hdr;

  /// Linux: the output's transfer function, as the plugin names it (`pq`,
  /// `hlg`, `srgb`, ...).
  final String? transfer;

  /// Linux: the output's primaries, as the plugin names them (`bt2020`,
  /// `srgb`, ...).
  final String? primaries;

  /// Linux: the panel's peak in nits, or the description's when the
  /// compositor does not know the panel's.
  final double? maxLuminance;

  /// Linux: the output's reference (SDR white) luminance in nits.
  final double? referenceLuminance;

  /// Parses the plugin's reply. Not for apps.
  @internal
  static HdrDisplayInfo fromMap(Map<Object?, Object?> map) => HdrDisplayInfo(
        edrHeadroom: (map['edrHeadroom'] as num?)?.toDouble() ?? 1,
        potentialHeadroom: (map['potentialHeadroom'] as num?)?.toDouble() ?? 1,
        screenName: map['screenName'] as String? ?? '',
        hdr: map['hdr'] == true,
        transfer: map['transfer'] as String?,
        primaries: map['primaries'] as String?,
        maxLuminance: (map['maxLuminance'] as num?)?.toDouble(),
        referenceLuminance: (map['referenceLuminance'] as num?)?.toDouble(),
      );

  @override
  bool operator ==(Object other) =>
      other is HdrDisplayInfo &&
      other.edrHeadroom == edrHeadroom &&
      other.potentialHeadroom == potentialHeadroom &&
      other.screenName == screenName &&
      other.hdr == hdr &&
      other.transfer == transfer &&
      other.primaries == primaries &&
      other.maxLuminance == maxLuminance &&
      other.referenceLuminance == referenceLuminance;

  @override
  int get hashCode => Object.hash(
        edrHeadroom,
        potentialHeadroom,
        screenName,
        hdr,
        transfer,
        primaries,
        maxLuminance,
        referenceLuminance,
      );

  @override
  String toString() =>
      'HdrDisplayInfo($screenName, headroom $edrHeadroom/$potentialHeadroom, '
      'hdr $hdr)';
}

/// The colour target the Linux plugin last applied to a surface: mpv's
/// `target-prim`, `target-trc` and `target-peak`, and whether the Wayland
/// surface carries a matching colour description.
///
/// The render API does not expose `video-target-params`, so this is the
/// output side of the stats panel's Color row on Linux.
@immutable
class HdrAppliedTarget {
  /// Creates an applied colour target.
  const HdrAppliedTarget({
    required this.primaries,
    required this.transfer,
    required this.peak,
    required this.tagged,
  });

  /// `target-prim` as set, in mpv's spelling (`bt.2020`); `auto` while mpv
  /// picks the target itself.
  final String primaries;

  /// `target-trc` as set, in mpv's spelling (`pq`); `auto` while mpv picks
  /// the target itself.
  final String transfer;

  /// `target-peak` in nits, or null while it is `auto`.
  final double? peak;

  /// Whether the surface carries a colour description.
  final bool tagged;

  /// Parses the plugin's reply. Not for apps.
  @internal
  static HdrAppliedTarget fromMap(Map<Object?, Object?> map) =>
      HdrAppliedTarget(
        primaries: map['primaries'] as String? ?? 'auto',
        transfer: map['transfer'] as String? ?? 'auto',
        peak: (map['peak'] as num?)?.toDouble(),
        tagged: map['tagged'] == true,
      );
}

/// What `HdrSurfacePlatform.awaitVideoOutput` found.
enum HdrOutputStart {
  /// `current-vo` is set, or the source has no video.
  started,

  /// mpv rejected the video output: it deselected the video track (`vid`
  /// reads `no`, or no video entry in `track-list` is selected). This is
  /// what a gpu-next that cannot run on this Mac looks like.
  failed,

  /// Neither within 2 seconds: the output may only be slow to start.
  timedOut,

  /// The Linux plugin lost the output (its render thread failed a swap or
  /// lost its EGL context) and has already torn it down. The channel never
  /// answers this; [HdrVideoController] does, once the plugin's `surfaceLost`
  /// for its handle has arrived. Not a failure of this app version.
  lost,
}

/// Puts an mpv player's video output into a platform view (macOS, iOS), a
/// host window behind the Flutter window (Windows) or a Wayland subsurface
/// under the Flutter view (Linux), and takes it out.
///
/// On macOS every call reaches mpv on the plugin's own serial queue, never on
/// the main thread: mpv's mac output does `DispatchQueue.main.sync` while it
/// is created and destroyed. The Linux plugin runs on GTK's main loop.
abstract interface class HdrSurfacePlatform {
  /// macOS and iOS: writes `wid` (the view [viewId]), [defaultHdrAttachOptions],
  /// then `vid=auto`. Windows: the same into its host window, with [viewId]
  /// 0. Linux: [viewId] is 0, and the plugin writes the options, then
  /// creates the subsurface at [rect] (the box's global rect in logical
  /// pixels, scaled by [devicePixelRatio]) and a gpu-next render context on
  /// it, then writes `vid=auto`. Returns once the writes are done, before
  /// the output exists.
  ///
  /// Throws a [PlatformException] (`attach-failed`) when mpv or the
  /// compositor refuses: on macOS only `wid` or `vid` (a refused option is
  /// logged), on Windows any write, the first refusal stopping the sequence.
  /// `wid` may already be set, so the caller still detaches. Windows throws
  /// `host-failed` when it could not create the host window, and Linux
  /// `window-gone` when the window has already been destroyed: failures
  /// outside mpv that say nothing about this machine's surface.
  ///
  /// [options] replaces [defaultHdrAttachOptions] as the options written;
  /// null keeps the platform's own.
  Future<void> attach(
    int handle,
    int viewId, {
    Rect? rect,
    double? devicePixelRatio,
    List<(String, String)>? options,
  });

  /// Linux only: moves and resizes the subsurface to [rect], the box's
  /// global rect in logical pixels, scaled by [devicePixelRatio]. A handle
  /// with no live surface is ignored.
  Future<void> setRect(int handle, Rect rect, double devicePixelRatio);

  /// How the output came up after `vid=auto`, checked for up to 2 seconds.
  /// [HdrOutputStart.started] at once for a source whose listed tracks
  /// include no video; [HdrOutputStart.timedOut] when mpv has listed no
  /// tracks by then.
  Future<HdrOutputStart> awaitVideoOutput(int handle);

  /// Writes an mpv option on an attached surface. The Linux plugin ignores
  /// a handle with no live surface (never attached, detached, or lost) and
  /// leaves mpv alone.
  Future<void> setOption(int handle, String name, String value);

  /// Sets `vid=no` and waits, up to 3 seconds, for the output to go. Must
  /// complete before the player is disposed. When the output does not go,
  /// the plugin keeps the host view alive for good, so disposing the player
  /// afterwards is still safe. The Linux plugin leaves mpv alone for a
  /// handle with no live surface (never attached, or lost).
  Future<void> detach(int handle);

  /// What the Linux plugin's probe found. [HdrEligibility.unsupported] when the
  /// plugin is absent or fails.
  Future<HdrEligibility> eligibility();

  /// Linux: the colour target the plugin last applied to [handle]'s surface.
  /// Null when the plugin is absent or fails.
  Future<HdrAppliedTarget?> appliedTarget(int handle);

  /// The host window's screen, on every change of screen or headroom.
  Stream<HdrDisplayInfo> get display;

  /// Linux: the handles whose surface the plugin lost and tore down.
  Stream<int> get surfaceLost;
}

/// [HdrSurfacePlatform] over the plugin's method and event channels.
class HdrSurfaceChannel implements HdrSurfacePlatform {
  /// Sends [attachOptions] with every attach instead of
  /// [defaultHdrAttachOptions].
  const HdrSurfaceChannel({List<(String, String)>? attachOptions})
      : _attachOptions = attachOptions;

  final List<(String, String)>? _attachOptions;

  static const _methods = MethodChannel('media_kit_hdr/surface');
  static const _display = EventChannel('media_kit_hdr/surface/events');

  /// One subscription to the plugin's event channel, shared by [display]
  /// and [surfaceLost]: each `receiveBroadcastStream` call installs its own
  /// handler on the channel, so a second one would take the first's events
  /// and its cancel would stop the plugin sending to both.
  static final StreamController<Map<Object?, Object?>> _events =
      StreamController<Map<Object?, Object?>>.broadcast(
    onListen: _listenToPlugin,
    onCancel: _cancelPlugin,
  );
  // Cancelled by _cancelPlugin, when the last listener of _events goes.
  // ignore: cancel_subscriptions
  static StreamSubscription<Object?>? _pluginSubscription;

  /// The newest display event while the channel is listened to. The plugin
  /// replays its description only when the channel's first listener
  /// arrives, so a [display] listener that joins while [surfaceLost] (or
  /// another [display]) keeps the channel open gets this one first.
  static Map<Object?, Object?>? _lastDisplay;

  static void _listenToPlugin() {
    _pluginSubscription = _display.receiveBroadcastStream().listen((raw) {
      final event = raw as Map<Object?, Object?>;
      if (event['event'] == null) _lastDisplay = event;
      _events.add(event);
    }, onError: _events.addError);
  }

  static Future<void> _cancelPlugin() async {
    final subscription = _pluginSubscription;
    _pluginSubscription = null;
    _lastDisplay = null;
    await subscription?.cancel();
  }

  static List<double> _rectArg(Rect rect) => [
        rect.left,
        rect.top,
        rect.width,
        rect.height,
      ];

  @override
  Future<void> attach(
    int handle,
    int viewId, {
    Rect? rect,
    double? devicePixelRatio,
    List<(String, String)>? options,
  }) =>
      _methods.invokeMethod<void>('attach', {
        'handle': handle,
        'viewId': viewId,
        'options': [
          for (final (name, value)
              in options ?? _attachOptions ?? defaultHdrAttachOptions())
            [name, value],
        ],
        if (rect != null) 'rect': _rectArg(rect),
        if (devicePixelRatio != null) 'devicePixelRatio': devicePixelRatio,
      });

  @override
  Future<void> setRect(int handle, Rect rect, double devicePixelRatio) =>
      _methods.invokeMethod<void>('setRect', {
        'handle': handle,
        'rect': _rectArg(rect),
        'devicePixelRatio': devicePixelRatio,
      });

  @override
  Future<HdrOutputStart> awaitVideoOutput(int handle) async {
    final result = await _methods.invokeMapMethod<String, Object?>(
      'awaitVideoOutput',
      {'handle': handle},
    );
    if (result?['started'] == true) return HdrOutputStart.started;
    if (result?['failed'] == true) return HdrOutputStart.failed;
    return HdrOutputStart.timedOut;
  }

  @override
  Future<void> setOption(int handle, String name, String value) =>
      _methods.invokeMethod<void>('setOption', {
        'handle': handle,
        'name': name,
        'value': value,
      });

  @override
  Future<void> detach(int handle) =>
      _methods.invokeMethod<void>('detach', {'handle': handle});

  @override
  Future<HdrEligibility> eligibility() async {
    final result = await _methods.invokeMapMethod<Object?, Object?>(
      'eligibility',
    );
    if (result == null) throw const FormatException('empty eligibility reply');
    return HdrEligibility.fromMap(result);
  }

  @override
  Future<HdrAppliedTarget?> appliedTarget(int handle) async {
    try {
      final result = await _methods.invokeMapMethod<Object?, Object?>(
        'appliedTarget',
        {'handle': handle},
      );
      return result == null ? null : HdrAppliedTarget.fromMap(result);
    } on MissingPluginException {
      return null;
    } on PlatformException catch (e) {
      debugPrint('[media_kit_hdr] appliedTarget failed: $e');
      return null;
    }
  }

  @override
  Stream<HdrDisplayInfo> get display async* {
    final last = _lastDisplay;
    if (last != null) yield HdrDisplayInfo.fromMap(last);
    yield* _events.stream
        .where((event) => event['event'] == null)
        .map(HdrDisplayInfo.fromMap);
  }

  @override
  Stream<int> get surfaceLost => _events.stream
      .where((event) => event['event'] == 'surfaceLost')
      .map((event) => event['handle'])
      .where((handle) => handle is int)
      .cast<int>();
}
