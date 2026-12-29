import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/scheduler.dart';
import 'package:material_ui/material_ui.dart';

import '../device.dart';
import '../session.dart';
import 'screen_scale.dart';
import 'theme.dart';

/// The night sky behind every page. A kids profile gets soft colour in the
/// corners; in December (unless turned off in Settings) snow drifts down
/// behind everything.
class Backdrop extends StatelessWidget {
  final Widget child;
  const Backdrop({required this.child, super.key});

  @override
  Widget build(BuildContext context) {
    final s = SessionScope.maybeOf(context);
    final kid = s?.isKid ?? false;
    final snow = (s?.seasonal ?? false) && DateTime.now().month == 12 && !Device.lite;
    return DecoratedBox(
      decoration: FadeBox(
        color: Pal.black,
        gradient: kid
            ? const SoftGlow(center: Alignment(-0.9, -1), radius: 1.3, colors: [Color(0x332F7DD9), Color(0x0008090D)])
            : null,
      ),
      child: DecoratedBox(
        decoration: FadeBox(
          gradient: kid ? const SoftGlow(center: Alignment(1, 1), radius: 1.2, colors: [Color(0x33FF8A3C), Color(0x0008090D)]) : null,
        ),
        child: snow ? Stack(fit: StackFit.passthrough, children: [const Positioned.fill(child: Snow()), child]) : child,
      ),
    );
  }
}

/// For what always moves a little on a TV (snow, the logo): 15 times a second
/// instead of 60. Every tick makes the TV draw its whole screen again, and at
/// 60 it was never at rest and had nothing left when the remote moved.
class CalmClock {
  late final Timer _timer;
  final _watch = Stopwatch()..start();

  CalmClock(BuildContext context, void Function(Duration) tick) {
    // Not under another page, like Flutter's own tickers.
    final shown = TickerMode.getValuesNotifier(context);
    _timer = Timer.periodic(const Duration(milliseconds: 66), (_) {
      shown.value.enabled ? _watch.start() : _watch.stop();
      if (shown.value.enabled) tick(_watch.elapsed);
    });
  }

  void stop() => _timer.cancel();
}

/// Slow, sparse snow (behind the page, never over it).
class Snow extends StatefulWidget {
  const Snow({super.key});

  @override
  State<Snow> createState() => _SnowState();
}

class _SnowState extends State<Snow> with SingleTickerProviderStateMixin {
  Ticker? _ticker;
  CalmClock? _calm;
  final _t = ValueNotifier<double>(0);
  static final _flakes = List.generate(70, (i) {
    final r = math.Random(i * 7919);
    return (r.nextDouble(), r.nextDouble(), 0.6 + r.nextDouble() * 1.8, 0.012 + r.nextDouble() * 0.025, r.nextDouble() * 6.28);
  });

  @override
  void initState() {
    super.initState();
    void at(Duration d) => _t.value = d.inMilliseconds / 1000;
    if (Device.isTv) {
      _calm = CalmClock(context, at);
    } else {
      _ticker = createTicker(at)..start();
    }
  }

  @override
  void dispose() {
    _ticker?.dispose();
    _calm?.stop();
    _t.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => IgnorePointer(
        child: RepaintBoundary(child: CustomPaint(painter: _SnowPainter(_t, _flakes))),
      );
}

class _SnowPainter extends CustomPainter {
  final ValueNotifier<double> t;
  final List<(double, double, double, double, double)> flakes;
  _SnowPainter(this.t, this.flakes) : super(repaint: t);

  @override
  void paint(Canvas canvas, Size size) {
    final p = Paint()..color = const Color(0x55FFFFFF);
    for (final (x, y, r, speed, phase) in flakes) {
      final fy = (y + t.value * speed) % 1.0;
      final fx = x + math.sin(t.value * 0.4 + phase) * 0.015;
      canvas.drawCircle(Offset(fx * size.width, fy * size.height), r, p);
    }
  }

  @override
  bool shouldRepaint(_SnowPainter old) => false;
}
