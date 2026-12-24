import 'dart:async';
import 'dart:math';

import 'package:flutter/foundation.dart';

import 'device.dart';
import 'mine.dart';
import 'session.dart';

/// A playing TV or computer: tells the server what it plays every few
/// seconds and does what a phone remote asks.
class RemoteLink {
  final Session session;
  final Map<String, dynamic> Function() state;
  final void Function(String cmd, dynamic value) onCommand;
  RemoteLink({required this.session, required this.state, required this.onCommand});

  Timer? _tick;
  bool _stopped = false;
  late final String _device = session.deviceId;

  static String get deviceName {
    if (Device.ownName case final n?) return n;
    if (Device.isTv) return 'TV';
    return switch (defaultTargetPlatform) {
      TargetPlatform.windows => 'Windows PC',
      TargetPlatform.linux => 'Linux computer',
      TargetPlatform.macOS => 'Mac',
      _ => 'Tablet',
    };
  }

  void start() {
    if (session.looking) return;
    _tick = Timer.periodic(const Duration(seconds: 4), (_) => _report());
    _report();
    unawaited(_listen());
  }

  /// Right away (after play, pause or a jump), so the phone keeps up.
  void now() => _report();

  Future<void> _report() async {
    if (_stopped || _tick == null) return;
    try {
      await callServer(session, 'POST', '/api/remote/players/$_device', body: {'name': deviceName, ...state()});
    } catch (_) {}
  }

  Future<void> _listen() async {
    var fails = 0;
    while (!_stopped) {
      try {
        final list = await callServer(session, 'GET', '/api/remote/players/$_device/commands', timeout: const Duration(seconds: 35));
        fails = 0;
        for (final c in (list as List? ?? const [])) {
          if (_stopped) return;
          onCommand(c['cmd'] as String, c['value']);
        }
      } catch (_) {
        fails++;
        await Future<void>.delayed(Duration(seconds: min(30, 2 * fails)));
      }
    }
  }

  void stop() {
    _stopped = true;
    if (_tick == null) return; // never started
    _tick!.cancel();
    unawaited(callServer(session, 'DELETE', '/api/remote/players/$_device').then((_) {}, onError: (_) {}));
  }
}
