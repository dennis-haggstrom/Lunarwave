import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

/// What this device can play. Desktops and the Pixels decode AV1 in
/// hardware; on Android we ask the device, so a Chromecast 4K gets a
/// converted stream automatically.
class Device {
  final bool av1;
  final int channels;
  final bool tv;
  final String model;
  const Device({required this.av1, required this.channels, required this.tv, required this.model});

  static Device? _cached;

  /// Known once [get] has run (main does that at start).
  static bool get isTv => _cached?.tv ?? false;

  /// The lite build for slow TV sticks (Chromecast 4K): a still stone, no
  /// big blurs, fewer animations. Built with --dart-define=PALANTIRI_LITE=true.
  static const lite = bool.fromEnvironment('PALANTIRI_LITE');
  static const _channel = MethodChannel('palantiri/device');

  /// True while the app shows as a small picture-in-picture window.
  static final pip = ValueNotifier(false);

  /// Counts up each time the small window is swiped away.
  static final pipClosed = ValueNotifier(0);

  static bool get _android => !kIsWeb && defaultTargetPlatform == TargetPlatform.android;

  /// While a film plays on a phone, leaving the app keeps it playing in a
  /// small window.
  static Future<void> pipReady(bool ready) async {
    if (!_android || isTv) return;
    _channel.setMethodCallHandler((call) async {
      if (call.method == 'pip') pip.value = call.arguments == true;
      if (call.method == 'pipClosed') pipClosed.value++;
    });
    try {
      await _channel.invokeMethod('pipReady', {'ready': ready});
    } catch (_) {}
    if (!ready) pip.value = false;
  }

  /// Shrinks the app into the small window now.
  static Future<bool> pipNow() async {
    if (!_android || isTv) return false;
    try {
      return await _channel.invokeMethod<bool>('pipNow') ?? false;
    } catch (_) {
      return false;
    }
  }

  static bool get canPip => _android && !isTv;

  static Future<Device> get() async {
    if (_cached != null) return _cached!;
    // --dart-define=PALANTIRI_FORCE_TV=true tries the TV layout on a computer.
    var d = Device(av1: true, channels: 2, tv: const bool.fromEnvironment('PALANTIRI_FORCE_TV'), model: defaultTargetPlatform.name);
    if (!kIsWeb && defaultTargetPlatform == TargetPlatform.android) {
      try {
        final m = await _channel.invokeMapMethod<String, Object?>('capabilities');
        if (m != null) {
          d = Device(
            av1: m['av1'] == true,
            channels: (m['channels'] as int?) ?? 2,
            tv: m['tv'] == true,
            model: (m['model'] as String?) ?? 'Android',
          );
        }
      } catch (_) {}
    }
    return _cached = d;
  }
}
