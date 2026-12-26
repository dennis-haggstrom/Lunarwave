import 'package:flutter/services.dart';

import 'device.dart';
import 'words.dart';

/// A finger (or face) instead of typing the PIN, on Android phones that have
/// one (PinFinger.kt). The PIN stays on the phone, locked by Android.
class PinFinger {
  static const _channel = MethodChannel('palantiri/device');

  static Future<T?> _ask<T>(String method, Map<String, Object?> args) async {
    if (!Device.isPhone) return null;
    try {
      return await _channel.invokeMethod<T>(method, args);
    } catch (_) {
      return null;
    }
  }

  /// Whether this phone can, and whether that person has turned it on.
  static Future<(bool, bool)> state(int who) async =>
      (await _ask<bool>('fingerCan', const {}) ?? false, await _ask<bool>('fingerHas', {'who': '$who'}) ?? false);

  static Future<bool> save(int who, String name, String pin) async =>
      await _ask<bool>('fingerSave', {'who': '$who', 'pin': pin, 'title': tr('Use your finger to open {0}', [name]), 'cancel': tr('Cancel')}) ?? false;

  static Future<String?> read(int who, String name) =>
      _ask<String>('fingerRead', {'who': '$who', 'title': tr('Open {0}', [name]), 'cancel': tr('Use the PIN')});

  static Future<void> forget(int who) => _ask<void>('fingerForget', {'who': '$who'});
}
