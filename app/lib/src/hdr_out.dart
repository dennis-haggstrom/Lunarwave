// HDR films on Windows: whether the screen shows HDR right now, and mpv
// drawing the film in a window of its own behind the app's. (The ordinary
// picture goes through Flutter, which only has normal colours.)
import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';
import 'package:media_kit/media_kit.dart';
import 'package:media_kit_hdr/media_kit_hdr.dart';

import 'sub_look.dart';

class HdrOut {
  final HdrVideoController _out;
  Future<void>? _closing;

  /// For [player], which has no other picture. [hwdec]: as for the ordinary
  /// picture (see video_config.dart).
  HdrOut(Player player, {required String hwdec}) : _out = HdrVideoController(player, attachOptions: options(hwdec));

  /// --dart-define=PALANTIRI_FORCE_HDR=true tries it on an ordinary screen.
  static const _force = bool.fromEnvironment('PALANTIRI_FORCE_HDR');

  /// It didn't work on this computer: the ordinary way until the app is
  /// started again.
  static bool broken = false;

  /// Windows has HDR turned on for the screen the app is on.
  static Future<bool> screen() async {
    if (kIsWeb || defaultTargetPlatform != TargetPlatform.windows || broken) return false;
    if (_force) return true;
    try {
      final d = await const HdrSurfaceChannel().display.first.timeout(const Duration(seconds: 1));
      return d.edrHeadroom > 1;
    } catch (_) {
      return false;
    }
  }

  static List<(String, String)> options(String hwdec) => [
        for (final (k, v) in defaultHdrAttachOptions(platform: TargetPlatform.windows)) (k, k == 'hwdec' ? hwdec : v),
      ];

  /// Gives the film its window. False: it can't be had.
  Future<bool> attach() async {
    final got = await _out.attach();
    if (got == HdrAttachResult.attached || _closing != null) return true;
    await close();
    broken = true;
    return false;
  }

  /// Whether the picture came, once the film's tracks are known. A slow
  /// connection isn't a failure: then this only waits.
  Future<bool> works() async {
    final p = _out.player;
    bool known(Tracks t) => t.video.length > 2;
    if (!known(p.state.tracks)) {
      try {
        await p.stream.tracks.firstWhere(known);
      } catch (_) {
        return true;
      }
    }
    for (var i = 0; i < 3 && _closing == null; i++) {
      switch (await _out.awaitVideoOutput()) {
        case HdrOutputStart.started:
          return true;
        case HdrOutputStart.failed || HdrOutputStart.lost:
          return _closing != null;
        case HdrOutputStart.timedOut:
      }
    }
    return _closing != null;
  }

  /// Before the player is thrown away or gets the ordinary picture.
  Future<void> close() => _closing ??= _out.detach();
}

/// The film's place in the page: see-through, with the subtitles over it.
class HdrPicture extends StatefulWidget {
  final HdrOut out;

  /// How far up the subtitles are: higher when the controls show.
  final ValueListenable<double> lift;
  const HdrPicture({required this.out, required this.lift, super.key});

  @override
  State<HdrPicture> createState() => _HdrPictureState();
}

class _HdrPictureState extends State<HdrPicture> {
  @override
  Widget build(BuildContext context) => Stack(fit: StackFit.expand, children: [
        HdrVideo(controller: widget.out._out),
        PlainSubtitles(player: widget.out._out.player, lift: widget.lift),
      ]);
}

/// The same subtitles as media_kit's own picture draws (SubtitleView), which
/// can't be had without that picture.
class PlainSubtitles extends StatelessWidget {
  final Player player;
  final ValueListenable<double> lift;
  const PlainSubtitles({required this.player, required this.lift, super.key});

  static String text(List<String> lines) => [
        for (final l in lines)
          if (l.trim().isNotEmpty) l.trim(),
      ].join('\n');

  @override
  Widget build(BuildContext context) => LayoutBuilder(
        builder: (context, box) => StreamBuilder<List<String>>(
          stream: player.stream.subtitle,
          initialData: player.state.subtitle,
          builder: (context, lines) => ValueListenableBuilder(
            valueListenable: subLook,
            builder: (context, look, _) => ValueListenableBuilder(
              valueListenable: lift,
              builder: (context, up, _) => AnimatedContainer(
                duration: const Duration(milliseconds: 250),
                padding: EdgeInsets.fromLTRB(16, 0, 16, up),
                alignment: Alignment.bottomCenter,
                child: Material(
                  type: MaterialType.transparency,
                  child: Text(
                    text(lines.data ?? const []),
                    style: look.style,
                    textAlign: TextAlign.center,
                    textScaler: SubLook.scaler(box.biggest),
                  ),
                ),
              ),
            ),
          ),
        ),
      );
}
