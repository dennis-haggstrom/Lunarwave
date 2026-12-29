import 'dart:async';
import 'dart:math' as math;
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:cached_network_image/cached_network_image.dart';
import 'package:flutter/scheduler.dart';
import 'package:material_ui/material_ui.dart';

import '../device.dart';
import '../words.dart';
import 'backdrop.dart' show CalmClock;
import 'screen_scale.dart';
import 'theme.dart';
import 'widgets.dart' show sized;

/// The Lunarwave look: the five rays that always wave, the moon that shows
/// how much is watched, the moonlit sea and the line that waves while a film
/// plays.

/// The logo's own drawing measures (it sits in a 512 square).
const _rayW = [112.0, 212.0, 290.0, 212.0, 112.0];
const _rayH = 52.0;
const _logoBox = Rect.fromLTWH(124, 98, 290, 316);

// Some graphics drivers work out colour fades with small numbers that run over
// at 65504, and then jump to the last colour after a few hundred pixels. So
// fades here are measured from 0 to 1 and stretched to their place, and drawn
// as paths (plain boxes and circles measure in pixels whatever we say).

Float64List _place(Offset at, Offset to) => Float64List(16)
  ..[0] = to.dx
  ..[1] = to.dy
  ..[4] = -to.dy
  ..[5] = to.dx
  ..[10] = 1
  ..[12] = at.dx
  ..[13] = at.dy
  ..[15] = 1;

ui.Shader _fade(Offset from, Offset to, List<Color> colors, List<double> stops) =>
    ui.Gradient.linear(Offset.zero, const Offset(1, 0), colors, stops, TileMode.clamp, _place(from, to - from));

/// The logo at [t] seconds: every ray draws in and out, one after another.
/// [period] is one wave; null keeps the rays at full length.
void paintRays(Canvas canvas, Rect into, {double t = 0, double? period, Color? color}) {
  final k = math.min(into.width / _logoBox.width, into.height / _logoBox.height);
  canvas.save();
  canvas.translate(into.center.dx - _logoBox.width * k / 2, into.center.dy - _logoBox.height * k / 2);
  canvas.scale(k);
  canvas.translate(-_logoBox.left, -_logoBox.top);
  final p = Paint()..isAntiAlias = true;
  if (color != null) {
    p.color = color;
  } else {
    p.shader = _fade(const Offset(77, 77), const Offset(435, 435), Pal.waveColors, const [0, .5, 1]);
  }
  final rays = Path();
  for (var i = 0; i < 5; i++) {
    final f = period == null ? 1.0 : 1 - .55 * (.5 - .5 * math.cos(2 * math.pi * t / period - i * .8));
    rays.addRRect(RRect.fromRectAndRadius(Rect.fromLTWH(124, 98.0 + i * 66, math.max(_rayH, _rayW[i] * f), _rayH), const Radius.circular(26)));
  }
  canvas.drawPath(rays, p);
  canvas.restore();
}

/// People who asked their device for less movement get none.
bool _calm(BuildContext context) => Device.lite || (MediaQuery.maybeDisableAnimationsOf(context) ?? false);

/// A clock in seconds that only runs while [run] says so.
mixin _Clock<T extends StatefulWidget> on State<T>, SingleTickerProviderStateMixin<T> {
  final time = ValueNotifier<double>(0);
  Ticker? _ticker;
  double _from = 0;

  void runClock(bool on) {
    _ticker ??= createTicker((d) => time.value = _from + d.inMicroseconds / 1e6);
    if (on && !_ticker!.isActive) {
      _from = time.value;
      _ticker!.start();
    } else if (!on && _ticker!.isActive) {
      _ticker!.stop();
    }
  }

  @override
  void dispose() {
    _ticker?.dispose();
    time.dispose();
    super.dispose();
  }
}

/// The logo. It waves all the time, a little faster while something loads.
class WaveLogo extends StatefulWidget {
  final double size;
  final bool loading;
  const WaveLogo({this.size = 40, this.loading = false, super.key});

  @override
  State<WaveLogo> createState() => _WaveLogoState();
}

class _WaveLogoState extends State<WaveLogo> with SingleTickerProviderStateMixin, _Clock {
  CalmClock? _calmly;

  @override
  void dispose() {
    _calmly?.stop();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    // The lite build keeps it still, except where it shows that something loads.
    final still = (MediaQuery.maybeDisableAnimationsOf(context) ?? false) || (Device.lite && !widget.loading);
    // On a TV it is always there, at the top.
    final calmly = Device.isTv && !widget.loading && !still;
    runClock(!still && !calmly);
    if (calmly) {
      _calmly ??= CalmClock(context, (d) => time.value = d.inMicroseconds / 1e6);
    } else {
      _calmly?.stop();
      _calmly = null;
    }
    return Semantics(
      label: widget.loading ? tr('Loading') : 'Lunarwave',
      child: RepaintBoundary(
        child: CustomPaint(
          size: Size(widget.size * _logoBox.width / _logoBox.height, widget.size),
          painter: _LogoPainter(time, still ? null : (widget.loading ? 1.4 : 2)),
        ),
      ),
    );
  }
}

class _LogoPainter extends CustomPainter {
  final ValueNotifier<double> t;
  final double? period;
  _LogoPainter(this.t, this.period) : super(repaint: t);

  @override
  void paint(Canvas canvas, Size size) => paintRays(canvas, Offset.zero & size, t: t.value, period: period);

  @override
  bool shouldRepaint(_LogoPainter old) => old.period != period;
}

/// The logo in the middle of a page that is still loading.
class WaveLoader extends StatelessWidget {
  final double size;
  const WaveLoader({this.size = 64, super.key});

  @override
  Widget build(BuildContext context) => Center(child: WaveLogo(size: size, loading: true));
}

/// How far something has come: a thin ring that closes, with a check mark
/// when it has all been seen.
class SeenRing extends StatelessWidget {
  final double part;
  final double size;
  /// Off where a full ring doesn't mean "watched" (live programmes, dots).
  final bool check;
  const SeenRing(this.part, {this.size = 24, this.check = true, super.key});

  @override
  Widget build(BuildContext context) => Semantics(
        label: !check ? null : part >= 1 ? tr('Watched') : (part > 0 ? tr('{0}% watched', [(part * 100).round()]) : tr('Not watched')),
        child: CustomPaint(size: Size.square(size), painter: _RingPainter(part, check)),
      );
}

/// On a poster: a check mark in the corner when it has been watched, a thin
/// line along the bottom when it has been started. Fills its Stack.
class SeenMark extends StatelessWidget {
  final double part;
  const SeenMark(this.part, {super.key});

  @override
  Widget build(BuildContext context) => part >= 1
      ? Align(
          alignment: Alignment.topRight,
          child: Container(
            margin: const EdgeInsets.all(9),
            padding: const EdgeInsets.all(4),
            decoration: const BoxDecoration(color: Color(0xBF08090D), shape: BoxShape.circle),
            child: Icon(Icons.check_rounded, size: 17, color: Colors.white, semanticLabel: tr('Watched')),
          ),
        )
      : Align(
          alignment: Alignment.bottomCenter,
          child: Semantics(
            label: tr('{0}% watched', [(part * 100).round()]),
            child: Container(
              height: 4,
              margin: const EdgeInsets.fromLTRB(12, 0, 12, 12),
              alignment: Alignment.centerLeft,
              decoration: BoxDecoration(color: const Color(0x66FFFFFF), borderRadius: BorderRadius.circular(4)),
              child: FractionallySizedBox(
                widthFactor: part.clamp(.04, 1),
                child: DecoratedBox(decoration: BoxDecoration(color: Colors.white, borderRadius: BorderRadius.circular(4)), child: const SizedBox.expand()),
              ),
            ),
          ),
        );
}

class _RingPainter extends CustomPainter {
  final double part;
  final bool check;
  const _RingPainter(this.part, this.check);

  @override
  void paint(Canvas canvas, Size size) {
    final d = size.shortestSide, w = math.max(1.6, d * .1), r = d / 2 - w / 2;
    final c = size.center(Offset.zero);
    final p = Paint()
      ..style = PaintingStyle.stroke
      ..strokeWidth = w
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round;
    canvas.drawCircle(c, r, p..color = const Color(0x4DFFFFFF));
    if (part <= 0) return;
    p.color = Colors.white;
    if (part < 1) {
      canvas.drawArc(Rect.fromCircle(center: c, radius: r), -math.pi / 2, math.pi * 2 * math.max(.04, part), false, p);
      return;
    }
    canvas.drawCircle(c, r, p);
    if (!check) return;
    canvas.drawPath(
      Path()
        ..moveTo(c.dx - d * .2, c.dy + d * .01)
        ..lineTo(c.dx - d * .05, c.dy + d * .16)
        ..lineTo(c.dx + d * .21, c.dy - d * .14),
      p,
    );
  }

  @override
  bool shouldRepaint(_RingPainter old) => old.part != part || old.check != check;
}

/// The small moon that is dragged along the player's line.
void paintMoonKnob(Canvas canvas, Offset c, double r) {
  canvas.drawCircle(c, r + 1.5, Paint()..color = const Color(0x40000000));
  canvas.drawCircle(c, r, Paint()..color = Colors.white);
  final spot = Paint()..color = const Color(0xFFCFD5E6);
  canvas.drawCircle(c + Offset(-.29 * r, -.24 * r), .21 * r, spot);
  canvas.drawCircle(c + Offset(.29 * r, .29 * r), .14 * r, spot);
  canvas.drawCircle(c + Offset(.24 * r, -.41 * r), .11 * r, spot);
}

/// The line under a film: the part already seen is a wave that moves while
/// it plays and goes flat when it is paused.
class WaveLine extends StatefulWidget {
  /// How far, 0–1.
  final double value;
  /// Playing and in view: only then does it move.
  final bool moving;
  final double thick;
  final double knob;
  final double height;
  /// The remote is on it.
  final bool focused;
  /// Marks along the line (chapters), 0–1.
  final List<double> marks;
  const WaveLine({required this.value, required this.moving, this.thick = 6, this.knob = 9, this.height = 30, this.focused = false, this.marks = const [], super.key});

  @override
  State<WaveLine> createState() => _WaveLineState();
}

class _WaveLineState extends State<WaveLine> with SingleTickerProviderStateMixin, _Clock {
  double _amp = 0;
  double _last = 0;
  bool _on = false;

  @override
  void initState() {
    super.initState();
    time.addListener(_swell);
  }

  void _swell() {
    final d = (time.value - _last).clamp(0.0, .1);
    _last = time.value;
    _amp += ((_on ? 1 : 0) - _amp) * math.min(1, d * 5);
    // Flat again: nothing moves, so nothing needs drawing.
    if (!_on && _amp < .01) {
      _amp = 0;
      scheduleMicrotask(() {
        if (mounted && !_on) runClock(false);
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    _on = widget.moving && !_calm(context);
    if (_on) runClock(true);
    return RepaintBoundary(
      child: SizedBox(
        height: widget.height,
        width: double.infinity,
        child: CustomPaint(painter: _LinePainter(this, widget.value, widget.thick, widget.knob, widget.focused, widget.marks)),
      ),
    );
  }
}

class _LinePainter extends CustomPainter {
  final _WaveLineState s;
  final double value, thick, knob;
  final bool focused;
  final List<double> marks;
  _LinePainter(this.s, this.value, this.thick, this.knob, this.focused, this.marks) : super(repaint: s.time);

  @override
  void paint(Canvas canvas, Size size) {
    final w = size.width, y = size.height / 2, x = w * value.clamp(0.0, 1.0);
    final stroke = Paint()
      ..style = PaintingStyle.stroke
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..strokeWidth = thick;
    canvas.drawLine(Offset(x, y), Offset(w, y), stroke..color = const Color(0x47FFFFFF));
    final a = s._amp * math.min(size.height / 2 - thick, thick * 1.05), t = s.time.value;
    final line = Path()..moveTo(0, y);
    if (a > .05) {
      for (var q = 4.0; q <= x; q += 4) {
        final f = math.min(1.0, math.min(q / 50, (x - q) / 50));
        line.lineTo(q, y + math.sin(q / 21 - t * 4) * a * f);
      }
    }
    line.lineTo(x, y);
    // (The see-through white of the rest would thin the colours too.)
    canvas.drawPath(line, stroke..color = Colors.white..shader = _fade(Offset.zero, Offset(math.max(w, 1), 0), Pal.waveColors, const [0, .5, 1]));
    final tick = Paint()..color = const Color(0x8C000000);
    for (final m in marks) {
      canvas.drawRect(Rect.fromCenter(center: Offset(w * m, y), width: 1.5, height: thick + 2), tick);
    }
    if (focused) canvas.drawCircle(Offset(x, y), knob + 4, Paint()..color = const Color(0x66FFFFFF));
    if (knob > 0) paintMoonKnob(canvas, Offset(x, y), knob);
  }

  @override
  bool shouldRepaint(_LinePainter old) =>
      old.value != value || old.thick != thick || old.knob != knob || old.focused != focused || old.marks.length != marks.length;
}

/// The moon over the sea. Its light on the water is drawn with the same
/// rounded rays as the logo. Places are parts of the width and height.
class MoonSea extends StatefulWidget {
  final Alignment moon;
  final double radius;
  /// Where the water begins, 0–1 from the top.
  final double horizon;
  /// How many of the 22 rays of light to draw (fewer when text lies on them).
  final int rays;
  const MoonSea({required this.moon, required this.radius, this.horizon = .64, this.rays = 22, super.key});

  @override
  State<MoonSea> createState() => _MoonSeaState();
}

class _MoonSeaState extends State<MoonSea> with SingleTickerProviderStateMixin, _Clock {
  @override
  Widget build(BuildContext context) {
    runClock(!_calm(context));
    return ExcludeSemantics(
      child: Stack(fit: StackFit.expand, children: [
        RepaintBoundary(child: CustomPaint(painter: _SkyPainter(widget))),
        RepaintBoundary(child: CustomPaint(painter: _LightPainter(widget, time))),
      ]),
    );
  }
}

class _SkyPainter extends CustomPainter {
  final MoonSea s;
  const _SkyPainter(this.s);

  @override
  void paint(Canvas canvas, Size size) {
    final w = size.width, h = size.height, z = h * s.horizon, r = s.radius;
    final m = s.moon.alongSize(size);
    final rnd = math.Random(5);
    final sky = Rect.fromLTWH(0, 0, w, z + 1);
    canvas.drawPath(
        fadePath(RRect.fromRectXY(sky, 0, 0)), Paint()..shader = _fade(Offset.zero, Offset(0, z), const [Color(0xFF05060F), Color(0xFF0E1640), Color(0xFF2B2F7D)], const [0, .6, 1]));
    for (var i = 0; i < 220; i++) {
      canvas.drawCircle(Offset(rnd.nextDouble() * w, rnd.nextDouble() * z), .4 + rnd.nextDouble() * 1.1,
          Paint()..color = Colors.white.withValues(alpha: rnd.nextDouble() * .8));
    }
    canvas.save();
    canvas.clipRect(sky);
    canvas.drawPath(fadePath(RRect.fromRectXY(Rect.fromCircle(center: m, radius: r * 4.2), r * 4.2, r * 4.2)),
        Paint()..shader = ui.Gradient.radial(Offset.zero, 1, const [Color(0x778EA2FF), Color(0x778EA2FF), Color(0x008EA2FF)], const [0, .19, 1],
            TileMode.clamp, _place(m, Offset(r * 4.2, 0))));
    canvas.drawPath(fadePath(RRect.fromRectXY(Rect.fromCircle(center: m, radius: r), r, r)),
        Paint()..shader = _fade(m - Offset(r, r), m + Offset(r, r), const [Colors.white, Color(0xFFC9D0F2)], const [0, 1]));
    canvas.clipPath(Path()..addOval(Rect.fromCircle(center: m, radius: r)));
    final spot = Paint()..color = const Color(0x8CB3BCE6);
    for (final (a, b, q) in const [(-.35, -.25, .24), (.2, -.45, .13), (.38, .12, .2), (-.12, .38, .17), (-.6, .2, .1), (.05, -.02, .09), (.3, .62, .11)]) {
      canvas.drawCircle(m + Offset(a * r, b * r), q * r, spot);
    }
    canvas.restore();
    void hills(double y, double a, Color c, double ph) {
      final p = Path()..moveTo(0, z + 1);
      for (var x = 0.0; x <= w + 4; x += 4) {
        p.lineTo(x, y + math.sin(x / w * 7 + ph) * a + math.sin(x / w * 17 + ph * 2) * a * .4);
      }
      canvas.drawPath(p..lineTo(w, z + 1)..close(), Paint()..color = c);
    }

    hills(z - h * .035, h * .018, const Color(0xFF1B2060), 1);
    hills(z - h * .012, h * .014, const Color(0xFF11153F), 3.5);
    canvas.drawPath(fadePath(RRect.fromLTRBXY(0, z, w, h, 0, 0)),
        Paint()..shader = _fade(Offset(0, z), Offset(0, h), const [Color(0xFF1C2264), Color(0xFF0C1033), Color(0xFF05060C)], const [0, .35, 1]));
  }

  @override
  bool shouldRepaint(_SkyPainter old) => old.s.moon != s.moon || old.s.radius != s.radius || old.s.horizon != s.horizon;
}

class _LightPainter extends CustomPainter {
  final MoonSea s;
  final ValueNotifier<double> t;
  _LightPainter(this.s, this.t) : super(repaint: t);

  @override
  void paint(Canvas canvas, Size size) {
    final w = size.width, h = size.height, z = h * s.horizon, r = s.radius, now = t.value;
    final mx = s.moon.alongSize(size).dx;
    final rnd = math.Random(11);
    final shader = _fade(Offset(mx - r * 2, z), Offset(mx + r * 2, h), const [Color(0xFF2FE3FF), Color(0xFF6D8BFF), Color(0xFFB04DFF)], const [0, .5, 1]);
    for (var i = 0; i < 22; i++) {
      final v = i / 22, th = (h - z) * (.007 + .026 * v), y = z + (h - z) * (.03 + v * (.55 + .45 * v));
      final w0 = r * (1.9 - 1.1 * math.sin(v * 2.6)) * (.7 + rnd.nextDouble() * .6) * (1 + v * .6);
      final o = (rnd.nextDouble() - .5) * r * .5 * (1 + v);
      if (i >= s.rays) continue;
      final rw = math.max(th, w0 * (1 - .4 * (.5 - .5 * math.cos(now * 2.2 - i * .7))));
      final p = Paint();
      if (i < 2) {
        p.color = const Color(0xFFDFE6FF).withValues(alpha: (1 - v) * .9);
      } else {
        p
          ..shader = shader
          ..color = Colors.black.withValues(alpha: (1 - v) * .9);
      }
      canvas.drawPath(fadePath(RRect.fromRectAndRadius(Rect.fromLTWH(mx - rw / 2 + o, y, rw, th), Radius.circular(th / 2))), p);
    }
    final glint = Paint()..color = const Color(0x1A8EA2FF);
    for (var i = 0; i < 34; i++) {
      final v = rnd.nextDouble(), x = rnd.nextDouble() * w, y = z + (h - z) * (.04 + v * .9);
      final gw = (30 + rnd.nextDouble() * 110) * (.5 + v) * (1 + .25 * math.sin(now * 1.3 + i));
      canvas.drawRRect(RRect.fromRectAndRadius(Rect.fromLTWH(x - gw / 2, y, gw, 2 + v * 4), const Radius.circular(3)), glint);
    }
  }

  @override
  bool shouldRepaint(_LightPainter old) => old.s.moon != s.moon || old.s.radius != s.radius || old.s.horizon != s.horizon || old.s.rays != s.rays;
}

/// Home tells the curtain that there is something to show.
final homeReady = ValueNotifier<bool>(false);

/// Between signing in and Home: five coloured rays sweep over the screen,
/// the logo waves while Home loads, and the rays sweep away again.
class RayGate extends StatefulWidget {
  /// Signed in or not; a change to true plays it.
  final bool open;
  final Widget child;
  const RayGate({required this.open, required this.child, super.key});

  @override
  State<RayGate> createState() => _RayGateState();
}

class _RayGateState extends State<RayGate> with TickerProviderStateMixin {
  late final _in = AnimationController(vsync: this, duration: const Duration(milliseconds: 1000));
  late final _out = AnimationController(vsync: this, duration: const Duration(milliseconds: 1200));
  bool _busy = false;
  /// What lies behind: the old page until the rays cover it.
  Widget? _behind;

  @override
  void didUpdateWidget(RayGate old) {
    super.didUpdateWidget(old);
    if (widget.open && !old.open && !_calm(context)) {
      _behind = old.child;
      _busy = true;
      homeReady.value = false;
      _play();
    }
  }

  Future<void> _play() async {
    _out.value = 0;
    await _in.forward(from: 0).orCancel.catchError((_) {});
    if (!mounted) return;
    setState(() => _behind = null);
    final shown = DateTime.now();
    // Home is behind the rays now. At least one wave of the logo, at most
    // a few seconds: a slow server shows its own message on Home.
    while (mounted) {
      await Future<void>.delayed(const Duration(milliseconds: 100));
      final ms = DateTime.now().difference(shown).inMilliseconds;
      if (ms > 6000 || (ms > 1300 && homeReady.value)) break;
    }
    if (!mounted) return;
    await _out.forward(from: 0).orCancel.catchError((_) {});
    if (mounted) setState(() => _busy = false);
  }

  @override
  void dispose() {
    _in.dispose();
    _out.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Stack(fit: StackFit.expand, children: [
        AnimatedSwitcher(
          duration: Duration(milliseconds: _busy ? 0 : 600),
          switchInCurve: Curves.easeOutCubic,
          child: _behind ?? widget.child,
        ),
        if (_busy)
          Positioned.fill(
            child: AbsorbPointer(
              child: RepaintBoundary(child: CustomPaint(painter: _RaysPainter(_in, _out))),
            ),
          ),
        if (_busy)
          Positioned.fill(
            child: IgnorePointer(
              child: FadeTransition(
                opacity: CurvedAnimation(parent: _in, curve: const Interval(.8, 1)),
                child: FadeTransition(
                  opacity: ReverseAnimation(CurvedAnimation(parent: _out, curve: const Interval(0, .25))),
                  child: const WaveLoader(size: 150),
                ),
              ),
            ),
          ),
      ]);
}

/// Counts from the app's first picture, so the logo waves on without a jump
/// when the real app takes over from the first screen.
final _sinceStart = Stopwatch();

/// The start of the app: the logo waves while everything loads, then five
/// coloured rays sweep away and the first page is there. Without a [child]
/// it is the very first screen, before the app itself is ready.
class StartCurtain extends StatefulWidget {
  /// Signed in: waits for Home to have something to show.
  final bool waitForHome;
  final Widget? child;
  const StartCurtain({this.waitForHome = false, this.child, super.key});

  @override
  State<StartCurtain> createState() => _StartCurtainState();
}

class _StartCurtainState extends State<StartCurtain> with SingleTickerProviderStateMixin {
  late final _out = AnimationController(vsync: this, duration: const Duration(milliseconds: 1200));
  Timer? _look;
  bool _gone = false;

  @override
  void initState() {
    super.initState();
    _sinceStart.start();
    if (widget.child == null) return;
    // At least one whole wave of the logo, at most a few seconds: a slow
    // server shows its own message on Home.
    _look = Timer.periodic(const Duration(milliseconds: 50), (t) {
      final ms = _sinceStart.elapsedMilliseconds;
      if (ms < 1800 || (widget.waitForHome && !homeReady.value && ms < 7000)) return;
      t.cancel();
      _out.forward().whenComplete(() {
        if (mounted) setState(() => _gone = true);
      });
    });
  }

  @override
  void dispose() {
    _look?.cancel();
    _out.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final child = widget.child;
    final still = MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    final first = CurvedAnimation(parent: _out, curve: const Interval(0, .25));
    return Stack(textDirection: TextDirection.ltr, fit: StackFit.expand, children: [
      ?child,
      if (!_gone)
        AbsorbPointer(
          // Slow TV sticks and people who want less movement: a plain fade.
          child: _calm(context)
              ? FadeTransition(opacity: ReverseAnimation(first), child: const ColoredBox(color: Pal.black))
              : RepaintBoundary(child: CustomPaint(painter: _RaysPainter(kAlwaysCompleteAnimation, _out))),
        ),
      if (!_gone)
        IgnorePointer(
          child: FadeTransition(
            opacity: ReverseAnimation(first),
            child: Center(child: _StartLogo(still: still)),
          ),
        ),
    ]);
  }
}

class _StartLogo extends StatefulWidget {
  final bool still;
  const _StartLogo({required this.still});

  @override
  State<_StartLogo> createState() => _StartLogoState();
}

class _StartLogoState extends State<_StartLogo> with SingleTickerProviderStateMixin {
  late final _tick = AnimationController(vsync: this, duration: const Duration(seconds: 1));

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    widget.still ? _tick.stop() : _tick.repeat();
  }

  @override
  void dispose() {
    _tick.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => RepaintBoundary(
        child: CustomPaint(
          size: Size(150 * _logoBox.width / _logoBox.height, 150),
          painter: _StartLogoPainter(_tick, widget.still),
        ),
      );
}

class _StartLogoPainter extends CustomPainter {
  final bool still;
  _StartLogoPainter(Listenable tick, this.still) : super(repaint: tick);

  @override
  void paint(Canvas canvas, Size size) =>
      paintRays(canvas, Offset.zero & size, t: _sinceStart.elapsedMicroseconds / 1e6, period: still ? null : 1.4);

  @override
  bool shouldRepaint(_StartLogoPainter old) => old.still != still;
}

class _RaysPainter extends CustomPainter {
  final Animation<double> a, b;
  _RaysPainter(this.a, this.b) : super(repaint: Listenable.merge([a, b]));
  static const _late = [.18, .09, .0, .09, .18];

  @override
  void paint(Canvas canvas, Size size) {
    final h = size.height / 5, w = size.width * 2.2;
    for (var i = 0; i < 5; i++) {
      final from = _late[i];
      double at(Animation<double> x) => Curves.easeInOutCubic.transform(((x.value - from) / .82).clamp(0.0, 1.0));
      // Covering the screen at 0; away to the left before, to the right after.
      final x = -size.width * .6 - w * .78 * (1 - at(a)) + w * .78 * at(b);
      final rect = Rect.fromLTWH(x, i * h - 1, w, h + 2);
      final c = Pal.rayColors[i];
      // Round on the way, square once they cover, so no gap shows.
      final gone = 1 - at(a) + at(b);
      canvas.drawPath(
        fadePath(RRect.fromRectAndRadius(rect, Radius.circular(h / 2 * gone.clamp(0.0, .2) * 5))),
        Paint()..shader = _fade(rect.centerLeft, rect.centerRight, [c, Pal.black, Pal.black, c], const [0, .2, .8, 1]),
      );
    }
  }

  @override
  bool shouldRepaint(_RaysPainter old) => false;
}

/// A film's own colour, taken from a tiny copy of its picture and made
/// strong enough to be seen on the dark page.
class ArtColor {
  static final _known = <String, Color?>{};

  static Future<Color?> of(String tinyUrl) async {
    if (_known.containsKey(tinyUrl)) return _known[tinyUrl];
    final done = Completer<ui.Image?>();
    final stream = CachedNetworkImageProvider(tinyUrl).resolve(ImageConfiguration.empty);
    final ear = ImageStreamListener((i, _) {
      if (!done.isCompleted) done.complete(i.image.clone());
      i.dispose();
    }, onError: (_, _) {
      if (!done.isCompleted) done.complete(null);
    });
    stream.addListener(ear);
    final img = await done.future.timeout(const Duration(seconds: 10), onTimeout: () => null);
    stream.removeListener(ear);
    if (img == null) return null;
    final data = await img.toByteData();
    img.dispose();
    if (data == null) return null;
    return _known[tinyUrl] = pick(data.buffer.asUint8List());
  }

  /// The average of the pixels, the colourful ones counting the most.
  static Color? pick(List<int> rgba) {
    var r = 0.0, g = 0.0, b = 0.0, n = 0.0;
    for (var i = 0; i + 3 < rgba.length; i += 4) {
      final x = math.max(rgba[i], math.max(rgba[i + 1], rgba[i + 2])), y = math.min(rgba[i], math.min(rgba[i + 1], rgba[i + 2]));
      final k = (x - y) / 255 * (x / 255) + .001;
      r += rgba[i] * k;
      g += rgba[i + 1] * k;
      b += rgba[i + 2] * k;
      n += k;
    }
    if (n == 0) return null;
    final c = HSLColor.fromColor(Color.fromARGB(255, r ~/ n, g ~/ n, b ~/ n));
    // A black and white film stays grey.
    return c.withSaturation(c.saturation < .08 ? c.saturation : c.saturation.clamp(.35, .75)).withLightness(.42).toColor();
  }
}

/// The lower part of a film's page in the film's own colour.
class ArtTint extends StatefulWidget {
  final String? url;
  const ArtTint(this.url, {super.key});

  @override
  State<ArtTint> createState() => _ArtTintState();
}

class _ArtTintState extends State<ArtTint> {
  Color? _color;

  @override
  void initState() {
    super.initState();
    final url = widget.url;
    if (url == null || Device.lite) return;
    ArtColor.of(sized(url, 32)).then((c) {
      if (mounted) setState(() => _color = c);
    });
  }

  @override
  Widget build(BuildContext context) => IgnorePointer(
        child: AnimatedContainer(
          duration: const Duration(milliseconds: 900),
          decoration: FadeBox(
            gradient: SoftFade(
              begin: Alignment.topCenter,
              end: Alignment.bottomCenter,
              colors: [Colors.transparent, (_color ?? Pal.black).withValues(alpha: _color == null ? 0 : .34)],
              stops: const [.35, 1],
            ),
          ),
        ),
      );
}
