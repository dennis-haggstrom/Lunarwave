import 'dart:io' show Platform;
import 'dart:math' as math;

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

/// Colour fades with three colours or stops come out as hard bands on some
/// graphics drivers when they run straight along a plain box: the driver's
/// shortcut for that. Turned by a hair they are drawn the ordinary way.
class SoftFade extends GradientTransform {
  const SoftFade();

  @override
  Matrix4 transform(Rect bounds, {TextDirection? textDirection}) => Matrix4.rotationZ(1e-5);

  @override
  bool operator ==(Object other) => other is SoftFade;

  @override
  int get hashCode => 7;
}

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
                    shaderCallback: (r) => const LinearGradient(colors: [Colors.transparent, Colors.white], stops: [0, .4], transform: SoftFade()).createShader(r),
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
