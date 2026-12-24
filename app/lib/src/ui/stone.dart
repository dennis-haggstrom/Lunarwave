import 'dart:async';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/scheduler.dart';
import 'package:material_ui/material_ui.dart';

import 'package:media_kit/media_kit.dart';

import '../device.dart';
import '../problems.dart';
import '../session.dart';
import '../words.dart';

/// The eye in the stone: tap the orb in the top bar and an eye of fire opens
/// behind the smoke in every stone on screen, while the server's orb sound
/// plays (a Keeper uploads it on the web page; without it, silence).
class Eye {
  Eye._();
  static final level = ValueNotifier(0.0);
  static Ticker? _ticker;
  static Player? _sound;
  static bool get busy => _ticker != null;

  /// For making a preview video: opens and closes over and over, silent.
  static void loopForPreview() {
    Ticker((e) {
      final t = (DateTime.now().millisecondsSinceEpoch / 1000) % 21; // wall clock, so a recording can start on a cycle
      final v = t < 1 ? 0.0 : t < 3.5 ? (t - 1) / 2.5 : t < 17.5 ? 1.0 : t < 20 ? (20 - t) / 2.5 : 0.0;
      level.value = v;
    }).start();
  }

  /// Fades in while the sound starts and fades out as it ends: the eye
  /// burns exactly as long as the sound (19 s if there is none).
  static Future<void> open(BuildContext context) async {
    if (busy) return;
    final session = SessionScope.of(context);
    var secs = 19.0;
    double? endedAt;
    var heard = false; // a real sound came; without one the eye burns its 19 s
    var played = 0.0; // how far the sound got
    final trouble = <String>[];
    final subs = <StreamSubscription>[];
    final url = '${session.serverUrl}/api/eye-sound?token=${Uri.encodeQueryComponent(session.linkKey)}';
    try {
      final p = _sound ??= Player();
      subs.add(p.stream.duration.listen((d) {
        if (d.inMilliseconds > 3000) {
          secs = d.inMilliseconds / 1000;
          heard = true;
        }
      }));
      subs.add(p.stream.position.listen((d) => played = math.max(played, d.inMilliseconds / 1000)));
      subs.add(p.stream.log.listen((l) {
        if ((l.level == 'error' || l.level == 'fatal' || l.level == 'warn') && trouble.length < 20) trouble.add('${l.prefix}: ${l.text}');
      }));
      subs.add(p.stream.completed.listen((done) {
        // Only a sound that really played to its end closes the eye early;
        // one that broke off at once leaves the eye its full time.
        if (done && heard && played > secs - 4) endedAt ??= -1; // (set to "now" on the next frame)
      }));
      await p.setVolume(100);
      await p.open(Media(url));
    } catch (e) {
      trouble.add('$e');
    }
    const fadeIn = 2.5, fadeOut = 2.5;
    _ticker = Ticker((e) {
      final t = e.inMicroseconds / 1e6;
      if (endedAt == -1) endedAt = t;
      // Fade out over the sound's last seconds, or right away if it stopped early.
      final outStart = endedAt != null ? math.min(endedAt!, secs - fadeOut) : secs - fadeOut;
      final inV = (t / fadeIn).clamp(0.0, 1.0);
      final outV = t < outStart ? 1.0 : (1 - (t - outStart) / fadeOut).clamp(0.0, 1.0);
      level.value = math.min(inV, outV);
      if (t > outStart && outV <= 0) {
        _ticker?.dispose();
        _ticker = null;
        level.value = 0;
        for (final s in subs) {
          s.cancel();
        }
        if (played < secs - 4) {
          Problems.note('orb sound did not play', 'heard=$heard length=${secs.toStringAsFixed(1)} s played=${played.toStringAsFixed(1)} s\n${trouble.join('\n')}');
        }
      }
    })
      ..start();
  }
}

/// The floating palantír: dark smoky glass with an ember drifting inside,
/// drawn live by shaders/palantir.frag. It stands still above its shadow; only
/// the smoke and light inside move.
class PalantirStone extends StatefulWidget {
  final double size;
  final bool float;
  /// Shadow below and glow around the stone (off for the bare orb, e.g. icons).
  final bool ground;
  /// The soft orange/blue light around the stone (off for the icon tool).
  final bool glow;
  /// Tapping it opens the eye (the top bar's stone).
  final bool tapEye;
  const PalantirStone({this.size = 200, this.float = false, this.ground = true, this.glow = true, this.tapEye = false, super.key});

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
    final stone = RepaintBoundary(
      child: SizedBox(
        width: s,
        // Without the ground shadow the box is just the stone, so a row
        // centres the stone itself (the TV bar, the phone top bar).
        height: widget.ground ? s * 1.2 : s,
        child: ListenableBuilder(
          listenable: Listenable.merge([_time, Eye.level]),
          builder: (context, _) {
            final t = _time.value;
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
                  top: widget.ground ? s * 0.04 - bob * s * 0.035 : 0,
                  child: Container(
                    width: s,
                    height: s,
                    decoration: BoxDecoration(
                      shape: BoxShape.circle,
                      boxShadow: !widget.glow || Device.lite ? null : [
                        BoxShadow(color: const Color(0xFFF25C0F).withValues(alpha: 0.10), blurRadius: s * 0.5),
                        BoxShadow(color: const Color(0xFF7D8BB0).withValues(alpha: 0.10), blurRadius: s * 0.25),
                      ],
                    ),
                    child: CustomPaint(painter: _OrbPainter(_shader, t, Eye.level.value)),
                  ),
                ),
              ],
            );
          },
        ),
      ),
    );
    // Phones, tablets, Windows and Linux only: TVs have no taps.
    if (!widget.tapEye || Device.isTv) return stone;
    return MouseRegion(
      cursor: SystemMouseCursors.click,
      child: Semantics(
        container: true,
        button: true,
        label: tr('The palantír, open the Eye'),
        child: GestureDetector(behavior: HitTestBehavior.opaque, onTap: () => Eye.open(context), child: stone),
      ),
    );
  }
}

class _OrbPainter extends CustomPainter {
  final ui.FragmentShader? shader;
  final double t;
  final double eye;
  _OrbPainter(this.shader, this.t, this.eye);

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
      ..setFloat(7, 0)
      ..setFloat(8, eye);
    // Awake, fire rises around it, so draw a wider square.
    canvas.drawRect(Rect.fromCircle(center: c, radius: eye > 0 ? r * 1.6 : r + 1), Paint()..shader = s);
  }

  @override
  bool shouldRepaint(_OrbPainter old) => old.t != t || old.shader != shader || old.eye != eye;
}

/// Deep black behind every page. A kids profile gets soft colour in the
/// corners; in December (unless turned off on Account) snow drifts down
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
      decoration: BoxDecoration(
        color: const Color(0xFF060607),
        gradient: kid
            ? const RadialGradient(center: Alignment(-0.9, -1), radius: 1.3, colors: [Color(0x332F7DD9), Color(0x00060607)])
            : null,
      ),
      child: DecoratedBox(
        decoration: BoxDecoration(
          gradient: kid ? const RadialGradient(center: Alignment(1, 1), radius: 1.2, colors: [Color(0x33FF8A3C), Color(0x00060607)]) : null,
        ),
        child: snow ? Stack(fit: StackFit.passthrough, children: [const Positioned.fill(child: Snow()), child]) : child,
      ),
    );
  }
}

/// Slow, sparse snow (behind the page, never over it).
class Snow extends StatefulWidget {
  const Snow({super.key});

  @override
  State<Snow> createState() => _SnowState();
}

class _SnowState extends State<Snow> with SingleTickerProviderStateMixin {
  late final Ticker _ticker;
  final _t = ValueNotifier<double>(0);
  static final _flakes = List.generate(70, (i) {
    final r = math.Random(i * 7919);
    return (r.nextDouble(), r.nextDouble(), 0.6 + r.nextDouble() * 1.8, 0.012 + r.nextDouble() * 0.025, r.nextDouble() * 6.28);
  });

  @override
  void initState() {
    super.initState();
    _ticker = createTicker((d) => _t.value = d.inMilliseconds / 1000)..start();
  }

  @override
  void dispose() {
    _ticker.dispose();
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
