import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/rust/api/palantiri.dart';
import 'package:palantiri/src/sub_look.dart';
import 'package:palantiri/src/tv_home.dart';

void main() {
  test('the home screen row holds what this person is watching', () {
    final home = HomeView(
      nextUp: [
        const EpisodeInfo(id: 7, showId: 1, showTitle: 'A show', season: 2, episode: 3, title: 'Third', positionSecs: 0, watched: false, runtimeMin: 50),
      ],
      continueWatching: [
        Film(id: 12, title: 'A film', positionSecs: 61.5, durationSecs: 7200, watched: false, sizeBytes: 0, backdropUrl: 'https://x/images/b.jpg'),
      ],
      newShows: const [],
      showCount: 1,
      spotlight: const [],
      recentlyAdded: const [],
      shelves: const [],
      filmCount: 1,
      collections: const [],
    );
    final rows = TvHome.rows(home, 4);
    expect(rows.map((r) => r['key']), ['episode/7/4', 'movie/12/4']);
    expect(rows[0]['length'], 3000000);
    expect(rows[1]['pos'], 61500);
    expect(rows[1]['image'], contains('w=640'));
    expect(TvHome.pressed('movie/12/4', 4), (MediaKind.movie, 12));
    // Someone else's, or nothing of ours.
    expect(TvHome.pressed('movie/12/4', 5), isNull);
    expect(TvHome.pressed(null, 4), isNull);
    expect(TvHome.pressed('movie/x/4', 4), isNull);
  });

  test('how subtitles look', () {
    expect(SubLook.parse(null).toString(), 'normal,white,none');
    expect(SubLook.parse('large,yellow,shade').toString(), 'large,yellow,shade');
    expect(SubLook.parse('large,pink,shade').color, 'white');
    expect(const SubLook().style.backgroundColor, isNull);
    expect(SubLook.css(const SubLook(back: 'shade').behind), '#00000080');
    expect(SubLook.css(const SubLook(color: 'yellow').ink), '#FFE066FF');
  });
}
