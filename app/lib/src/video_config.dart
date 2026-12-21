import 'package:flutter/foundation.dart';
import 'package:media_kit_video/media_kit_video.dart';

import 'device.dart';

/// How mpv draws the picture.
///
/// On the Chromecast with Google TV (the lite build) the chip decodes fine,
/// but copying every decoded frame back to memory and drawing it again
/// (mediacodec-copy + vo=gpu) dropped frames: the picture lagged while the
/// server and the decoder kept up. There the decoder writes straight into
/// the video surface instead (mediacodec_embed), with no copy at all.
/// Subtitles are drawn by Flutter over the picture, so they still show.
VideoControllerConfiguration videoConfig() {
  if (!kIsWeb && defaultTargetPlatform == TargetPlatform.android && Device.lite) {
    return const VideoControllerConfiguration(vo: 'mediacodec_embed', hwdec: 'mediacodec');
  }
  return const VideoControllerConfiguration();
}
