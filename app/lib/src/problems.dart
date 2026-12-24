
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import 'device.dart';
import 'rust/api/palantiri.dart' as api;
import 'session.dart';
import 'updates.dart';

/// Tells the server when the app crashed, froze or ran out of memory last
/// time (Android keeps a history of why apps stopped), and about errors it
/// catches now. The Keeper sees them under Activity › App problems.
class Problems {
  static Session? _s;
  static int _sent = 0;
  static bool _hooked = false;
  static const _channel = MethodChannel('palantiri/device');

  static Future<void> start(Session s) async {
    _s = s;
    if (!_hooked) {
      _hooked = true;
      final before = FlutterError.onError;
      FlutterError.onError = (d) {
        before?.call(d);
        _send('error', '${d.exceptionAsString()}\n${d.stack.toString().split('\n').take(12).join('\n')}');
      };
      PlatformDispatcher.instance.onError = (e, st) {
        _send('error', '$e\n${st.toString().split('\n').take(12).join('\n')}');
        return true;
      };
    }
    if (kIsWeb || defaultTargetPlatform != TargetPlatform.android) return;
    try {
      final m = await _channel.invokeMapMethod<String, String>('lastExit');
      if (m == null) return;
      final when = DateTime.fromMillisecondsSinceEpoch(int.tryParse(m['at'] ?? '') ?? 0);
      final told = await _report(m['reason'] ?? 'stopped', m['device'],
          '${m['description'] ?? ''}\nat $when · memory ${m['pss_mb']} MB (rss ${m['rss_mb']} MB)\n${m['trace'] ?? ''}'.trim());
      // Not told while the server couldn't be reached: next time, then.
      if (told) await _channel.invokeMethod('exitTold', {'at': m['told']});
    } catch (_) {}
  }

  /// Something that went wrong that isn't a crash (e.g. a sound that
  /// wouldn't play), shown to the Keeper like the rest.
  static void note(String reason, String details) {
    // Counted apart, so they never take the place of a real error.
    if (_noted >= 8) return;
    _noted++;
    _report(reason, null, details);
  }

  static int _noted = 0;

  /// At most 5 errors a run, so a loop of errors can't flood the server.
  static void _send(String reason, String details) {
    if (_sent >= 5) return;
    _sent++;
    _report(reason, null, details);
  }

  static Future<bool> _report(String reason, String? device, String details) async {
    final s = _s;
    if (s == null || s.token == null || s.looking) return false;
    try {
      final d = await Device.get();
      await api.reportProblem(
        baseUrl: s.serverUrl,
        token: s.token!,
        reason: reason,
        device: device ?? '${d.model}${d.tv ? ' (TV)' : ''}${Device.lite ? ' lite' : ''}',
        build: appBuild == 0 ? null : appBuild,
        details: details,
      );
      return true;
    } catch (_) {
      return false;
    }
  }
}
