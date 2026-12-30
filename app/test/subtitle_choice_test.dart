import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/languages.dart';
import 'package:palantiri/src/rust/api/palantiri.dart' show SubtitleInfo;

void main() {
  SubtitleInfo sub(String lang, {bool forced = false, int? burn}) =>
      SubtitleInfo(index: 0, language: lang, forced: forced, format: burn == null ? 'vtt' : 'pgs', url: '', embedded: true, burn: burn);

  test('text first, pictures when there is nothing else, forced lines last', () {
    final pic = sub('swe', burn: 1), text = sub('swe'), forced = sub('swe', forced: true);
    expect(bestSubtitle([pic, text, forced], 'sv'), text);
    expect(bestSubtitle([forced, pic, sub('eng')], 'sv'), pic);
    expect(bestSubtitle([sub('eng', burn: 0), pic], 'sv'), pic);
    expect(bestSubtitle([forced], 'sv'), forced);
    expect(bestSubtitle([sub('eng')], 'sv'), isNull);
  });

  test('an SRT file next to the film goes before the pictures in it', () {
    final file = SubtitleInfo(index: 0, language: 'sv', forced: false, format: 'srt', url: '', embedded: false);
    expect(bestSubtitle([sub('swe', burn: 0), file], 'sv'), file);
    expect(subtitleRank(file), lessThan(subtitleRank(sub('swe', burn: 0))));
    expect(isPictureCodec('hdmv_pgs_subtitle'), isTrue);
    expect(isPictureCodec('subrip'), isFalse);
    expect(isPictureCodec(null), isFalse);
  });

  test('the film is opened with the file next to it only when that is the one to show', () {
    final file = SubtitleInfo(index: 0, language: 'sv', forced: false, format: 'srt', url: 'x', embedded: false);
    expect(sideToOpenWith([file, sub('swe', burn: 0), sub('eng')], 'sv'), file);
    expect(sideToOpenWith([file, sub('swe')], 'sv'), isNull);
    expect(sideToOpenWith([file, sub('eng')], 'en'), isNull);
    expect(sideToOpenWith([sub('swe', burn: 0)], 'sv'), isNull);
  });
}
