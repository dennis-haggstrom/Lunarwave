import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/languages.dart';
import 'package:palantiri/src/session.dart';

void main() {
  test('recognises subtitle languages', () {
    expect(isLanguage('sv', language: 'swe'), isTrue);
    expect(isLanguage('sv', language: 'sv-SE'), isTrue);
    expect(isLanguage('sv', title: 'Svenska (forced)'), isTrue);
    expect(isLanguage('sv', language: 'eng'), isFalse);
    expect(isLanguage('en', language: 'eng', title: 'English SDH'), isTrue);
    // What was picked is kept as that file's own tag; the next one may say it another way.
    expect(isLanguage('swe', language: 'sv'), isTrue);
    expect(isLanguage('Swedish', language: 'swe'), isTrue);
    expect(isLanguage('swe', language: 'eng'), isFalse);
    expect(subLangName(''), 'Off');
  });

  test('server addresses', () {
    expect(Session.normalise('192.168.1.10'), 'http://192.168.1.10:8420');
    expect(Session.normalise('media.palantíri.se'), 'https://media.palantíri.se');
    expect(Session.normalise('https://media.palantíri.se/'), 'https://media.palantíri.se');
    expect(Session.normalise('http://192.168.1.10:8420'), 'http://192.168.1.10:8420');
    expect(Session.normalise('tower'), 'http://tower:8420');
  });

  test('a device follows the server to its new address', () {
    const old = 'https://media.palantíri.se', now = 'https://lunarwave.se';
    expect(Session.movedTo(old, now), now);
    expect(Session.movedTo('https://media.xn--palantri-h2a.se', now), now);
    expect(Session.movedTo(old, 'lunarwave.se'), now);
    // Only from the old address, only to a new one, and never to plain http.
    expect(Session.movedTo('http://192.168.1.10:8420', now), isNull);
    expect(Session.movedTo('https://someone.example', now), isNull);
    expect(Session.movedTo(now, now), isNull);
    expect(Session.movedTo(old, old), isNull);
    expect(Session.movedTo(old, 'http://192.168.1.10:8420'), isNull);
    expect(Session.movedTo(old, ''), isNull);
  });
}
