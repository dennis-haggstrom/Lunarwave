import 'package:material_ui/material_ui.dart';

import '../device.dart';
import '../mine.dart';
import '../rust/api/palantiri.dart';
import '../session.dart';
import '../words.dart';
import 'theme.dart';

/// Which films and shows have Dolby Vision and Atmos. The server looks into
/// the files in its own time and tells here what it has found.
class Formats {
  static final films = (vision: <int>{}, atmos: <int>{}), shows = (vision: <int>{}, atmos: <int>{});

  static Future<void> load(Session s) async {
    try {
      final r = await callServer(s, 'GET', '/api/library/formats') as Map<String, dynamic>;
      void fill(({Set<int> vision, Set<int> atmos}) to, Map<String, dynamic> from) {
        to.vision
          ..clear()
          ..addAll((from['vision'] as List).cast<int>());
        to.atmos
          ..clear()
          ..addAll((from['atmos'] as List).cast<int>());
      }

      fill(films, r['films'] as Map<String, dynamic>);
      fill(shows, r['shows'] as Map<String, dynamic>);
    } catch (_) {} // an older server, or away: what was known stays
  }
}

/// How long a film may be, in the filter.
enum FilmLength { any, short, normal, long }

/// What Films or Shows is narrowed down to.
class LibraryFilter {
  final bool shows;
  LibraryFilter({required this.shows});

  final Set<String> kinds = {};
  FilmLength length = FilmLength.any;
  bool unwatched = false, mine = false, vision = false, atmos = false;

  /// How many choices are made, for the button.
  int get on => kinds.length + (length == FilmLength.any ? 0 : 1) + [unwatched, mine, vision, atmos].where((x) => x).length;

  void clear() {
    kinds.clear();
    length = FilmLength.any;
    unwatched = mine = vision = atmos = false;
  }

  bool _fits(int id, String? genres, bool watched) {
    final f = shows ? Formats.shows : Formats.films;
    return (kinds.isEmpty || (genres ?? '').split(', ').any(kinds.contains)) &&
        (!unwatched || !watched) &&
        (!mine || Mine.instance.inList(shows ? 'show' : 'movie', id)) &&
        (!vision || f.vision.contains(id)) &&
        (!atmos || f.atmos.contains(id));
  }

  bool film(Film f) {
    final min = f.runtimeMin ?? 0;
    return _fits(f.id, f.genres, f.watched) &&
        switch (length) {
          FilmLength.any => true,
          FilmLength.short => min > 0 && min <= 90,
          FilmLength.normal => min > 0 && min <= 120,
          FilmLength.long => min > 120,
        };
  }

  bool show(ShowInfo s) => _fits(s.id, s.genres, s.episodeCount > 0 && s.watchedCount >= s.episodeCount);
}

/// The kinds there are in [all] ("Drama, Crime" each), by their name in the
/// chosen language.
List<String> kindsIn(Iterable<String?> all) {
  final found = {for (final g in all) ...?g?.split(', ').where((x) => x.isNotEmpty)}.toList();
  return found..sort((a, b) => genreName(a).compareTo(genreName(b)));
}

/// "Filter", or "Filter · 2" in white while something is chosen.
class FilterButton extends StatelessWidget {
  final int on;
  final VoidCallback onTap;
  const FilterButton({required this.on, required this.onTap, super.key});

  @override
  Widget build(BuildContext context) => FilledButton.icon(
        style: withFocusRing(FilledButton.styleFrom(
          minimumSize: const Size(0, 40),
          padding: const EdgeInsets.symmetric(horizontal: 16),
          backgroundColor: on > 0 ? Colors.white : Pal.glass,
          foregroundColor: on > 0 ? Colors.black : Colors.white,
          textStyle: const TextStyle(fontWeight: FontWeight.w600, fontSize: 14.5, fontFamily: 'Inter'),
        )),
        onPressed: onTap,
        icon: const Icon(Icons.tune_rounded, size: 19),
        label: Text(on > 0 ? '${tr('Filter')} · $on' : tr('Filter')),
      );
}

/// The choices: a sheet from the bottom on phones, a box elsewhere. What is
/// behind changes at once ([onChanged]).
Future<void> openFilter(
  BuildContext context, {
  required LibraryFilter filter,
  required Future<void> formats,
  required List<String> kinds,
  required String Function() sort,
  required ValueChanged<String> onSort,
  required int Function() left,
  required VoidCallback onChanged,
}) {
  Widget body(BuildContext ctx, bool sheet) => _FilterChoices(filter: filter, formats: formats, kinds: kinds, sort: sort, onSort: onSort, left: left, onChanged: onChanged, sheet: sheet);
  final phone = !Device.isTv && MediaQuery.sizeOf(context).width < 700;
  return phone
      ? showModalBottomSheet<void>(
          context: context,
          isScrollControlled: true,
          useSafeArea: true,
          showDragHandle: true,
          backgroundColor: Pal.panel,
          builder: (ctx) => body(ctx, true),
        )
      : showDialog<void>(
          context: context,
          builder: (ctx) => Dialog(
            insetPadding: const EdgeInsets.symmetric(horizontal: 40, vertical: 24),
            child: ConstrainedBox(constraints: const BoxConstraints(maxWidth: 620), child: Padding(padding: const EdgeInsets.only(top: 24), child: body(ctx, false))),
          ),
        );
}

class _FilterChoices extends StatefulWidget {
  final LibraryFilter filter;
  final Future<void> formats;
  final List<String> kinds;
  final String Function() sort;
  final ValueChanged<String> onSort;
  final int Function() left;
  final VoidCallback onChanged;
  final bool sheet;
  const _FilterChoices({required this.filter, required this.formats, required this.kinds, required this.sort, required this.onSort, required this.left, required this.onChanged, required this.sheet});

  @override
  State<_FilterChoices> createState() => _FilterChoicesState();
}

class _FilterChoicesState extends State<_FilterChoices> {
  @override
  void initState() {
    super.initState();
    widget.formats.then((_) {
      if (mounted) setState(() {});
    });
  }

  void _set(VoidCallback change) {
    setState(change);
    widget.onChanged();
  }

  Widget _chip(String label, bool on, VoidCallback change, {bool autofocus = false}) =>
      ChoiceChip(label: Text(label), selected: on, autofocus: autofocus && Device.isTv, onSelected: (_) => _set(change));

  Widget _part(String title, List<Widget> chips) => Padding(
        padding: const EdgeInsets.only(bottom: 18),
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text(title, style: const TextStyle(fontSize: 13.5, color: Pal.quiet, fontWeight: FontWeight.w500)),
          const SizedBox(height: 8),
          Wrap(spacing: 8, runSpacing: 8, children: chips),
        ]),
      );

  @override
  Widget build(BuildContext context) {
    final f = widget.filter;
    final formats = f.shows ? Formats.shows : Formats.films;
    final sort = widget.sort();
    final n = widget.left();
    final pad = widget.sheet ? 22.0 : 28.0;
    return Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      Padding(
        padding: EdgeInsets.fromLTRB(pad, 0, pad - 10, 8),
        child: Row(children: [
          Expanded(child: Text(tr('Filter'), style: const TextStyle(fontFamily: 'Outfit', fontSize: 24, fontWeight: FontWeight.w600, letterSpacing: -0.3))),
          TextButton(onPressed: f.on == 0 ? null : () => _set(f.clear), child: Text(tr('Clear'))),
        ]),
      ),
      Flexible(
        child: SingleChildScrollView(
          padding: EdgeInsets.symmetric(horizontal: pad),
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            _part(tr('Order'), [
              for (final (i, (id, name)) in [('title', 'A–Z'), ('added', tr('New')), ('year', tr('Year'))].indexed)
                _chip(name, sort == id, () => widget.onSort(id), autofocus: i == 0),
            ]),
            _part(tr('Only show'), [
              _chip(tr('Not watched'), f.unwatched, () => f.unwatched = !f.unwatched),
              _chip(tr('My list'), f.mine, () => f.mine = !f.mine),
              if (formats.vision.isNotEmpty || f.vision) _chip('Dolby Vision', f.vision, () => f.vision = !f.vision),
              if (formats.atmos.isNotEmpty || f.atmos) _chip('Dolby Atmos', f.atmos, () => f.atmos = !f.atmos),
            ]),
            if (!f.shows)
              _part(tr('Length'), [
                for (final (l, name) in [(FilmLength.short, tr('Under 1 h 30')), (FilmLength.normal, tr('Under 2 h')), (FilmLength.long, tr('Over 2 h'))])
                  _chip(name, f.length == l, () => f.length = f.length == l ? FilmLength.any : l),
              ]),
            if (widget.kinds.isNotEmpty)
              _part(tr('Kind'), [
                for (final k in widget.kinds) _chip(genreName(k), f.kinds.contains(k), () => f.kinds.contains(k) ? f.kinds.remove(k) : f.kinds.add(k)),
              ]),
          ]),
        ),
      ),
      SafeArea(
        top: false,
        child: Padding(
          padding: EdgeInsets.fromLTRB(pad, 10, pad, widget.sheet ? 14 : 22),
          child: FilledButton(
            onPressed: () => Navigator.pop(context),
            child: Text(n == 0 ? tr('Nothing fits all of that') : tr('Show {0}', [count(n, f.shows ? 'show' : 'film')])),
          ),
        ),
      ),
    ]);
  }
}
