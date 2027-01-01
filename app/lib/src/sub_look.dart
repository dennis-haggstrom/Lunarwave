import 'dart:math';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:media_kit_video/media_kit_video.dart';

/// How someone wants subtitles to look. It follows them to all their
/// devices; the server keeps it as "size,colour,behind".
@immutable
class SubLook {
  final String size, color, back;
  const SubLook({this.size = 'normal', this.color = 'white', this.back = 'none'});

  static const sizes = {'small': 0.8, 'normal': 1.0, 'large': 1.3, 'huge': 1.65};
  /// Grey is easier on the eyes in a dark room, above all on an HDR screen.
  static const colors = {'white': Color(0xFFFFFFFF), 'yellow': Color(0xFFFFE066), 'grey': Color(0xFFBDBDBD)};
  static const backs = {'none': Color(0x00000000), 'shade': Color(0x80000000), 'box': Color(0xFF000000)};

  /// What the server (or this device) kept; anything unknown is as usual.
  factory SubLook.parse(String? s) {
    final p = (s ?? '').split(',');
    if (p.length != 3) return const SubLook();
    return SubLook(
      size: sizes.containsKey(p[0]) ? p[0] : 'normal',
      color: colors.containsKey(p[1]) ? p[1] : 'white',
      back: backs.containsKey(p[2]) ? p[2] : 'none',
    );
  }

  SubLook but({String? size, String? color, String? back}) =>
      SubLook(size: size ?? this.size, color: color ?? this.color, back: back ?? this.back);

  double get scale => sizes[size]!;
  Color get ink => colors[color]!;
  Color get behind => backs[back]!;

  /// Letters with a dark edge, and nothing behind them unless asked for
  /// (media_kit's own style has a black box).
  TextStyle get style => TextStyle(
        height: 1.4,
        fontSize: 32 * scale,
        fontWeight: FontWeight.w500,
        color: ink,
        backgroundColor: back == 'none' ? null : behind,
        shadows: const [
          Shadow(offset: Offset(-2, -2)),
          Shadow(offset: Offset(2, -2)),
          Shadow(offset: Offset(-2, 2)),
          Shadow(offset: Offset(2, 2)),
          Shadow(offset: Offset(0, 2.5)),
          Shadow(blurRadius: 8, color: Color(0xCC000000)),
        ],
      );

  /// Letters as large as media_kit's SubtitleView makes them on a picture of
  /// this size.
  static TextScaler scaler(Size s) => TextScaler.linear(sqrt((s.width * s.height / (1920 * 1080)).clamp(0.0, 1.0)));

  SubtitleViewConfiguration get view => SubtitleViewConfiguration(style: style);

  /// "#RRGGBBAA", as a Cast device wants it.
  static String css(Color c) {
    String two(double v) => (v * 255).round().toRadixString(16).padLeft(2, '0').toUpperCase();
    return '#${two(c.r)}${two(c.g)}${two(c.b)}${two(c.a)}';
  }

  @override
  String toString() => '$size,$color,$back';
  @override
  bool operator ==(Object other) => other is SubLook && other.toString() == toString();
  @override
  int get hashCode => toString().hashCode;
}

/// The look for whoever is signed in here.
final ValueNotifier<SubLook> subLook = ValueNotifier(const SubLook())..addListener(tellSubLook);

/// Android's own players and the Cast button draw subtitles themselves.
void tellSubLook() {
  if (kIsWeb || defaultTargetPlatform != TargetPlatform.android) return;
  final l = subLook.value;
  const MethodChannel('palantiri/device').invokeMethod<void>('subLook', {
    'scale': l.scale,
    'color': l.ink.toARGB32(),
    'back': l.behind.toARGB32(),
  }).catchError((_) {});
}

/// A player's picture, with its subtitles in the look of the moment.
class LookedVideo extends StatelessWidget {
  final VideoController controller;
  final BoxFit fit;
  final GlobalKey<VideoState>? videoKey;
  const LookedVideo({required this.controller, this.fit = BoxFit.contain, this.videoKey, super.key});

  @override
  Widget build(BuildContext context) => ValueListenableBuilder(
        valueListenable: subLook,
        builder: (_, look, _) =>
            Video(key: videoKey, controller: controller, controls: NoVideoControls, subtitleViewConfiguration: look.view, fit: fit),
      );
}
