import 'dart:io' show File, Platform;
import 'dart:math' show max;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'words.dart';

/// What this device can play. Desktops and the Pixels decode AV1 in
/// hardware; on Android we ask the device, so a Chromecast 4K gets a
/// converted stream automatically.
class Device {
  final bool av1;
  final int channels;
  final bool tv;
  final String model;
  /// The screen takes HDR10 (Android TV over HDMI).
  final bool hdr;
  /// Films play in Android's own player (Google TV, not the lite build).
  final bool exo;
  /// Dolby Digital Plus plays here, or goes to a TV or receiver that takes it.
  final bool dolby;
  /// What its owner called it ("Dennis's Pixel", the computer's name).
  final String own;
  const Device({required this.av1, required this.channels, required this.tv, required this.model, this.hdr = false, this.exo = false, this.dolby = true, this.own = ''});

  /// Whether Android's own player can play this sound; if not, it comes from
  /// the server as AAC.
  bool plays(String? codec) => switch ((codec ?? '').toLowerCase()) {
        'dts' || 'truehd' || 'mlp' => false,
        'eac3' || 'ac3' => dolby,
        _ => true,
      };

  /// Known once [get] has run: the player uses Android's own player.
  static bool get useExo => !lite && (_cached?.exo ?? false);

  static Device? _cached;

  /// Known once [get] has run (main does that at start).
  static bool get isTv => _cached?.tv ?? false;

  /// What the signed-in devices list calls this device: its owner's name for
  /// it and what it is, "Dennis's Pixel (Google Pixel 11 Pro)".
  static String get name => named(_cached?.own ?? '', kind);

  static String named(String own, String kind) {
    own = own.trim();
    // The server keeps 60 characters.
    final room = max(12, 57 - kind.length);
    if (own.length > room) own = own.substring(0, room).trim();
    final o = own.toLowerCase(), k = kind.toLowerCase();
    // Never renamed: the name is the model again.
    if (o.isEmpty || o == 'localhost' || k.contains(o)) return kind;
    return o.contains(k) ? own : '$own ($kind)';
  }

  /// Its owner's name for it only, for the phone remote; null when it has none.
  static String? get ownName {
    final n = named(_cached?.own ?? '', kind);
    return n == kind ? null : (_cached!.own.trim());
  }

  /// What it is: "Windows PC", "Google Pixel 11 Pro".
  static String get kind {
    final m = _cached?.model ?? '';
    return switch (defaultTargetPlatform) {
      TargetPlatform.windows => 'Windows PC',
      TargetPlatform.linux => 'Linux computer',
      TargetPlatform.macOS => 'Mac',
      TargetPlatform.iOS => 'iPhone or iPad',
      // "Google Pixel 11 Pro", not "samsung samsung SM-…".
      _ => m.isEmpty || m == 'android' ? (isTv ? 'Android TV' : 'Android') : m[0].toUpperCase() + m.substring(1),
    };
  }

  /// The lite build for slow TV sticks (Chromecast 4K): a still stone, no
  /// big blurs, fewer animations. Built with --dart-define=PALANTIRI_LITE=true.
  static const lite = bool.fromEnvironment('PALANTIRI_LITE');

  /// Little memory for a TV that size (under 3.5 GB in all, like most Google
  /// TVs). When it runs out the whole TV stands still, not just the app.
  static final bool tight = _android && _memoryKb() < 3500 * 1024;

  static int _memoryKb() {
    try {
      final m = RegExp(r'MemTotal:\s+(\d+)').firstMatch(File('/proc/meminfo').readAsStringSync());
      return int.parse(m!.group(1)!);
    } catch (_) {
      return 1 << 40;
    }
  }

  static const _channel = MethodChannel('palantiri/device');

  /// True while the app shows as a small picture-in-picture window.
  static final pip = ValueNotifier(false);

  /// Counts up each time the small window is swiped away.
  static final pipClosed = ValueNotifier(0);

  static bool get _android => !kIsWeb && defaultTargetPlatform == TargetPlatform.android;

  /// Voice search: does this device turn speech into text?
  static Future<bool> canListen() async {
    if (!_android) return false;
    try {
      return await _channel.invokeMethod<bool>('canListen') ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Android's "speak now" screen; null when nothing was said.
  static Future<String?> listen(String prompt) => _channel.invokeMethod<String>('listen', {'prompt': prompt});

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

  /// A phone or tablet (Android or iOS, not a TV).
  static bool get isPhone =>
      !kIsWeb && !isTv && (defaultTargetPlatform == TargetPlatform.android || defaultTargetPlatform == TargetPlatform.iOS);
  static bool get canPip => _android && !isTv;

  static bool _watching = false;

  /// Phones: check every 15 minutes or so, also with the app closed, for
  /// requests that arrived, and tell with a notification.
  static Future<void> watchRequests(String server, String token) async {
    if (!_android || isTv) return;
    try {
      if (!_watching) await _channel.invokeMethod('askNotifications');
      await _channel.invokeMethod('watchRequests', {'server': server, 'token': token, 'lang': language.value});
      _watching = true;
    } catch (_) {}
  }

  static Future<void> stopRequests() async {
    if (!_android) return;
    _watching = false;
    try {
      await _channel.invokeMethod('stopRequests');
    } catch (_) {}
  }

  /// Requests the app already showed, so the phone doesn't tell again.
  static Future<void> toldRequests(List<int> ids) async {
    if (!_android || isTv || ids.isEmpty) return;
    try {
      await _channel.invokeMethod('toldRequests', {'ids': [for (final i in ids) '$i']});
    } catch (_) {}
  }

  static String _computer() {
    try {
      return kIsWeb || !(Platform.isWindows || Platform.isLinux || Platform.isMacOS) ? '' : Platform.localHostname;
    } catch (_) {
      return '';
    }
  }

  static Future<Device> get() async => _cached ?? await again();

  /// Asks the device anew: what the screen takes can change while the app is open.
  static Future<Device> again() async {
    // --dart-define=PALANTIRI_FORCE_TV=true tries the TV layout on a computer.
    var d = Device(av1: true, channels: 2, tv: const bool.fromEnvironment('PALANTIRI_FORCE_TV'), model: defaultTargetPlatform.name, own: _computer());
    if (!kIsWeb && defaultTargetPlatform == TargetPlatform.android) {
      try {
        final m = await _channel.invokeMapMethod<String, Object?>('capabilities');
        if (m != null) {
          d = Device(
            // The lite build is only for the Chromecast with Google TV 4K,
            // whose chip reports an AV1 decoder it can't run smoothly.
            av1: m['av1'] == true && !lite,
            channels: (m['channels'] as int?) ?? 2,
            tv: m['tv'] == true,
            model: (m['model'] as String?) ?? 'Android',
            hdr: m['hdr'] == true,
            exo: m['exo'] == true && !lite,
            dolby: m['dolby'] != false,
            own: (m['name'] as String?) ?? '',
          );
        }
      } catch (_) {}
    }
    return _cached = d;
  }
}
