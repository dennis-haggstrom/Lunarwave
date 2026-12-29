import 'dart:async';
import 'dart:io';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:material_ui/material_ui.dart';

import '../rust/api/palantiri.dart';
import '../session.dart';

/// The timeline pictures of one film or episode. The server makes them in
/// the background; if they aren't there yet it is asked again now and then.
///
/// They come as sheets of a hundred. A whole sheet takes 23 MB of memory once
/// it is opened, and a long film has 16 of them: held all together, beside a
/// 4K film, they could fill a TV's memory until the whole TV stood still. So
/// every sheet is opened small ([_small], 1.4 MB each) and only the one looked
/// at in full, one at a time. Chapters keep only their own little picture.
class Trickplay extends ChangeNotifier {
  final Future<ThumbsInfo> Function() _ask;
  final Future<Uint8List> Function(String url) _fetch;

  /// Fetch all of them once the film has started, so the first press has a
  /// picture (TVs and computers; phones may be on a mobile connection).
  final bool ahead;

  ThumbsInfo? info;
  final Map<int, Uint8List> _files = {};
  final Map<int, ui.Image> _small = {};
  final Map<int, ui.Image> _cuts = {};
  (int, ui.Image)? _full;

  /// What is waited for: small sheets, the one full sheet, chapter pictures.
  final List<int> _wantSmall = [];
  int? _wantFull;
  final Set<int> _wantCuts = {};
  final Map<int, int> _failed = {};
  Timer? _retry, _rest;
  int? _restsAt;
  int _tries = 0;
  bool _busy = false, _disposed = false;

  Trickplay(Session session, MediaKind kind, int id, {bool ahead = false})
      : this.from(() => session.thumbs(kind, id), _get, ahead: ahead);

  @visibleForTesting
  Trickplay.from(this._ask, this._fetch, {this.ahead = false}) {
    _load();
  }

  static Future<Uint8List> _get(String url) async {
    final c = HttpClient()..connectionTimeout = const Duration(seconds: 6);
    try {
      final res = await (await c.getUrl(Uri.parse(url))).close().timeout(const Duration(seconds: 15));
      if (res.statusCode != 200) throw HttpException('${res.statusCode}');
      final b = BytesBuilder(copy: false);
      await res.forEach(b.add).timeout(const Duration(seconds: 30));
      return b.takeBytes();
    } finally {
      c.close(force: true);
    }
  }

  Future<void> _load() async {
    try {
      final t = await _ask();
      if (_disposed) return;
      if (t.ready && t.sheetUrls.isNotEmpty) {
        info = t;
        notifyListeners();
        if (ahead) {
          _retry = Timer(const Duration(seconds: 1), () {
            for (var n = 0; n < t.sheetUrls.length; n++) {
              _askSmall(n, last: true);
            }
          });
        } else {
          _askSmall(0);
        }
        return;
      }
    } catch (_) {}
    if (_disposed || ++_tries > 20) return;
    _retry = Timer(Duration(seconds: _tries < 6 ? 10 : 60), _load);
  }

  /// The bytes of pictures held open now.
  @visibleForTesting
  int get held => [..._small.values, ..._cuts.values, ?_full?.$2].fold(0, (n, i) => n + i.width * i.height * 4);

  void _askSmall(int n, {bool last = false}) {
    final i = info;
    if (i == null || n >= i.sheetUrls.length || _small.containsKey(n) || (_failed[n] ?? 0) >= 3) return;
    // What somebody looks at now goes before what is fetched ahead.
    if (last) {
      if (!_wantSmall.contains(n)) _wantSmall.add(n);
    } else {
      _wantSmall
        ..remove(n)
        ..insert(0, n);
    }
    _work();
  }

  /// One picture is fetched or opened at a time, never several big ones.
  Future<void> _work() async {
    if (_busy) return;
    _busy = true;
    try {
      while (!_disposed) {
        final cut = _wantCuts.firstOrNull;
        final per = info!.cols * info!.rows;
        final int n;
        final bool full;
        if (_wantSmall.isNotEmpty) {
          n = _wantSmall.removeAt(0);
          full = false;
          if (_small.containsKey(n)) continue;
        } else if (_wantFull != null) {
          n = _wantFull!;
          full = true;
          _wantFull = null;
          if (_full?.$1 == n) continue;
        } else if (cut != null) {
          n = cut ~/ per;
          full = true;
        } else {
          break;
        }
        try {
          final file = _files[n] ??= await _fetch(info!.sheetUrls[n]);
          if (_disposed) break;
          // The full one before goes first, so there is never more than one.
          // A moment between them, or the TV hasn't given the memory back yet:
          // pausing asks for the chapters of eight sheets in one go.
          if (full && _full != null && _full!.$1 != n) {
            _dropFull();
            await Future<void>.delayed(const Duration(milliseconds: 120));
            if (_disposed) break;
          }
          final img = full && _full?.$1 == n ? _full!.$2 : await _open(file, full ? 1 : 4);
          if (_disposed) {
            img.dispose();
            break;
          }
          if (full) {
            _full = (n, img);
            await _cut(n, img);
          } else {
            _small[n] = img;
          }
        } catch (_) {
          _failed[n] = (_failed[n] ?? 0) + 1;
          _wantCuts.removeWhere((k) => k ~/ per == n);
        }
        if (_disposed) break;
        notifyListeners();
      }
    } finally {
      _busy = false;
      if (_disposed) _letGo();
    }
  }

  static Future<ui.Image> _open(Uint8List file, int part) async {
    final codec = await ui.instantiateImageCodecWithSize(await ui.ImmutableBuffer.fromUint8List(file),
        getTargetSize: part == 1 ? null : (w, h) => ui.TargetImageSize(width: w ~/ part, height: h ~/ part));
    try {
      return (await codec.getNextFrame()).image;
    } finally {
      codec.dispose();
    }
  }

  /// The chapter pictures asked for from this sheet.
  Future<void> _cut(int n, ui.Image sheet) async {
    final per = info!.cols * info!.rows;
    for (final k in _wantCuts.where((k) => k ~/ per == n).toList()) {
      final from = _part(sheet, k % per);
      final r = ui.PictureRecorder();
      final w = from.width.round(), h = from.height.round();
      Canvas(r).drawImageRect(sheet, from, Rect.fromLTWH(0, 0, w.toDouble(), h.toDouble()), Paint());
      final p = r.endRecording();
      final img = await p.toImage(w, h);
      p.dispose();
      _wantCuts.remove(k);
      if (_disposed) {
        img.dispose();
        return;
      }
      _cuts[k] = img;
    }
  }

  void _dropFull() {
    final old = _full?.$2;
    _full = null;
    if (old == null) return;
    // What shows it now is drawn anew with the small one first.
    notifyListeners();
    WidgetsBinding.instance
      ..addPostFrameCallback((_) => old.dispose())
      ..ensureVisualUpdate();
  }

  Rect _part(ui.Image sheet, int k) {
    final i = info!;
    final w = sheet.width / i.cols, h = sheet.height / i.rows;
    return Rect.fromLTWH((k % i.cols) * w, (k ~/ i.cols) * h, w, h);
  }

  int? _index(double secs) {
    final i = info;
    return i == null || i.count == 0 ? null : (secs / i.interval).round().clamp(0, i.count - 1);
  }

  /// The picture nearest to `secs`: the sheet and the part of it, or null
  /// while it loads. A small one at first; the sharp one follows when the
  /// place on the bar rests a moment.
  (ui.Image, Rect)? at(double secs) {
    final idx = _index(secs);
    if (idx == null) return null;
    final per = info!.cols * info!.rows;
    final n = idx ~/ per;
    if (_full?.$1 == n) return (_full!.$2, _part(_full!.$2, idx % per));
    // (Asked again for the same place as the page is drawn anew: it rests.)
    if ((_failed[n] ?? 0) < 3 && _restsAt != idx) {
      _restsAt = idx;
      _rest?.cancel();
      _rest = Timer(const Duration(milliseconds: 250), () {
        _restsAt = null;
        _wantFull = n;
        _work();
      });
    }
    final small = _small[n];
    if (small == null) {
      _askSmall(n);
      return null;
    }
    if (!ahead) _askSmall(n + 1, last: true);
    return (small, _part(small, idx % per));
  }

  /// The picture of a chapter, which stays.
  (ui.Image, Rect)? chapter(double secs) {
    final idx = _index(secs);
    if (idx == null) return null;
    final cut = _cuts[idx];
    if (cut != null) return (cut, Offset.zero & Size(cut.width.toDouble(), cut.height.toDouble()));
    final per = info!.cols * info!.rows;
    final n = idx ~/ per;
    if ((_failed[n] ?? 0) < 3 && _wantCuts.add(idx)) _work();
    final small = _small[n];
    if (small == null) {
      _askSmall(n);
      return null;
    }
    return (small, _part(small, idx % per));
  }

  double get aspect {
    final i = info;
    return i == null || i.height == 0 ? 16 / 9 : i.width / i.height;
  }

  void _letGo() {
    final all = [..._small.values, ..._cuts.values, ?_full?.$2];
    _small.clear();
    _cuts.clear();
    _files.clear();
    _full = null;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      for (final i in all) {
        i.dispose();
      }
    });
  }

  @override
  void dispose() {
    _disposed = true;
    _retry?.cancel();
    _rest?.cancel();
    if (!_busy) _letGo();
    super.dispose();
  }
}

/// The picture at `secs` with the time under it, for above a seek bar.
class TrickFrame extends StatelessWidget {
  final Trickplay? trick;
  final double secs;
  final String label;
  final double width;
  const TrickFrame({required this.trick, required this.secs, required this.label, this.width = 200, super.key});

  @override
  Widget build(BuildContext context) {
    final t = trick;
    return ListenableBuilder(
      listenable: t ?? const AlwaysStoppedAnimation(0),
      builder: (context, _) {
        final hit = t?.at(secs);
        return Column(mainAxisSize: MainAxisSize.min, children: [
          if (hit != null)
            Container(
              width: width,
              height: width / t!.aspect,
              decoration: BoxDecoration(
                borderRadius: BorderRadius.circular(10),
                border: Border.all(color: const Color(0xCCFFFFFF), width: 1.5),
                boxShadow: const [BoxShadow(color: Color(0x99000000), blurRadius: 16)],
              ),
              child: ClipRRect(
                borderRadius: BorderRadius.circular(9),
                child: CustomPaint(painter: _SheetPainter(hit.$1, hit.$2)),
              ),
            ),
          const SizedBox(height: 6),
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
            decoration: BoxDecoration(color: const Color(0xCC000000), borderRadius: BorderRadius.circular(20)),
            child: Text(label,
                style: const TextStyle(color: Colors.white, fontSize: 14, fontWeight: FontWeight.w600, fontFeatures: [ui.FontFeature.tabularFigures()])),
          ),
        ]);
      },
    );
  }
}

class _SheetPainter extends CustomPainter {
  final ui.Image image;
  final Rect src;
  _SheetPainter(this.image, this.src);

  @override
  void paint(Canvas canvas, Size size) {
    canvas.drawImageRect(image, src, Offset.zero & size, Paint()..filterQuality = FilterQuality.low);
  }

  @override
  bool shouldRepaint(_SheetPainter old) => old.image != image || old.src != src;
}

/// Only the picture at `secs`, filling its box (a dark box while it loads),
/// e.g. a chapter card on the TV's pause screen.
class TrickThumb extends StatelessWidget {
  final Trickplay? trick;
  final double secs;
  const TrickThumb({required this.trick, required this.secs, super.key});

  @override
  Widget build(BuildContext context) {
    final t = trick;
    return ListenableBuilder(
      listenable: t ?? const AlwaysStoppedAnimation(0),
      builder: (context, _) {
        final hit = t?.chapter(secs);
        return hit == null
            ? const ColoredBox(color: Color(0xFF1A1B20), child: SizedBox.expand())
            : CustomPaint(painter: _SheetPainter(hit.$1, hit.$2), child: const SizedBox.expand());
      },
    );
  }
}
