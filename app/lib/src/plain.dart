import 'dart:async';
import 'dart:io' show FileSystemException, IOException, Platform;

import 'package:material_ui/material_ui.dart';
import 'words.dart';

import 'mine.dart' show ServerError;

/// What went wrong and what to do about it, in words anyone understands.
/// Every message the app shows about an error goes through here: never the
/// technical text of the error itself.
String plain(Object e) {
  if (e is ServerError) return _sentence(e.reason);
  if (e is TimeoutException) return tr('The server took too long to answer. Try again in a moment.');
  // (Also an IOException, but it is this device's disk, not the server.)
  if (e is FileSystemException) {
    return e.osError?.errorCode == (Platform.isWindows ? 112 : 28)
        ? tr('There isn’t enough room on this device. Free some space and try again.')
        : tr('A file on this device is in use or can’t be changed. Try again in a moment.');
  }
  if (e is IOException) return unreachable;
  final s = e.toString();
  // The Rust core, and what the app itself says with Exception('…').
  final words = RegExp(r'^AnyhowException\((.*)\)$', dotAll: true).firstMatch(s)?[1] ?? (s.startsWith('Exception: ') ? s.substring(11) : null);
  if (words == null || words.trim().isEmpty) return tr('Something went wrong. Try again.');
  return _sentence(words.trim());
}

/// Does something a press asked for; if it fails, says why at the bottom.
Future<void> orSay(BuildContext context, Future<void> Function() act) async {
  final m = ScaffoldMessenger.of(context);
  try {
    await act();
  } catch (e) {
    m.showSnackBar(SnackBar(content: Text(plain(e))));
  }
}

String get unreachable => tr('Can’t reach the server. Check your connection and that the server is on, then try again.');

/// A server that answers without words, only with a number.
String byNumber(int status) => switch (status) {
      502 || 503 || 504 => tr('The server isn’t answering right now. It may be restarting: try again in a minute'),
      413 => tr('That file is too big'),
      404 => tr('That isn’t here any more'),
      _ => tr('Something went wrong on the server (error {0}). Try again in a moment', [status]),
    };

String _sentence(String s) {
  final l = s.toLowerCase();
  if (l.startsWith('could not reach the server')) return unreachable;
  if (l == 'sign in first') return tr('You are signed out. Sign in again.');
  // Servers from before these had better words.
  if (l == 'not found') return tr('That isn’t here any more.');
  if (l == 'database error' || l == 'server error') return tr('Something went wrong on the server. Try again in a moment.');
  if (l.isEmpty) return tr('Something went wrong. Try again.');
  final t = s[0].toUpperCase() + s.substring(1);
  return tr(RegExp(r'[.!?…]$').hasMatch(t) ? t : '$t.');
}
