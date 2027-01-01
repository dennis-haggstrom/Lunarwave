// TEMPORARY: tries the HDR window on a Windows computer without HDR.
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:media_kit/media_kit.dart' show MediaKit;
import 'package:palantiri/src/device.dart';
import 'package:palantiri/src/hdr_out.dart';
import 'package:palantiri/src/rust/api/palantiri.dart';
import 'package:palantiri/src/rust/frb_generated.dart';
import 'package:palantiri/src/session.dart';
import 'package:palantiri/src/ui/player.dart';
import 'package:palantiri/src/ui/screen_scale.dart';
import 'package:palantiri/src/ui/theme.dart';
import 'package:shared_preferences/shared_preferences.dart';

final nav = GlobalKey<NavigatorState>();
final out = File(Platform.environment['TRY_LOG']!);
void say(String s) => out.writeAsStringSync('${DateTime.now().toIso8601String()} $s\n', mode: FileMode.append, flush: true);

Future<HttpServer> serve(String dir) async {
  final s = await HttpServer.bind('127.0.0.1', 8499);
  s.listen((r) async {
    final m = RegExp(r'^/api/movies/(\d)/(stream|video|keyframes)').firstMatch(r.uri.path);
    final res = r.response;
    final hdr = m?.group(1) == '1';
    if (m?.group(2) == 'video') {
      res.headers.contentType = ContentType.json;
      res.write(jsonEncode({'codec': hdr ? 'hevc' : 'h264', 'width': 1280, 'height': 720, 'hdr': hdr}));
    } else if (m?.group(2) == 'stream') {
      final f = File('$dir/${hdr ? 'hdr' : 'sdr'}.mkv');
      final len = f.lengthSync();
      final g = RegExp(r'bytes=(\d+)-(\d*)').firstMatch(r.headers.value('range') ?? '');
      final a = g == null ? 0 : int.parse(g.group(1)!);
      final b = g == null || g.group(2)!.isEmpty ? len - 1 : int.parse(g.group(2)!);
      res.statusCode = g == null ? 200 : 206;
      res.headers.set('accept-ranges', 'bytes');
      if (g != null) res.headers.set('content-range', 'bytes $a-$b/$len');
      res.contentLength = b - a + 1;
      await res.addStream(f.openRead(a, b + 1)).catchError((_) {});
    } else {
      res.statusCode = 404;
      res.write('{}');
    }
    await res.close().catchError((_) {});
  });
  return s;
}

bool has<T>() {
  var found = false;
  void walk(Element e) {
    if (e.widget is T) found = true;
    if (!found) e.visitChildren(walk);
  }
  WidgetsBinding.instance.rootElement!.visitChildren(walk);
  return found;
}

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  FlutterError.onError = (d) => say('ERROR ${d.exceptionAsString()}');
  MediaKit.ensureInitialized();
  await RustLib.init();
  await Device.get();
  await serve(Platform.environment['TRY_CLIPS']!);
  // ignore: invalid_use_of_visible_for_testing_member
  SharedPreferences.setMockInitialValues({
    'server': 'http://127.0.0.1:8499',
    'token': 't',
    'user': jsonEncode({'id': 1, 'name': 'T', 'admin': false, 'films': true, 'shows': true, 'livetv': false, 'sub': 'en'}),
  });
  final session = await Session.restore();
  runApp(SessionScope(
    session: session,
    child: MaterialApp(
      theme: lunarwaveTheme(),
      navigatorKey: nav,
      builder: (_, c) => ScreenScale(child: c!),
      home: const Scaffold(backgroundColor: Color(0xFF804000), body: Center(child: Text('the page before'))),
    ),
  ));
  Future<void> wait(int s) => Future<void>.delayed(Duration(seconds: s));
  Playable film(int id) => Playable(kind: MediaKind.movie, id: id, title: id == 1 ? 'HDR film' : 'Plain film', group: 'm$id');
  Future<void> play(int id, {bool ahead = false}) async {
    if (ahead) {
      say('load film$id');
      await WarmPlayer.load(session, film(id)).timeout(const Duration(seconds: 15), onTimeout: () => say('LOAD HANGS'));
      say('loaded');
      await wait(3);
    }
    say('SHOW film$id${ahead ? ' loaded-ahead' : ''}');
    nav.currentState!.push(MaterialPageRoute<void>(builder: (_) => PlayerPage(item: film(id), resume: false)));
    await wait(9);
    say('SNAP film$id-${ahead ? 'ahead' : 'plain'} window=${has<HdrPicture>()} broken=${HdrOut.broken}');
    await wait(4);
    nav.currentState!.pop();
    await wait(3);
    say('SNAP back window=${has<HdrPicture>()}');
    await wait(3);
  }
  Timer.periodic(const Duration(seconds: 2), (_) => say('tick'));
  await wait(2);
  await play(2, ahead: true);
  say('screen ${await HdrOut.screen()}');
  await play(1);
  await play(2);
  await play(1, ahead: true);
  await play(2, ahead: true);
  // Away at once, while the window is still being made.
  nav.currentState!.push(MaterialPageRoute<void>(builder: (_) => PlayerPage(item: film(1), resume: false)));
  await wait(0);
  await Future<void>.delayed(const Duration(milliseconds: 350));
  nav.currentState!.pop();
  await wait(4);
  say('SNAP after-quick-leave window=${has<HdrPicture>()} broken=${HdrOut.broken}');
  await wait(2);
  say('DONE');
  exit(0);
}
