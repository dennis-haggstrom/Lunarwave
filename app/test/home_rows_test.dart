import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/home_rows.dart';
import 'package:palantiri/src/ui/letters.dart';

void main() {
  test('Home rows: the chosen order, and new rows where they belong', () {
    expect(HomeRows.arrange(const []), HomeRows.all);
    final mine = HomeRows.arrange(const ['recent', 'continue', 'gone']);
    expect(mine.length, HomeRows.all.length);
    expect(mine.first, 'recent');
    // "New shows" follows the films as always, the rest what came before it.
    expect(mine[1], 'newshows');
    expect(mine.indexOf('nextup'), mine.indexOf('continue') + 1);
  });

  test('letters: first place of each, digits together, accents as letters', () {
    expect(lettersOf(['10 Lives', '21', 'Alien', 'arrival', 'Émile', 'Heat', 'Ärtor', 'Åsa', 'Öl']),
        [('#', 0), ('A', 2), ('E', 4), ('H', 5), ('Ä', 6), ('Å', 7), ('Ö', 8)]);
  });
}
