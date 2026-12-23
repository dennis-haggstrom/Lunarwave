import 'dart:async';
import 'dart:ui' as ui;

import 'package:material_ui/material_ui.dart';

import '../rust/api/palantiri.dart';
import '../session.dart';

/// The timeline pictures of one film or episode. The server makes them in
/// the background; if they aren't there yet it is asked again now and then.
class Trickplay extends ChangeNotifier {
  final Session session;
  final MediaKind kind;
  final int id;
  ThumbsInfo? info;
  final Map<int, ui.Image> _sheets = {};
  final Set<int> _loading = {};
  Timer? _retry;
  int _tries = 0;
  bool _disposed = false;

  Trickplay(this.session, this.kind, this.id) {
    _load();
  }

  Future<void> _load() async {
    try {
      final t = await session.thumbs(kind, id);
      if (_disposed) return;
      if (t.ready && t.sheetUrls.isNotEmpty) {
        info = t;
        notifyListeners();
        // The first sheet right away, so the first drag has pictures.
        _sheet(0);
        return;
      }
    } catch (_) {}
    if (_disposed || ++_tries > 20) return;
    _retry = Timer(Duration(seconds: _tries < 4 ? 20 : 60), _load);
  }

  void _sheet(int n) {
    final i = info;
    if (i == null || n >= i.sheetUrls.length || _sheets.containsKey(n) || !_loading.add(n)) return;
    final stream = NetworkImage(i.sheetUrls[n]).resolve(ImageConfiguration.empty);
    late final ImageStreamListener l;
    l = ImageStreamListener((img, _) {
      stream.removeListener(l);
      if (_disposed) return;
      _sheets[n] = img.image;
      notifyListeners();
    }, onError: (_, _) {
      stream.removeListener(l);
      _loading.remove(n);
    });
    stream.addListener(l);
  }

  /// The picture nearest to `secs`: the sheet and the part of it, or null
  /// while it loads.
  (ui.Image, Rect)? at(double secs) {
    final i = info;
    if (i == null || i.count == 0) return null;
    final idx = (secs / i.interval).round().clamp(0, i.count - 1);
    final perSheet = (i.cols * i.rows).toInt();
    final n = idx ~/ perSheet;
    final img = _sheets[n];
    // Load the next sheet ahead of the person.
    _sheet(n + 1);
    if (img == null) {
      _sheet(n);
      return null;
    }
    final k = idx % perSheet;
    final w = i.width.toDouble(), h = i.height.toDouble();
    return (img, Rect.fromLTWH((k % i.cols) * w, (k ~/ i.cols) * h, w, h));
  }

  double get aspect {
    final i = info;
    return i == null || i.height == 0 ? 16 / 9 : i.width / i.height;
  }

  @override
  void dispose() {
    _disposed = true;
    _retry?.cancel();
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
    canvas.drawImageRect(image, src, Offset.zero & size, Paint()..filterQuality = FilterQuality.medium);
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
        final hit = t?.at(secs);
        return hit == null
            ? const ColoredBox(color: Color(0xFF1A1B20), child: SizedBox.expand())
            : CustomPaint(painter: _SheetPainter(hit.$1, hit.$2), child: const SizedBox.expand());
      },
    );
  }
}
