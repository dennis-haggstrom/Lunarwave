import 'rust/api/palantiri.dart' show SubtitleInfo;
import 'words.dart';

/// Subtitle languages a person can choose, and how to recognise them in
/// track tags and file names ("sv", "swe", "Swedish", "Svenska" …).
class Lang {
  final String code;
  final String english;
  final List<String> aliases;
  const Lang(this.code, this.english, this.aliases);

  /// Its name in the language of the app.
  String get name => tr(english);
}

const subtitleLanguages = <Lang>[
  Lang('sv', 'Swedish', ['sv', 'swe', 'swedish', 'svenska', 'svensk']),
  Lang('en', 'English', ['en', 'eng', 'english', 'engelska']),
  Lang('no', 'Norwegian', ['no', 'nor', 'nb', 'nob', 'nn', 'nno', 'norwegian', 'norsk', 'norska']),
  Lang('da', 'Danish', ['da', 'dan', 'danish', 'dansk', 'danska']),
  Lang('fi', 'Finnish', ['fi', 'fin', 'finnish', 'suomi', 'finska']),
  Lang('de', 'German', ['de', 'ger', 'deu', 'german', 'deutsch', 'tyska']),
  Lang('fr', 'French', ['fr', 'fre', 'fra', 'french', 'français', 'franska']),
  Lang('es', 'Spanish', ['es', 'spa', 'spanish', 'español', 'spanska']),
];

/// "Off" for null or empty, else the language's name.
String subLangName(String? code) {
  if (code == null || code.isEmpty) return tr('Off');
  for (final l in subtitleLanguages) {
    if (l.code == code) return l.name;
  }
  return code.toUpperCase();
}

/// Whether a track's language tag or title is in [code], which may also be a
/// tag as it stood in another file ("swe").
bool isLanguage(String code, {String? language, String? title}) {
  code = code.toLowerCase().trim();
  final aliases = subtitleLanguages
      .firstWhere((l) => l.code == code || l.aliases.contains(code), orElse: () => Lang(code, code, [code]))
      .aliases;
  final lang = language?.toLowerCase().trim();
  if (lang != null && (aliases.contains(lang) || aliases.contains(lang.split(RegExp(r'[-_]')).first))) return true;
  final words = (title ?? '').toLowerCase().split(RegExp(r'[^a-zà-ÿ]+'));
  return words.any((w) => w.length > 2 && aliases.contains(w));
}

/// Lower is better: the whole film before forced lines only, and text
/// before pictures.
int subtitleRank(SubtitleInfo s) => (s.forced ? 2 : 0) + (s.burn != null ? 1 : 0);

/// Whether a track's codec is a picture one (Blu-ray, DVD, broadcast).
bool isPictureCodec(String? codec) {
  final c = (codec ?? '').toLowerCase();
  return c.contains('pgs') || c.contains('dvd') || c.contains('dvb') || c.contains('vobsub') || c == 'xsub';
}

/// The subtitles to start with in language [want]: the whole film before
/// forced lines only, and text before pictures (those need the server to
/// draw them in). Null when there are none.
SubtitleInfo? bestSubtitle(Iterable<SubtitleInfo> all, String want) {
  SubtitleInfo? best;
  for (final s in all) {
    if (isLanguage(want, language: s.language) && (best == null || subtitleRank(s) < subtitleRank(best))) best = s;
  }
  return best;
}

/// The file next to the film to open it with, when that is what the person's
/// subtitles come from; null when the film has its own text, or only pictures.
SubtitleInfo? sideToOpenWith(Iterable<SubtitleInfo> all, String want) {
  final best = bestSubtitle(all, want);
  if (best == null || best.embedded || best.burn != null) return null;
  final own = all.any((s) => s.embedded && isLanguage(want, language: s.language) && subtitleRank(s) <= subtitleRank(best));
  return own ? null : best;
}

const _flags = {
  'sv': '🇸🇪', 'en': '🇬🇧', 'no': '🇳🇴', 'da': '🇩🇰', 'fi': '🇫🇮', 'de': '🇩🇪', 'fr': '🇫🇷', 'es': '🇪🇸',
};

/// A flag for a track's language tag or title ("swe", "English"…), or ''.
String flagFor({String? language, String? title}) {
  for (final l in subtitleLanguages) {
    if (isLanguage(l.code, language: language, title: title)) return _flags[l.code] ?? '';
  }
  return '';
}

/// The language a track's tag stands for ("swe"), in the app's language.
String trackLanguage(String? tag) {
  if (tag == null || tag.isEmpty || tag == 'und') return tr('Unknown language');
  for (final l in subtitleLanguages) {
    if (isLanguage(l.code, language: tag)) return l.name;
  }
  return tag.toUpperCase();
}
