import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/server_update.dart';
import 'package:palantiri/src/ui/server_parts.dart';

Map<String, dynamic> answer({int image = 235, String phase = '', int percent = 0, String? error, bool trying = false, Map<String, dynamic>? last}) => {
      'image': image,
      'update': {'phase': phase, 'percent': percent, 'to': 236, 'error': error},
      'trying': trying,
      'last': last,
    };

Map<String, dynamic> outcome({required bool ok, bool back = false, String at = '2026-12-24T15:00:00Z'}) =>
    {'from': 235, 'to': 236, 'back': back, 'ok': ok, 'message': 'it stopped', 'at': at};

void main() {
  final t = DateTime(2026, 12, 24, 16);

  test('An update from download to running', () {
    final w = UpdateWatch(answer(), now: t);
    w.see(answer(phase: 'downloading', percent: 50), now: t);
    expect(w.text, 'Downloading version 236: 50%');
    expect(w.progress, closeTo(0.4, 0.001));
    w.see(null, now: t.add(const Duration(seconds: 20)));
    expect(w.text, 'The server is restarting…');
    w.see(answer(image: 236, trying: true), now: t.add(const Duration(minutes: 1)));
    expect(w.done, isFalse);
    w.see(answer(image: 236, last: outcome(ok: true)), now: t.add(const Duration(minutes: 2)));
    expect(w.done, isTrue);
    expect(w.title, 'Updated to version 236');
  });

  test('An update that did not work says the old version is back', () {
    final w = UpdateWatch(answer(), now: t)..see(answer(last: outcome(ok: false)), now: t);
    expect(w.title, 'Still on version 235');
    expect(w.text, contains('it stopped'));
  });

  test('What an earlier try said does not end the new one', () {
    final old = outcome(ok: false, at: '2026-12-23T10:00:00Z');
    final w = UpdateWatch(answer(error: 'no room', last: old), now: t);
    expect(w.done, isFalse);
    w.see(answer(phase: 'downloading', percent: 1, last: old), now: t);
    expect(w.done, isFalse);
    w.see(answer(error: 'the download broke', last: old), now: t);
    expect(w.title, 'Not updated');
  });

  test('Opened in the middle of an update', () {
    final v = answer(phase: 'checking');
    expect(UpdateWatch.busy(v), isTrue);
    expect(UpdateWatch(v, now: t).text, 'Checking version 236…');
    expect(UpdateWatch.busy(answer()), isFalse);
  });

  test('A server that stays away says where to look', () {
    final w = UpdateWatch(answer(), now: t)..see(null, now: t);
    w.see(null, now: t.add(const Duration(minutes: 8)));
    expect(w.text, contains('Unraid'));
    expect(w.done, isFalse);
  });

  test('Sizes and times in words', () {
    expect(sizeText(0), '0 B');
    expect(sizeText(1536), '2 KB');
    expect(sizeText(5.5 * 1024 * 1024 * 1024), '5.5 GB');
    expect(spanText(59), '59 s');
    expect(spanText(3 * 3600 + 120), '3 h 2 min');
    expect(spanText(86400 * 2 + 3600), '2 days 1 h');
    final now = DateTime.utc(2026, 12, 24, 16);
    expect(agoText('2026-12-24T15:59:40Z', now), 'just now');
    expect(agoText('2026-12-24T13:00:00Z', now), '3 h ago');
    expect(agoText('2026-12-23T13:00:00Z', now), 'yesterday');
    expect(agoText(null, now), '');
  });
}
