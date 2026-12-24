import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:palantiri/src/swedish.dart';
import 'package:palantiri/src/words.dart';

const _text = r"""(?:'(?:[^'\\]|\\.)*'|"(?:[^"\\]|\\.)*")""";

/// The text a literal in the source stands for.
String _read(String literal) => RegExp(_text)
    .allMatches(literal)
    .map((m) => m[0]!.substring(1, m[0]!.length - 1).replaceAllMapped(RegExp(r'\\(u([0-9a-f]{4})|.)'), (e) {
          if (e[2] != null) return String.fromCharCode(int.parse(e[2]!, radix: 16));
          return e[1] == 'n' ? '\n' : e[1]!;
        }))
    .join();

void main() {
  tearDown(() => language.value = 'en');

  // A new text on the screen needs its Swedish words in swedish.dart.
  test('every text of the app is there in Swedish', () {
    final missing = <String>[];
    var seen = 0;
    void need(String file, String key) {
      seen++;
      if (!swedish.containsKey(key)) missing.add('$file: $key');
    }

    for (final f in Directory('lib').listSync(recursive: true).whereType<File>()) {
      if (!f.path.endsWith('.dart') || f.path.contains('/rust/')) continue;
      final src = f.readAsStringSync();
      for (final m in RegExp('\\btr\\(\\s*((?:$_text\\s*)+)').allMatches(src)) {
        need(f.path, _read(m[1]!));
      }
      for (final m in RegExp("\\btr\\([^'\"()]*\\? ($_text) : ($_text)\\)").allMatches(src)) {
        need(f.path, _read(m[1]!));
        need(f.path, _read(m[2]!));
      }
      for (final m in RegExp("\\bcount\\([^'\"]*?, ($_text)(?:, ($_text))?\\)").allMatches(src)) {
        final one = _read(m[1]!);
        need(f.path, one);
        need(f.path, m[2] == null ? '${one}s' : _read(m[2]!));
      }
    }
    expect(seen, greaterThan(900));
    expect(missing, isEmpty);
  });

  test('both languages put in the same values', () {
    Set<String> holes(String s) => {for (final m in RegExp(r'\{(\d+)l?\}').allMatches(s)) m[1]!};
    for (final e in swedish.entries) {
      expect(holes(e.value), holes(e.key), reason: e.key);
    }
  });

  test('says it in the chosen language', () {
    expect(tr('Up to 7'), 'Up to 7');
    expect(tr('May|full'), 'May');
    expect(tr('{0} {1}|day', [3, tr('May|full')]), '3 May');
    expect(count(1, 'film'), '1 film');
    expect(count(2, 'person', 'people'), '2 people');
    language.value = 'sv';
    expect(tr('Up to 7'), 'Upp till 7');
    expect(tr('{0} {1}|day', [3, tr('May|full')]), '3 maj');
    expect(tr('{0} subtitles start on whenever there are some.', [tr('Swedish')]), 'Undertexter på svenska slås på när de finns.');
    expect(count(2, 'film'), '2 filmer');
    expect(genreName('History'), 'Historia');
    expect(genreName('Something new'), 'Something new');
    expect(decimal(1.4), '1,4');
    // A title with a hole in it stays as it is.
    expect(tr('Remove {0}?', ['{1}']), 'Ta bort {1}?');
    expect(newsWords({'title': 'New', 'items': ['a'], 'sv': {'title': 'Nytt', 'items': ['b']}})['title'], 'Nytt');
    expect(newsWords({'title': 'New', 'items': ['a']})['title'], 'New');
  });

  testWidgets('dialogs and menus of the system speak it too', (t) async {
    late BuildContext c;
    await t.pumpWidget(MaterialApp(
      locale: const Locale('sv'),
      supportedLocales: [for (final l in appLanguages.keys) Locale(l)],
      localizationsDelegates: GlobalMaterialLocalizations.delegates,
      home: Builder(builder: (context) {
        c = context;
        return const SizedBox();
      }),
    ));
    expect(MaterialLocalizations.of(c).copyButtonLabel, 'Kopiera');
  });
}
