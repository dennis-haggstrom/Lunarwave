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
}
