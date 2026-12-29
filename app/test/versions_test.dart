import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/versions.dart';
import 'package:palantiri/src/words.dart';

NewVersion v(String state, [Map<String, Object?> more = const {}]) => NewVersion.of({'kind': 'movie', 'id': 31, 'title': 'A (2001)', 'state': state, 'notes': const [], ...more});

void main() {
  tearDown(() => language.value = 'en');

  test('Says which one Play gives, all the way in', () {
    const gb = 1024 * 1024 * 1024;
    final converting = v('converting', {'percent': 81.9, 'eta_secs': 1598.0, 'old_size': 27.2 * gb});
    expect(converting.headline, 'A new version is being converted, 81%');
    expect(converting.detail, '26 min left. Play gives you the old one, 27.2 GB.');
    expect(converting.part, closeTo(0.819, 0.001));
    expect(v('importing', {'old_size': 27.2 * gb}).detail, 'Radarr hasn’t put it in yet. Play gives you the old one, 27.2 GB.');
    final copying = v('copying', {'percent': 99.97});
    expect(copying.headline, contains('99%'));
    expect(copying.detail, startsWith('Wait'));
    expect(copying.partial && copying.moving, isTrue);
    expect(v('checking', {'size': 34749597899}).headline, 'The new version is here, 32.4 GB');
  });

  test('Ready says since when, and what is missing', () {
    final r = v('ready', {'size': 34749597899, 'percent': null, 'ready_at': DateTime.now().toUtc().toIso8601String(), 'notes': ['no English subtitles']});
    expect(r.headline, 'This is the new version, 32.4 GB');
    expect(r.detail, 'Ready just now. Not everything could be put right: no English subtitles.');
    expect(r.moving, isFalse);
    language.value = 'sv';
    expect(r.headline, startsWith('Det här är den nya versionen, 32,4'));
  });

  test('A state from a newer server is no crash', () => expect(v('failed').line, 'Couldn’t be converted'));
}
