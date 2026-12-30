import 'dart:async';
import 'dart:io';
import 'dart:ui' show AppExitResponse;

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'session.dart';
import 'updates.dart';
import 'words.dart';

/// Updates that install themselves: a newer app is downloaded while this one
/// is used, and put in place when it isn't. Windows does it when the app is
/// closed, Android 12 and newer a few minutes after someone left it
/// (UpdateWorker.kt). Older Androids and Ubuntu (a password) always ask, so
/// there only the download happens by itself.
class SelfUpdate {
  static const _channel = MethodChannel('palantiri/device');

  /// Downloaded, and installs itself when the app isn't in use.
  static final ready = ValueNotifier<AppUpdate?>(null);
  static String? _stage;
  static Timer? _again;

  /// Android 12 and newer can install an update without asking.
  static bool _android12 = true;

  static Future<void> init() async {
    if (Platform.isWindows) {
      AppLifecycleListener(onExitRequested: () async {
        await closing();
        return AppExitResponse.exit;
      });
    } else if (Platform.isAndroid) {
      _android12 = (await _android())['android12'] ?? false;
    }
  }

  /// For the switch in Settings.
  static String get explained {
    if (Platform.isWindows) return tr('New versions download while you use the app, and install when you close it.');
    if (Platform.isLinux) return tr('New versions download by themselves. Your computer asks for your password before one is installed.');
    return _android12
        ? tr('New versions download while you use the app, and install a few minutes after you leave it.')
        : tr('New versions download by themselves. Android asks you before one is installed.');
  }

  /// Looks for a newer app and gets it ready. Returns it when the person has
  /// to be asked instead: by their own choice, or because it can't be done
  /// without them here.
  static Future<AppUpdate?> look(Session s) async {
    // An app that is left open for days still finds new versions.
    _again ??= Timer.periodic(const Duration(hours: 6), (_) => unawaited(lookQuietly(s)));
    final u = await checkForUpdate(s, clear: true);
    if (u == null) return null;
    final prefs = await SharedPreferences.getInstance();
    // How many times this version has started with a newer one waiting. Third
    // time: something keeps it from installing itself, so ask.
    final (before, times) = (prefs.getInt('update_waits_for'), prefs.getInt('update_waits') ?? 0);
    final now = before == appBuild ? times + 1 : 1;
    await prefs.setInt('update_waits_for', appBuild);
    await prefs.setInt('update_waits', now);
    if (now > 2 || !s.updatesItself || lastWindowsUpdateFailure() != null) return u;
    return await prepare(s, u) ? null : u;
  }

  /// Looks without ever asking.
  static Future<void> lookQuietly(Session s) async {
    if (!s.updatesItself) return;
    final u = await checkForUpdate(s);
    if (u != null && u.build != ready.value?.build) await prepare(s, u);
  }

  /// Downloads [u] and sets it to install itself. False: it has to be asked
  /// for (it is downloaded by then, except on mobile data).
  static Future<bool> prepare(Session s, AppUpdate u) async {
    final android = Platform.isAndroid ? await _android() : const <String, bool>{};
    if (android['metered'] ?? false) return false;
    await cancel();
    try {
      final file = await fetchUpdate(s, u);
      if (Platform.isWindows) {
        if (!appFolderIsOurs()) return false;
        _stage = await unpackUpdate(file, u);
      } else if (Platform.isLinux) {
        return false;
      } else {
        if (!(android['android12'] ?? false) || !(android['allowed'] ?? false)) return false;
        await _channel.invokeMethod('installWhenAway', {'path': file.path});
      }
      // Switched off while it downloaded.
      if (!s.updatesItself) {
        await cancel();
      } else {
        ready.value = u;
      }
      return true;
    } catch (_) {
      return true; // No connection, say. The next start tries again.
    }
  }

  static Future<void> cancel() async {
    ready.value = null;
    _stage = null;
    if (Platform.isAndroid) await _channel.invokeMethod('installWhenAway', {'path': null});
  }

  /// Windows: the app is being closed.
  static Future<void> closing() async {
    final (u, stage) = (ready.value, _stage);
    if (u == null || stage == null) return;
    await cancel();
    try {
      await handOver(stage, u.build, quietly: true);
    } catch (_) {} // Closing always works.
  }

  /// For trying it out without a server (tool/try_closing.dart).
  @visibleForTesting
  static void pretend(AppUpdate u, String stage) {
    _stage = stage;
    ready.value = u;
  }

  static Future<Map<String, bool>> _android() async {
    try {
      return await _channel.invokeMapMethod<String, bool>('updating') ?? const {};
    } catch (_) {
      return const {};
    }
  }
}
