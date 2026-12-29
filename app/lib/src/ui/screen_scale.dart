import 'dart:io' show Platform;
import 'dart:math' as math;
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:material_ui/material_ui.dart';

import '../device.dart';

/// Makes the whole app grow with the screen: the pages are drawn for a
/// 1920×1080 window on computers and 960×540 on TVs, so on a 4K monitor or a
/// PC on a big TV everything would be tiny without this. Smaller windows and
/// phones stay as they are.
class ScreenScale extends StatelessWidget {
  final Widget child;
  const ScreenScale({required this.child, super.key});

  static const largestTvText = 1.15;

  /// How much bigger to draw at this window size.
  static double factor(Size size, {required bool tv}) {
    if (tv) {
      // Most TVs say 960×540 whatever their size; some boxes say more, or
      // less, and then the pages are drawn smaller so everything still fits.
      final r = math.min(size.width / 960, size.height / 540);
      return r > .97 && r < 1.05 || r <= 0 ? 1 : r;
    }
    // Not all of it: a bigger monitor should show a bit more too.
    final r = math.min(size.width / 1920, size.height / 1080);
    return r < 1.05 ? 1 : math.pow(r, .85).toDouble();
  }

  @override
  Widget build(BuildContext context) {
    final mq = MediaQuery.of(context);
    final k = Device.isTv || Platform.isWindows || Platform.isLinux || Platform.isMacOS ? factor(mq.size, tv: Device.isTv) : 1.0;
    final size = mq.size / k;
    // The same widgets at every size, so nothing starts over when a window
    // grows past the point where this begins.
    return FittedBox(
      fit: BoxFit.fill,
      child: SizedBox.fromSize(
        size: size,
        child: MediaQuery(
          data: mq.copyWith(
            size: size,
            // TV text is already made for across the room. A TV set to large
            // text gets a little more, not so much that rows run together.
            textScaler: Device.isTv ? mq.textScaler.clamp(maxScaleFactor: largestTvText) : mq.textScaler,
            devicePixelRatio: mq.devicePixelRatio * k,
            padding: mq.padding / k,
            viewPadding: mq.viewPadding / k,
            viewInsets: mq.viewInsets / k,
          ),
          child: child,
        ),
      ),
    );
  }
}

/// The room there is, in words the pages share.
extension Room on BuildContext {
  Size get _room => MediaQuery.sizeOf(this);

  /// A phone held upright, or a window that narrow: the menu is at the bottom.
  bool get narrow => _room.width < sideMenuFrom;

  /// A phone on its side: wide, but so low that a big picture on top would
  /// leave nothing else on the screen.
  bool get low => !Device.isTv && _room.height < 500 && !narrow;

  /// How much bigger than normal the person has set text (1 = normal).
  double get textGrowth => MediaQuery.textScalerOf(this).scale(16) / 16;

  /// The side menu needs this much width.
  static const sideMenuFrom = 600.0;
}

// Some graphics drivers work colour fades out with small numbers that run over
// at 65504, and then jump to the last colour after a few hundred pixels: a
// hard edge in the middle of the picture. So big fades are measured from 0 to
// 1 and stretched to their place (SoftFade, SoftGlow), and boxes with one are
// drawn as a path (FadeBox), because a plain box measures in pixels anyway.
// wave.dart does the same for what it paints.

/// [colors] along a line.
class SoftFade extends LinearGradient {
  const SoftFade({super.begin, super.end, required super.colors, super.stops});

  @override
  Shader createShader(Rect rect, {TextDirection? textDirection}) {
    final from = begin.resolve(textDirection).withinRect(rect);
    return ui.Gradient.linear(Offset.zero, const Offset(1, 0), colors, _evenly(stops, colors), tileMode, _stretch(from, end.resolve(textDirection).withinRect(rect) - from));
  }
}

/// The same from a point outwards.
class SoftGlow extends RadialGradient {
  const SoftGlow({super.center, super.radius, required super.colors, super.stops});

  @override
  Shader createShader(Rect rect, {TextDirection? textDirection}) => ui.Gradient.radial(
      Offset.zero, 1, colors, _evenly(stops, colors), tileMode, _stretch(center.resolve(textDirection).withinRect(rect), Offset(radius * rect.shortestSide, 0)));
}

List<double> _evenly(List<double>? stops, List<Color> colors) => stops ?? [for (var i = 0; i < colors.length; i++) i / (colors.length - 1)];

/// Puts 0,0 at [from] and 1,0 at [from] + [along].
Float64List _stretch(Offset from, Offset along) =>
    Float64List.fromList([along.dx, along.dy, 0, 0, -along.dy, along.dx, 0, 0, 0, 0, 1, 0, from.dx, from.dy, 0, 1]);

/// A box filled with a SoftFade or SoftGlow.
class FadeBox extends BoxDecoration {
  const FadeBox({super.color, required super.gradient, super.borderRadius, super.border, super.boxShadow});

  @override
  BoxPainter createBoxPainter([VoidCallback? onChanged]) => _FadePainter(this);

  /// Stays a FadeBox while its colours change (AnimatedContainer).
  @override
  BoxDecoration? lerpFrom(Decoration? a, double t) {
    final from = a is FadeBox ? a.gradient : null, to = gradient;
    if (t <= 0 || t >= 1 || from is! SoftFade || to is! SoftFade || from.colors.length != to.colors.length) return super.lerpFrom(a, t);
    return FadeBox(
      color: color,
      gradient: SoftFade(begin: to.begin, end: to.end, stops: to.stops, colors: [for (var i = 0; i < to.colors.length; i++) Color.lerp(from.colors[i], to.colors[i], t)!]),
      borderRadius: borderRadius,
      border: border,
      boxShadow: boxShadow,
    );
  }
}

class _FadePainter extends BoxPainter {
  final FadeBox box;
  final BoxPainter? _under;
  _FadePainter(this.box)
      : _under = box.color == null && box.boxShadow == null
            ? null
            : BoxDecoration(color: box.color, borderRadius: box.borderRadius, boxShadow: box.boxShadow).createBoxPainter();

  @override
  void paint(Canvas canvas, Offset offset, ImageConfiguration configuration) {
    _under?.paint(canvas, offset, configuration);
    final rect = offset & configuration.size!;
    if (rect.isEmpty) return;
    final gradient = box.gradient;
    if (gradient != null) {
      final round = (box.borderRadius ?? BorderRadius.zero).resolve(configuration.textDirection).toRRect(rect);
      canvas.drawPath(fadePath(round), Paint()..shader = gradient.createShader(rect, textDirection: configuration.textDirection));
    }
    box.border?.paint(canvas, rect, borderRadius: box.borderRadius?.resolve(configuration.textDirection), textDirection: configuration.textDirection);
  }

  @override
  void dispose() {
    _under?.dispose();
    super.dispose();
  }
}

/// [box] as a path that isn't recognised as a plain box again (it has a
/// second, empty part).
Path fadePath(RRect box) => Path()
  ..addRRect(box)
  ..moveTo(box.left + box.width / 2, box.top + box.height / 2)
  ..relativeLineTo(.01, 0)
  ..close();

/// A film's wide picture on an ultrawide window: at the right, fading out to
/// the left, instead of blown up until only a strip of it is left.
class WideArt extends StatelessWidget {
  final Widget child;
  const WideArt({required this.child, super.key});

  static const _shape = 2.4;

  @override
  Widget build(BuildContext context) => LayoutBuilder(builder: (context, box) {
        final wide = box.maxWidth > box.maxHeight * (_shape + .2);
        return Align(
          alignment: Alignment.centerRight,
          child: SizedBox(
            width: wide ? box.maxHeight * _shape : box.maxWidth,
            height: box.maxHeight,
            child: wide
                ? ShaderMask(
                    blendMode: BlendMode.dstIn,
                    shaderCallback: (r) => const SoftFade(colors: [Colors.transparent, Colors.white], stops: [0, .4]).createShader(r),
                    child: child,
                  )
                : child,
          ),
        );
      });
}

/// A list of wide rows (channels, episodes): two beside each other when one
/// would stretch across a whole ultrawide window.
Widget sliverRows(BuildContext context, {required int count, required double gap, required Widget Function(int i) row}) {
  final across = MediaQuery.sizeOf(context).width > 2300 ? 2 : 1;
  return SliverList.separated(
    itemCount: (count / across).ceil(),
    separatorBuilder: (_, _) => SizedBox(height: gap),
    itemBuilder: (_, i) => across == 1
        ? row(i)
        : Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Expanded(child: row(i * 2)),
            const SizedBox(width: 20),
            Expanded(child: i * 2 + 1 < count ? row(i * 2 + 1) : const SizedBox.shrink()),
          ]),
  );
}
