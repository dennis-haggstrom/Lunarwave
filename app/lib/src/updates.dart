import 'dart:async';
import 'dart:convert';
import 'dart:ffi' show Abi;
import 'dart:io';
import 'dart:isolate';

import 'package:archive/archive_io.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:path_provider/path_provider.dart';

import 'busy_files.dart';
import 'plain.dart';
import 'device.dart';
import 'fetch.dart';
import 'mine.dart' show ServerError;
import 'rust/api/palantiri.dart' show serverBase;
import 'problems.dart';
import 'self_update.dart';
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

  /// Windows and Ubuntu: made with Lunarwave's own key (signed.dart).
  final String? signature;
  const AppUpdate(this.build, this.name, this.size, [this.signature]);
}

const _channel = MethodChannel('palantiri/device');

/// Where the Ubuntu package (ci/make-deb.sh) puts the app. One built or
/// unpacked by hand somewhere else is left alone.
const _debHome = '/opt/lunarwave';
final _fromDeb = Platform.isLinux && Abi.current() == Abi.linuxX64 && File(Platform.resolvedExecutable).parent.path == _debHome;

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
  if (_fromDeb) return 'linux-deb';
  return null;
}

/// Where the Windows update script writes what it did.
String get windowsUpdateLog => _temp('log');

final _sep = Platform.pathSeparator;
String _temp(String end) => '${Directory.systemTemp.path}${_sep}palantiri-update.$end';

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
/// [clear]: when there is none, what is left of the last one goes.
Future<AppUpdate?> checkForUpdate(Session s, {bool clear = false}) async {
  try {
    final u = await _askForUpdate(s);
    if (u == null && clear && s.token != null) await clearUpdates();
    return u;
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

/// Where updates wait until they are installed.
Future<Directory> _updatesFolder() async => Platform.isAndroid
    ? Directory('${await _channel.invokeMethod<String>('cacheDir')}/updates')
    // (On Linux everyone shares the temporary folder, so not there.)
    : Platform.isLinux
        ? Directory('${(await getApplicationCacheDirectory()).path}/updates')
        : Directory('${Directory.systemTemp.path}${_sep}palantiri-update');

/// Clears away what is left of updates, all but the names in [keep].
Future<void> clearUpdates([Set<String> keep = const {}]) async {
  try {
    final dir = await _updatesFolder();
    if (!await dir.exists()) return;
    await for (final f in dir.list()) {
      if (keep.contains(f.uri.pathSegments.lastWhere((p) => p.isNotEmpty))) continue;
      try {
        await f.delete(recursive: true);
      } on FileSystemException catch (_) {} // Still in use: next time.
    }
  } on FileSystemException catch (_) {}
}

/// The download that is going on. There is only ever one: pressing Update
/// while it already downloads by itself follows that one.
class _Fetching {
  final int build;
  late final Future<File> file;
  final progress = <void Function(double)>[];
  final lost = <void Function(bool)>[];
  _Fetching(this.build);
}

_Fetching? _fetching;

/// Fetches the update, carrying on with what an earlier try left. One that
/// has arrived already is not fetched again.
Future<File> fetchUpdate(Session s, AppUpdate u, {void Function(double)? progress, void Function(bool)? lost}) async {
  while (_fetching != null && _fetching!.build != u.build) {
    try {
      await _fetching!.file;
    } catch (_) {}
  }
  var now = _fetching;
  if (now == null) {
    final f = now = _fetching = _Fetching(u.build);
    f.file = _download(s, u, (p) {
      for (final tell in f.progress) {
        tell(p);
      }
    }, (l) {
      for (final tell in f.lost) {
        tell(l);
      }
    }).whenComplete(() => _fetching = null);
  }
  if (progress != null) now.progress.add(progress);
  if (lost != null) now.lost.add(lost);
  return now.file;
}

Future<File> _download(Session s, AppUpdate u, void Function(double) progress, void Function(bool) lost) async {
  final dir = await _updatesFolder();
  await dir.create(recursive: true);
  final name = '${u.build}-${u.name}';
  await clearUpdates({name, '$name.part', '$name.from', 'new-${u.build}'});
  final whole = File('${dir.path}$_sep$name');
  if (u.size > 0 && await whole.exists() && await whole.length() == u.size) return whole;
  return fetchFile(
    Uri.parse('${serverBase(baseUrl: s.serverUrl)}/api/app/download/${Uri.encodeComponent(u.name)}'),
    whole,
    headers: {HttpHeaders.authorizationHeader: 'Bearer ${s.token}'},
    size: u.size,
    progress: progress,
    lost: lost,
  );
}

/// The update isn't what it should be. The text says so.
class UpdateRefused implements Exception {
  final String text;
  const UpdateRefused(this.text);
  @override
  String toString() => text;
}

Future<String>? _unpacking;

/// Windows: checks the zip and unpacks it, ready to be copied over the app.
/// Away from the main thread, so a film that plays doesn't stutter.
Future<String> unpackUpdate(File zip, AppUpdate u) =>
    _unpacking ??= _unpack(zip, u).whenComplete(() => _unpacking = null);

Future<String> _unpack(File zip, AppUpdate u) async {
  final dir = zip.parent.path;
  final (path, build, signature) = (zip.path, u.build, u.signature);
  // Before anything of it is unpacked or run. (Android checks APKs itself.)
  if (!await Isolate.run(() => isOurs(File(path), build, signature))) {
    await clearUpdates();
    throw UpdateRefused(tr(_notSigned));
  }
  final stage = '$dir${_sep}new-$build';
  final half = '$stage.part';
  for (final old in [Directory(half), Directory(stage)]) {
    await whenFree(() async {
      if (await old.exists()) await old.delete(recursive: true);
    });
  }
  await Isolate.run(() => extractFileToDisk(path, half));
  if (!File('$half$_sep${_programName()}').existsSync()) {
    throw UpdateRefused(tr('The download doesn’t look like the Windows app. Nothing was changed.'));
  }
  // (The virus scanner looks at the new files just now.)
  await whenFree(() => Directory(half).rename(stage), tries: 120);
  return stage;
}

String _programName() => File(Platform.resolvedExecutable).uri.pathSegments.last;

/// Windows: can the app's own folder be written to without asking? (Program
/// Files can't.)
bool appFolderIsOurs() {
  try {
    final probe = File('${File(Platform.resolvedExecutable).parent.path}$_sep.palantiri-write-test');
    probe.writeAsStringSync('x');
    probe.deleteSync();
    return true;
  } catch (_) {
    return false;
  }
}

/// The new app itself finishes the job: it waits for this one to close,
/// copies its files over the old ones and starts the old place again.
/// [quietly]: this one is being closed, so it stays closed.
/// (A batch script stalled on some PCs, and Dart handles any path.)
Future<void> handOver(String stage, int build, {bool quietly = false}) async {
  final name = _programName();
  final staged = '$stage$_sep$name';
  File(windowsUpdateLog).writeAsStringSync('Updating to $build\r\n');
  final args = ['--finish-update', '$pid', stage, File(Platform.resolvedExecutable).parent.path, name, if (quietly) 'quietly'];
  if (quietly || appFolderIsOurs()) {
    await Process.start(staged, args, mode: ProcessStartMode.detached, workingDirectory: stage);
    return;
  }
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

/// Downloads the update and starts installing it. Returns a message to show,
/// or null when the installer (Android) or the restart (computers) took over.
Future<String?> installUpdate(Session s, AppUpdate u, void Function(double) progress, {void Function(bool)? lost}) async {
  if (Platform.isAndroid) {
    final apk = await fetchUpdate(s, u, progress: progress, lost: lost);
    final r = await _channel.invokeMethod<String>('install', {'path': apk.path});
    if (r == 'permission') {
      return tr('Android needs to allow Lunarwave to install apps. Turn it on in the page that opened '
          '(on a TV: Settings > Apps > Security & restrictions > Unknown sources > Lunarwave), then choose Update again.');
    }
    return null;
  }
  if (Platform.isWindows) {
    final zip = await fetchUpdate(s, u, progress: progress, lost: lost);
    try {
      // Unpacked here, while the app still runs, so the rest is only copying.
      await handOver(await unpackUpdate(zip, u), u.build);
    } on UpdateRefused catch (e) {
      return e.text;
    }
    exit(0);
  }
  if (_fromDeb) {
    final deb = await fetchUpdate(s, u, progress: progress, lost: lost);
    final m = await _installDeb(deb, u);
    if (m != null) return m;
    await clearUpdates();
    // The new files are in place already: this one still runs on the old ones.
    await Process.start('$_debHome/palantiri', const [], mode: ProcessStartMode.detached);
    exit(0);
  }
  return tr('Updates aren’t available on this device.');
}

/// Ubuntu: the system asks for the password and installs [deb]
/// (linux/deb/install-update). Null when it is done.
Future<String?> _installDeb(File deb, AppUpdate u) async {
  final (path, build, signature) = (deb.path, u.build, u.signature);
  // Before anyone is asked for a password. (Checked again before installing.)
  if (!await Isolate.run(() => isOurs(File(path), build, signature, system: 'linux'))) {
    await clearUpdates();
    return tr(_notSigned);
  }
  final ProcessResult r;
  try {
    r = await Process.run('pkexec', ['$_debHome/install-update', path, '$build', signature!]);
  } on ProcessException catch (e) {
    return tr('The update couldn’t be installed. {0}', [e.message]);
  }
  return debMessage(r.exitCode, '${r.stderr}');
}

/// What to say after installing on Ubuntu, null when it went well.
String? debMessage(int code, String errors) => switch (code) {
      0 => null,
      // pkexec: the password window was closed, or the password wasn't right.
      126 || 127 => tr('The update needs your password to be installed. Choose Update to try again.'),
      _ => tr('The update couldn’t be installed. {0}', [_end(errors)]),
    };

String _end(String text) {
  final lines = text.trim().split('\n').where((l) => l.trim().isNotEmpty).toList();
  return lines.skip(lines.length > 4 ? lines.length - 4 : 0).join('\n');
}

const _notSigned = 'This update isn’t signed by Lunarwave, so it wasn’t installed. Nothing was changed. '
    'Try again later, and tell the Admin if it keeps happening.';

/// lunarwave.exe in [folder], if it is there. palantiri.exe, the same program
/// under its old name, stays beside it for old shortcuts and updates.
String? _newName(String folder) {
  final f = File('$folder${_sep}lunarwave.exe');
  return f.existsSync() ? f.path : null;
}

/// Run by the NEW app from the download folder: wait for the old app to
/// close, put every file in the old folder, start the old folder's app.
/// Quietly (the person closed the app): it isn't started again, unless they
/// opened it meanwhile, and if the app is still open it waits for next time.
Future<void> finishWindowsUpdate(List<String> args, {Duration pause = const Duration(seconds: 1)}) async {
  final log = File(windowsUpdateLog);
  void say(String line) {
    try {
      log.writeAsStringSync('$line\r\n', mode: FileMode.append, flush: true);
    } catch (_) {}
  }

  final stage = args[2], home = args[3], name = args[4];
  final quietly = args.length > 5 && args[5] == 'quietly';
  say('Copying $stage -> $home');
  // Held while this goes on: an app that starts now steps aside (startsLater).
  final busy = File(_temp('busy'));
  RandomAccessFile? held;
  try {
    held = await busy.open(mode: FileMode.write);
    await held.lock(FileLock.exclusive);
  } catch (e) {
    say('No lock: $e');
  }

  final files = [
    for (final f in Directory(stage).listSync(recursive: true).whereType<File>())
      (from: f, to: File('$home${f.path.substring(stage.length)}')),
  ];
  Object? last;
  var open = true;
  // The old app may need a moment to let go of its files.
  for (var attempt = 0; attempt < (quietly ? 30 : 120); attempt++) {
    try {
      // Nothing is touched before all of them are free, and the new files are
      // all there before the first one is swapped: never half a version.
      for (final f in files) {
        if (f.to.existsSync()) f.to.openSync(mode: FileMode.append).closeSync();
      }
      open = false;
      for (final f in files) {
        f.to.parent.createSync(recursive: true);
        f.from.copySync('${f.to.path}.new');
      }
      for (final f in files) {
        final fresh = File('${f.to.path}.new');
        if (fresh.existsSync()) fresh.renameSync(f.to.path);
      }
      last = null;
      break;
    } catch (e) {
      last = e;
      await Future<void>.delayed(pause);
    }
  }
  if (last == null) {
    say('DONE (${files.length} files)');
  } else {
    for (final f in files) {
      try {
        final fresh = File('${f.to.path}.new');
        if (fresh.existsSync()) fresh.deleteSync();
      } catch (_) {}
    }
    say(quietly && open ? 'LATER, the app is open: $last' : 'FAILED: $last');
  }
  try {
    await held?.close();
    if (busy.existsSync()) busy.deleteSync();
  } catch (_) {}
  if (quietly) {
    // (An app that just started may be on its way to ask for this.)
    await Future<void>.delayed(const Duration(milliseconds: 400));
    final wanted = File(_temp('reopen'));
    if (!wanted.existsSync()) return;
    try {
      wanted.deleteSync();
    } catch (_) {}
  }
  try {
    await Process.start(_newName(home) ?? '$home$_sep$name', const [], mode: ProcessStartMode.detached, workingDirectory: home);
  } catch (e) {
    say('FAILED to start: $e');
  }
}

/// Windows, at the very start: is an update being put in place right now?
/// Then this app closes at once, and the update starts it when it is done.
Future<bool> startsLater() async {
  final busy = File(_temp('busy'));
  if (!busy.existsSync()) return false;
  final wanted = File(_temp('reopen'));
  try {
    wanted.writeAsStringSync('');
    final f = await busy.open(mode: FileMode.append);
    try {
      await f.lock(FileLock.exclusive);
    } on FileSystemException {
      return true;
    } finally {
      await f.close();
    }
    // Left behind by one that never finished.
    wanted.deleteSync();
    busy.deleteSync();
  } catch (_) {}
  return false;
}

bool _offered = false;

/// Once per start: if the server has a newer app, get it ready to install
/// itself, or ask when it can't.
Future<void> offerUpdateOnce(BuildContext context, Session s) async {
  if (_offered || !updatesSupported) return;
  _offered = true;
  final u = await SelfUpdate.look(s);
  if (u == null || !context.mounted) return;
  // It may have taken a while to download: not over a film or another page.
  if (ModalRoute.of(context)?.isCurrent == false) return;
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
      // The message is in plain words; the Admin's list has the real reason.
      Problems.note('update to ${widget.update.build}', '$e');
      if (mounted) {
        setState(() {
          _progress = null;
          _message = e is FileSystemException
              ? tr('The update couldn’t be put in place. {0}', [plain(e)])
              : tr('The update didn’t download. {0}\nChoose Update to carry on from where it stopped.', [plain(e)]);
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
