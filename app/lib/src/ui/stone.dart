import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/scheduler.dart';
import 'package:material_ui/material_ui.dart';

import '../device.dart';

/// The floating palantír: dark smoky glass with an ember drifting inside,
/// drawn live by shaders/palantir.frag. It stands still above its shadow; only
/// the smoke and light inside move.
class PalantirStone extends StatefulWidget {
  final double size;
  final bool float;
  /// Shadow below and glow around the stone (off for the bare orb, e.g. icons).
  final bool ground;
  const PalantirStone({this.size = 200, this.float = false, this.ground = true, super.key});

  @override
  State<PalantirStone> createState() => _PalantirStoneState();
}

class _PalantirStoneState extends State<PalantirStone> with SingleTickerProviderStateMixin {
  static Future<ui.FragmentProgram?>? _program;
  ui.FragmentShader? _shader;
  late final Ticker _ticker;
  final ValueNotifier<double> _time = ValueNotifier(0);

  @override
  void initState() {
    super.initState();
    _program ??= ui.FragmentProgram.fromAsset('shaders/palantir.frag')
        .then<ui.FragmentProgram?>((p) => p)
        .catchError((Object _) => null);
    _program!.then((p) {
      if (mounted && p != null) setState(() => _shader = p.fragmentShader());
    });
    // Start mid-swirl, like the icon (t = 15).
    // The lite build draws it once and keeps it still.
    _time.value = 15;
    _ticker = createTicker((d) => _time.value = 15 + d.inMicroseconds / 1e6);
    if (!Device.lite) _ticker.start();
  }

  @override
  void dispose() {
    _ticker.dispose();
    _shader?.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final s = widget.size;
    return RepaintBoundary(
      child: SizedBox(
        width: s,
        height: s * 1.2,
        child: ValueListenableBuilder<double>(
          valueListenable: _time,
          builder: (context, t, _) {
            final bob = widget.float ? math.sin(t * 2 * math.pi / 6) : 0.0;
            // (float is off everywhere: Dennis wants the stone still.)
            return Stack(
              alignment: Alignment.topCenter,
              children: [
                // soft shadow on the "ground", smaller when the stone rises
                if (widget.ground) Positioned(
                  bottom: 0,
                  child: Container(
                    width: s * (0.62 - 0.05 * bob),
                    height: s * 0.09,
                    decoration: BoxDecoration(
                      borderRadius: BorderRadius.all(Radius.elliptical(s, s * 0.09)),
                      gradient: RadialGradient(
                        colors: [Colors.black.withValues(alpha: 0.75 - 0.15 * bob), Colors.transparent],
                      ),
                    ),
                  ),
                ),
                Positioned(
                  top: s * 0.04 - bob * s * 0.035,
                  child: Container(
                    width: s,
                    height: s,
                    decoration: BoxDecoration(
                      shape: BoxShape.circle,
                      boxShadow: !widget.ground || Device.lite ? null : [
                        BoxShadow(color: const Color(0xFFF25C0F).withValues(alpha: 0.10), blurRadius: s * 0.5),
                        BoxShadow(color: const Color(0xFF7D8BB0).withValues(alpha: 0.10), blurRadius: s * 0.25),
                      ],
                    ),
                    child: CustomPaint(painter: _OrbPainter(_shader, t)),
                  ),
                ),
              ],
            );
          },
        ),
      ),
    );
  }
}

class _OrbPainter extends CustomPainter {
  final ui.FragmentShader? shader;
  final double t;
  _OrbPainter(this.shader, this.t);

  @override
  void paint(Canvas canvas, Size size) {
    final c = size.center(Offset.zero);
    final r = size.width / 2;
    final s = shader;
    if (s == null) {
      canvas.drawCircle(
        c,
        r,
        Paint()
          ..shader = const RadialGradient(
            center: Alignment(-0.2, 0.2),
            colors: [Color(0xFF3A1A0A), Color(0xFF15131A), Color(0xFF050507)],
            stops: [0, 0.45, 1],
          ).createShader(Rect.fromCircle(center: c, radius: r)),
      );
      return;
    }
    s
      ..setFloat(0, c.dx)
      ..setFloat(1, c.dy)
      ..setFloat(2, r)
      ..setFloat(3, t)
      ..setFloat(4, 0.95)
      ..setFloat(5, 0.36)
      ..setFloat(6, 0.06)
      ..setFloat(7, 0);
    canvas.drawRect(Rect.fromCircle(center: c, radius: r + 1), Paint()..shader = s);
  }

  @override
  bool shouldRepaint(_OrbPainter old) => old.t != t || old.shader != shader;
}

/// Deep black with faint drifting light, behind every page.
class Backdrop extends StatelessWidget {
  final Widget child;
  const Backdrop({required this.child, super.key});

  @override
  Widget build(BuildContext context) => DecoratedBox(
        decoration: const BoxDecoration(color: Color(0xFF060607)),
        child: child,
      );
}
