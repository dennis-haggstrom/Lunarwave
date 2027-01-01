import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/hdr_out.dart';
import 'package:palantiri/src/sub_look.dart';

void main() {
  test('the film is decoded as for the ordinary picture', () {
    final o = Map.fromEntries([for (final (k, v) in HdrOut.options('auto-copy')) MapEntry(k, v)]);
    expect(o['hwdec'], 'auto-copy');
    expect(o['vo'], 'gpu-next');
    expect(o['gpu-api'], 'd3d11');
  });

  test('only Windows has the HDR window', () async {
    debugDefaultTargetPlatformOverride = TargetPlatform.linux;
    expect(await HdrOut.screen(), false);
    debugDefaultTargetPlatformOverride = null;
  });

  test('subtitle lines without empty ones', () {
    expect(PlainSubtitles.text(['  Hello\nyou ', '', ' ']), 'Hello\nyou');
  });

  test('letters follow the size of the picture, never above full size', () {
    expect(SubLook.scaler(const Size(1920, 1080)).scale(10), 10);
    expect(SubLook.scaler(const Size(960, 540)).scale(10), 5);
    expect(SubLook.scaler(const Size(3840, 2160)).scale(10), 10);
  });
}
