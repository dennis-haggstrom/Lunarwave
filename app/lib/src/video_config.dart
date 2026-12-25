import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';
import 'package:media_kit_video/media_kit_video.dart';

import 'device.dart';

/// Subtitles as white letters with a dark edge, with no box behind them
/// (media_kit's own style has a black one).
const plainSubtitles = SubtitleViewConfiguration(
  style: TextStyle(
    height: 1.4,
    fontSize: 32,
    fontWeight: FontWeight.w500,
    color: Color(0xFFFFFFFF),
    shadows: [
      Shadow(offset: Offset(-2, -2)),
      Shadow(offset: Offset(2, -2)),
      Shadow(offset: Offset(-2, 2)),
      Shadow(offset: Offset(2, 2)),
      Shadow(offset: Offset(0, 2.5)),
      Shadow(blurRadius: 8, color: Color(0xCC000000)),
    ],
  ),
);

/// How mpv draws the picture.
///
/// On the Chromecast with Google TV (the lite build) the chip decodes fine,
/// but copying every decoded frame back to memory and drawing it again
/// (mediacodec-copy + vo=gpu) dropped frames: the picture lagged while the
/// server and the decoder kept up. There the decoder writes straight into
/// the video surface instead (mediacodec_embed), with no copy at all.
/// Subtitles are drawn by Flutter over the picture, so they still show.
///
/// Computers: the graphics card still decodes, but each frame is copied
/// back before it's drawn (auto-copy). Drawn straight from the card's own
/// buffer (d3d11va on Windows), films whose height isn't what the card
/// pads to (2.39:1 films like 3840x1608) showed a green line along the
/// bottom: the padding was drawn as picture. The copy is cropped right.
VideoControllerConfiguration videoConfig() {
  if (!kIsWeb && (defaultTargetPlatform == TargetPlatform.windows || defaultTargetPlatform == TargetPlatform.linux)) {
    return const VideoControllerConfiguration(hwdec: 'auto-copy');
  }
  if (!kIsWeb && defaultTargetPlatform == TargetPlatform.android && Device.lite) {
    return const VideoControllerConfiguration(vo: 'mediacodec_embed', hwdec: 'mediacodec');
  }
  return const VideoControllerConfiguration();
}
