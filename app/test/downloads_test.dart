import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/downloads.dart';
import 'package:palantiri/src/rust/api/palantiri.dart';
import 'package:palantiri/src/session.dart';
import 'package:shared_preferences/shared_preferences.dart';

UserInfo person(int id, String name) => UserInfo(id: id, name: name, isAdmin: id == 1, canFilms: true, canShows: true, canLivetv: true);

void main() {
  test('Old downloads go to the grown-ups, and to a child only when alone', () {
    expect(Downloads.firstOwners([{'id': 1}, {'id': 2, 'kid': true}, {'id': 3, 'kid': false}], 2), {1, 3});
    expect(Downloads.firstOwners([{'id': 2, 'kid': true}], 2), {2});
    expect(Downloads.firstOwners([], 4), {4});
  });

  testWidgets('Everyone sees only their own downloads', (t) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.android;
    final deleted = <int>[];
    t.binding.defaultBinaryMessenger.setMockMethodCallHandler(const MethodChannel('palantiri/device'), (c) async {
      if (c.method == 'removeDownload') deleted.add((c.arguments as Map)['id'] as int);
      if (c.method == 'downloads') {
        return [
          for (final id in (c.arguments as Map)['ids'] as List) {'id': id, 'status': 'done', 'bytes': 9, 'total': 9, 'path': '/x/$id.mkv'},
        ];
      }
      return null;
    });
    Map<String, Object> film(int id, {List<int>? owners}) =>
        {'kind': 'movie', 'id': id, 'title': 'Film $id', 'system': id, 'at': id, 'status': 'done', 'path': '/x/$id.mkv', 'total': 9, 'owners': ?owners};
    SharedPreferences.setMockInitialValues({
      'server': 'http://127.0.0.1:1',
      'profiles': jsonEncode([{'id': 1, 'name': 'Parent', 'token': 'a'}, {'id': 2, 'name': 'Child', 'token': 'b', 'kid': true}]),
      'downloads': jsonEncode([film(1), film(2, owners: [2]), film(3, owners: [1, 2]), film(4, owners: [9])]),
      'download_positions': jsonEncode({'movie-1': 70.0}),
    });
    final s = await Session.restore();
    final store = Downloads.instance;
    List<int> seen() => [for (final d in store.all) d.id];

    s.token = 'b';
    s.user = person(2, 'Child');
    await store.load(s);
    expect(seen(), [3, 2]);
    expect(store.of('movie', 1), isNull);

    s.user = person(1, 'Parent');
    expect(seen(), [3, 1]);
    expect(store.positionOf(store.of('movie', 1)!), 70);
    await store.setPosition('movie', 3, 50);
    expect(store.othersBytes, 18);
    expect(store.leftBytes, 9); // 4: its person isn't here any more

    // One removes it: the other still has it, and it starts where they were.
    await store.remove(store.of('movie', 3)!);
    expect(deleted, isEmpty);
    s.user = person(2, 'Child');
    expect(store.positionOf(store.of('movie', 3)!), 0);
    await store.remove(store.of('movie', 3)!);
    expect(deleted, [3]);
    await store.removeLeft();
    expect(deleted, [3, 4]);

    final kept = jsonDecode((await SharedPreferences.getInstance()).getString('downloads')!) as List;
    expect([for (final d in kept) (d['id'], d['owners'])].toString(), '[(1, [1]), (2, [2])]');
    debugDefaultTargetPlatformOverride = null;
  });
}
