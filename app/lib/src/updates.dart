import 'dart:async';
import 'dart:convert';
import 'dart:ffi' show Abi;
import 'dart:io';

import 'package:archive/archive_io.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'plain.dart';
import 'device.dart';
import 'fetch.dart';
import 'mine.dart' show ServerError;
import 'rust/api/palantiri.dart' show serverBase;
import 'session.dart';
import 'signed.dart';
import 'ui/theme.dart';
import 'words.dart';

/// This build's number (CI run number); 0 for a build made by hand, which
/// never offers updates.
const appBuild = int.fromEnvironment('PALANTIRI_BUILD');

class AppUpdate {
  final int build;
  final String name;
  final int size;

  /// Windows: made with Lunarwave's own key (signed.dart).
  final String? signature;
  const AppUpdate(this.build, this.name, this.size, [this.signature]);
}

const _channel = MethodChannel('palantiri/device');

/// Which of the server's files fits this device.
String? _kind() {
  if (Platform.isAndroid) {
    if (Device.lite) return 'android-arm32-lite';
    return switch (Abi.current()) {
      Abi.androidArm64 => 'android-arm64',
      Abi.androidArm => 'android-arm32',
      Abi.androidX64 => 'android-x86_64',
      _ => null,
    };
  }
  if (Platform.isWindows) return 'windows';
  return null;
}

/// Where the Windows update script writes what it did.
String get windowsUpdateLog => '${Directory.systemTemp.path}\\palantiri-update.log';

/// When the last Windows update didn't go through: the end of its log.
String? lastWindowsUpdateFailure() {
  if (!Platform.isWindows) return null;
  final f = File(windowsUpdateLog);
  if (!f.existsSync()) return null;
  final text = f.readAsStringSync();
  if (!text.contains('FAILED')) return null;
  final lines = text.trim().split(RegExp(r'\r?\n')).where((l) => l.trim().isNotEmpty).toList();
  return lines.skip(lines.length > 8 ? lines.length - 8 : 0).join('\n');
}

bool get updatesSupported => _kind() != null && appBuild > 0;

HttpClient _client() => HttpClient()..connectionTimeout = const Duration(seconds: 10);

/// A newer app on the server for this device, or null (also when the
/// server can't be asked: this runs by itself).
Future<AppUpdate?> checkForUpdate(Session s) async {
  try {
    return await _askForUpdate(s);
  } catch (_) {
    return null;
  }
}

Future<AppUpdate?> _askForUpdate(Session s) async {
  final kind = _kind();
  if (kind == null || appBuild == 0 || s.token == null) return null;
  final c = _client();
  try {
    final req = await c.getUrl(Uri.parse('${serverBase(baseUrl: s.serverUrl)}/api/app/latest'));
    req.headers.set(HttpHeaders.authorizationHeader, 'Bearer ${s.token}');
    final res = await req.close().timeout(const Duration(seconds: 20));
    final text = await res.transform(utf8.decoder).join().timeout(const Duration(seconds: 20));
    // 404: the server carries no apps.
    if (res.statusCode == 404) return null;
    if (res.statusCode != 200) throw ServerError(res.statusCode, text);
    final body = jsonDecode(text) as Map<String, dynamic>;
    final build = (body['build'] as num?)?.toInt() ?? 0;
    if (build <= appBuild) return null;
    for (final f in (body['files'] as List? ?? const [])) {
      final m = f as Map<String, dynamic>;
      if (m['kind'] == kind) return AppUpdate(build, m['name'] as String, (m['size'] as num?)?.toInt() ?? 0, m['signature'] as String?);
    }
    return null;
  } finally {
    c.close(force: true);
  }
}

/// Fetches the update into [dir], carrying on with what an earlier try left
/// there. Anything else in it (older updates) is cleared away.
Future<File> _download(Session s, AppUpdate u, Directory dir, void Function(double) progress, void Function(bool)? lost) async {
  await dir.create(recursive: true);
  final name = '${u.build}-${u.name}';
  await for (final f in dir.list()) {
    final n = f.uri.pathSegments.lastWhere((p) => p.isNotEmpty);
    if (n != '$name.part' && n != '$name.from') await f.delete(recursive: true);
  }
  return fetchFile(
    Uri.parse('${serverBase(baseUrl: s.serverUrl)}/api/app/download/${Uri.encodeComponent(u.name)}'),
    File('${dir.path}${Platform.pathSeparator}$name'),
    headers: {HttpHeaders.authorizationHeader: 'Bearer ${s.token}'},
    size: u.size,
    progress: progress,
    lost: lost,
  );
}

/// Downloads the update and starts installing it. Returns a message to show,
/// or null when the installer (Android) or the restart (Windows) took over.
Future<String?> installUpdate(Session s, AppUpdate u, void Function(double) progress, {void Function(bool)? lost}) async {
  if (Platform.isAndroid) {
    final cache = await _channel.invokeMethod<String>('cacheDir');
    final dir = Directory('$cache/updates');
    final apk = await _download(s, u, dir, progress, lost);
    final r = await _channel.invokeMethod<String>('install', {'path': apk.path});
    if (r == 'permission') {
      return tr('Android needs to allow Lunarwave to install apps. Turn it on in the page that opened '
          '(on a TV: Settings > Apps > Security & restrictions > Unknown sources > Lunarwave), then choose Update again.');
    }
    return null;
  }
  if (Platform.isWindows) {
    final dir = Directory('${Directory.systemTemp.path}\\palantiri-update');
    final zip = await _download(s, u, dir, progress, lost);
    // Before anything of it is unpacked or run. (Android checks APKs itself.)
    if (!await isOurs(zip, u.build, u.signature)) {
      await dir.delete(recursive: true);
      return tr('This update isn’t signed by Lunarwave, so it wasn’t installed. Nothing was changed. '
          'Try again later, and tell the Keeper if it keeps happening.');
    }
    // Unpack here, while the app still runs, so the script only has to copy.
    final stage = '${dir.path}\\new';
    await extractFileToDisk(zip.path, stage);
    if (!File('$stage\\${File(Platform.resolvedExecutable).uri.pathSegments.last}').existsSync()) {
      return tr('The download doesn’t look like the Windows app. Nothing was changed.');
    }
    final exe = Platform.resolvedExecutable;
    final home = File(exe).parent.path;
    final name = File(exe).uri.pathSegments.last;
    final staged = '$stage\\$name';
    File(windowsUpdateLog).writeAsStringSync('Updating to ${u.build}\r\n');
    // The new app itself finishes the job: it waits for this one to close,
    // copies its files over the old ones and starts the old place again.
    // (A batch script stalled on some PCs, and Dart handles any path.)
    final args = ['--finish-update', '$pid', stage, home, name];
    var writable = true;
    try {
      final probe = File('$home\\.palantiri-write-test');
      probe.writeAsStringSync('x');
      probe.deleteSync();
    } catch (_) {
      writable = false;
    }
    if (writable) {
      await Process.start(staged, args, mode: ProcessStartMode.detached, workingDirectory: stage);
    } else {
      // A folder like Program Files needs administrator rights: Windows asks
      // once (UAC). The command goes base64 so no path can break the quoting.
      String q(String v) => "'${v.replaceAll("'", "''")}'";
      final cmd = 'Start-Process -FilePath ${q(staged)} -Verb RunAs -ArgumentList @(${args.map((a) => q('"$a"')).join(',')})';
      final utf16 = <int>[];
      for (final c in cmd.codeUnits) {
        utf16..add(c & 0xff)..add(c >> 8);
      }
      await Process.start(
        'powershell',
        ['-NoProfile', '-WindowStyle', 'Hidden', '-EncodedCommand', base64.encode(utf16)],
        mode: ProcessStartMode.detached,
      );
    }
    exit(0);
  }
  return tr('Updates aren’t available on this device.');
}

/// lunarwave.exe in [folder], if it is there. palantiri.exe, the same program
/// under its old name, stays beside it for old shortcuts and updates.
String? _newName(String folder) {
  final f = File('$folder\\lunarwave.exe');
  return f.existsSync() ? f.path : null;
}

/// Run by the NEW app from the download folder: wait for the old app (pid)
/// to close, copy every file over the old folder, start the old folder's app.
Future<void> finishWindowsUpdate(List<String> args) async {
  final log = File(windowsUpdateLog);
  void say(String line) {
    try {
      log.writeAsStringSync('$line\r\n', mode: FileMode.append, flush: true);
    } catch (_) {}
  }

  final stage = args[2], home = args[3], name = args[4];
  say('Copying $stage -> $home');
  final files = Directory(stage).listSync(recursive: true).whereType<File>().toList();
  Object? last;
  // The old app may need a moment to let go of its files: retry for 2 min.
  for (var attempt = 0; attempt < 120; attempt++) {
    try {
      for (final f in files) {
        final rel = f.path.substring(stage.length);
        final to = File('$home$rel');
        to.parent.createSync(recursive: true);
        f.copySync(to.path);
      }
      last = null;
      break;
    } catch (e) {
      last = e;
      await Future<void>.delayed(const Duration(seconds: 1));
    }
  }
  if (last != null) {
    say('FAILED: $last');
  } else {
    say('DONE (${files.length} files)');
  }
  try {
    await Process.start(_newName(home) ?? '$home\\$name', const [], mode: ProcessStartMode.detached, workingDirectory: home);
  } catch (e) {
    say('FAILED to start: $e');
  }
}

bool _offered = false;

/// Once per start: if the server has a newer app, ask.
Future<void> offerUpdateOnce(BuildContext context, Session s) async {
  if (_offered || !updatesSupported) return;
  _offered = true;
  final u = await checkForUpdate(s);
  if (u == null || !context.mounted) return;
  await showUpdateDialog(context, s, u);
}

/// From the account page: look now and say what was found.
Future<void> checkNow(BuildContext context, Session s) async {
  AppUpdate? u;
  try {
    u = await _askForUpdate(s);
  } catch (e) {
    if (context.mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(plain(e))));
    return;
  }
  if (!context.mounted) return;
  if (u == null) {
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(tr('You have the newest version.'))));
    return;
  }
  await showUpdateDialog(context, s, u);
}

Future<void> showUpdateDialog(BuildContext context, Session s, AppUpdate u) =>
    showDialog<void>(context: context, builder: (_) => _UpdateDialog(session: s, update: u));

class _UpdateDialog extends StatefulWidget {
  final Session session;
  final AppUpdate update;
  const _UpdateDialog({required this.session, required this.update});

  @override
  State<_UpdateDialog> createState() => _UpdateDialogState();
}

class _UpdateDialogState extends State<_UpdateDialog> {
  double? _progress;
  bool _lost = false;
  String? _message = lastWindowsUpdateFailure() == null
      ? null
      : tr('The last update couldn’t copy its files:\n{0}\n\n'
          'If the app is in Program Files, move its folder to your user folder (e.g. Documents) and try again.', [lastWindowsUpdateFailure()]);

  Future<void> _go() async {
    setState(() {
      _progress = 0;
      _lost = false;
      _message = null;
    });
    try {
      final m = await installUpdate(widget.session, widget.update, (p) {
        if (mounted) setState(() => _progress = p);
      }, lost: (l) {
        if (mounted && l != _lost) setState(() => _lost = l);
      });
      if (!mounted) return;
      if (m == null) {
        Navigator.pop(context);
      } else {
        setState(() {
          _progress = null;
          _message = m;
        });
      }
    } catch (e) {
      if (mounted) {
        setState(() {
          _progress = null;
          _message = tr('The update didn’t download. {0}\nChoose Update to carry on from where it stopped.', [plain(e)]);
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final mb = widget.update.size > 0 ? ' (${(widget.update.size / 1e6).round()} MB)' : '';
    final p = _progress;
    // Not closed by a tap beside it while it downloads: it would go on unseen,
    // and a second one could start next to it.
    return PopScope(canPop: p == null, child: AlertDialog(
      title: Text(tr('A new Lunarwave is ready')),
      content: SizedBox(
        width: 420,
        child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text(tr('Version {0} is on your server{1}. You have {2}.', [widget.update.build, mb, appBuild]),
              style: const TextStyle(color: Pal.quiet)),
          if (p != null) ...[
            const SizedBox(height: 18),
            ClipRRect(borderRadius: BorderRadius.circular(9), child: LinearProgressIndicator(value: p, minHeight: 8)),
            const SizedBox(height: 8),
            Text(
              _lost
                  ? tr('The connection was lost. Carrying on from {0}%…', [(p * 100).round()])
                  : tr('Downloading… {0}%', [(p * 100).round()]),
              style: const TextStyle(color: Pal.quiet, fontSize: 13),
            ),
          ],
          if (_message != null) ...[
            const SizedBox(height: 14),
            Text(_message!, style: const TextStyle(fontSize: 14, height: 1.4)),
          ],
        ]),
      ),
      actions: p != null
          ? const []
          : [
              TextButton(onPressed: () => Navigator.pop(context), child: Text(tr('Later'))),
              FilledButton(autofocus: true, onPressed: _go, child: Text(tr('Update'))),
            ],
    ));
  }
}

/// Windows: puts "Lunarwave" in the Start menu once, so the app can be found
/// by search (and by tools that only see Start menu apps). The app is only
/// unpacked into %LOCALAPPDATA%\Programs, which adds no shortcut by itself.
Future<void> ensureStartMenuShortcut() async {
  if (!Platform.isWindows) return;
  try {
    final appData = Platform.environment['APPDATA'];
    if (appData == null) return;
    final menu = '$appData\\Microsoft\\Windows\\Start Menu\\Programs';
    final lnk = '$menu\\Lunarwave.lnk';
    final exe = _newName(File(Platform.resolvedExecutable).parent.path) ?? Platform.resolvedExecutable;
    // Made already, for this program? (One from before may still point at
    // palantiri.exe. The path is in the file as plain text.)
    final there = File(lnk);
    if (there.existsSync() &&
        latin1.decode(there.readAsBytesSync().where((b) => b != 0).toList()).toLowerCase().contains(File(exe).uri.pathSegments.last.toLowerCase())) {
      return;
    }
    String q(String s) => "'${s.replaceAll("'", "''")}'";
    final script = '\$s = (New-Object -ComObject WScript.Shell).CreateShortcut(${q(lnk)}); '
        '\$s.TargetPath = ${q(exe)}; \$s.WorkingDirectory = ${q(File(exe).parent.path)}; '
        '\$s.IconLocation = ${q('$exe,0')}; \$s.Save()';
    // -EncodedCommand (UTF-16LE base64) keeps the "í" in the folder name intact.
    final bytes = <int>[];
    for (final u in script.codeUnits) {
      bytes..add(u & 0xff)..add(u >> 8);
    }
    await Process.run('powershell', ['-NoProfile', '-NonInteractive', '-EncodedCommand', base64Encode(bytes)]);
    // The one with the app's old name, once the new one is there.
    final old = File('$menu\\Palantiri.lnk');
    if (File(lnk).existsSync() && old.existsSync()) old.deleteSync();
  } catch (_) {}
}
