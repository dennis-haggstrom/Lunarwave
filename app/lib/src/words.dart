import 'package:flutter/foundation.dart';

import 'swedish.dart';

// The app speaks English and Swedish. The code says everything in English,
// and tr() gives the words in the language that is chosen.

/// The languages the app can speak, each with its own name for itself.
const appLanguages = {'en': 'English', 'sv': 'Svenska'};

/// The language on the screen now.
final language = ValueNotifier('en');

/// The device's own language, if the app speaks it. Otherwise English.
String get deviceLanguage {
  final wanted = PlatformDispatcher.instance.locale.languageCode;
  return appLanguages.containsKey(wanted) ? wanted : 'en';
}

final _hole = RegExp(r'\{(\d+)(l?)\}');
final _apart = RegExp(r'\|[a-z]+$');

/// [en] in the chosen language, with [values] put in for {0}, {1} and so on.
String tr(String en, [List<Object?> values = const []]) {
  final text = (language.value == 'sv' ? swedish[en] : null) ?? en.replaceFirst(_apart, '');
  if (values.isEmpty) return text;
  return text.replaceAllMapped(_hole, (m) {
    final v = '${values[int.parse(m[1]!)] ?? ''}';
    return m[2] == 'l' ? v.toLowerCase() : v;
  });
}

/// "1 film", "3 films", in the chosen language.
String count(int n, String one, [String? many]) => '$n ${tr(n == 1 ? one : many ?? '${one}s')}';

/// 1.4, or 1,4 in Swedish.
String decimal(num n) => language.value == 'sv' ? n.toStringAsFixed(1).replaceFirst('.', ',') : n.toStringAsFixed(1);

/// 1.25, or 1,25 in Swedish.
String decimal2(num n) {
  final t = n.toStringAsFixed(2).replaceFirst(RegExp(r'0$'), '');
  return language.value == 'sv' ? t.replaceFirst('.', ',') : t;
}

/// A genre as the server names it (in English, from TMDB).
String genreName(String genre) => tr(genre == 'History' ? 'History|genre' : genre);

/// A What's new entry in the chosen language. Entries carry their Swedish
/// words under "sv", and older ones have only English.
Map<String, dynamic> newsWords(Map<String, dynamic> entry) =>
    {...entry, if (language.value == 'sv') ...?(entry['sv'] as Map<String, dynamic>?)};
