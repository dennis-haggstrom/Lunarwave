import 'package:material_ui/material_ui.dart';

import '../plain.dart';
import '../mine.dart';
import '../rust/api/palantiri.dart';
import '../session.dart';
import 'backdrop.dart';
import 'theme.dart';
import 'widgets.dart';
import '../words.dart';

/// "Your year in Lunarwave": hours, top films and shows, the actor seen
/// most, the busiest month. From the server's watch log.
class YearPage extends StatefulWidget {
  const YearPage({super.key});
  @override
  State<YearPage> createState() => _YearPageState();
}

class _YearPageState extends State<YearPage> {
  Map<String, dynamic>? _y;
  String? _error;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_y == null && _error == null) {
      callServer(SessionScope.of(context), 'GET', '/api/me/year').then((r) {
        if (mounted) setState(() => _y = r as Map<String, dynamic>);
      }).catchError((e) {
        if (mounted) setState(() => _error = plain(e as Object));
      });
    }
  }

  static List<String> get _months => [tr('January'), tr('February'), tr('March'), tr('April'), tr('May|full'), tr('June'), tr('July'), tr('August'), tr('September'), tr('October'), tr('November'), tr('December')];

  String _month(String? m) {
    final n = int.tryParse((m ?? '').split('-').elementAtOrNull(1) ?? '');
    return n == null ? '' : _months[n - 1];
  }

  String _day(String? d) {
    final p = (d ?? '').split('-');
    if (p.length < 3) return '';
    return tr('{0} {1}|day', [int.parse(p[2]), _months[int.parse(p[1]) - 1]]);
  }

  String _hours(num h) => h >= 10 ? '${h.round()}' : decimal(h);

  @override
  Widget build(BuildContext context) {
    final s = SessionScope.of(context);
    final y = _y;
    final base = serverBase(baseUrl: s.serverUrl);
    Widget stat(String big, String small) => Container(
          width: 200,
          padding: const EdgeInsets.all(18),
          decoration: BoxDecoration(color: Pal.glass, borderRadius: BorderRadius.circular(Pal.radius)),
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            SizedBox(
              height: 46,
              child: FittedBox(
                fit: BoxFit.scaleDown,
                alignment: Alignment.centerLeft,
                child: Text(big, maxLines: 1, style: const TextStyle(fontFamily: 'Outfit', fontSize: 38, fontWeight: FontWeight.w600, color: Color(0xFFE8CF95), letterSpacing: -1)),
              ),
            ),
            const SizedBox(height: 4),
            Text(small, style: const TextStyle(color: Pal.quiet, fontSize: 14)),
          ]),
        );
    Widget tops(String title, List items) => Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text(title, style: const TextStyle(fontFamily: 'Outfit', fontSize: 20, fontWeight: FontWeight.w600)),
          const SizedBox(height: 12),
          SizedBox(
            height: 230,
            child: ListView(scrollDirection: Axis.horizontal, children: [
              for (final (i, t) in items.indexed)
                Focus(
                  canRequestFocus: true,
                  child: Padding(
                    padding: const EdgeInsets.only(right: 14),
                    child: SizedBox(
                      width: 120,
                      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                        ClipRRect(
                          borderRadius: BorderRadius.circular(10),
                          child: SizedBox(
                            width: 120,
                            height: 180,
                            child: t['poster_url'] == null
                                ? const ColoredBox(color: Pal.glass)
                                : netImage('$base${t['poster_url']}', width: 240, fallback: const ColoredBox(color: Pal.glass)),
                          ),
                        ),
                        const SizedBox(height: 6),
                        Text('${i + 1}. ${t['title']}', maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontWeight: FontWeight.w600)),
                        Text('${_hours(t['hours'] as num)} h', style: const TextStyle(color: Pal.quiet, fontSize: 12.5)),
                      ]),
                    ),
                  ),
                ),
            ]),
          ),
          const SizedBox(height: 26),
        ]);
    return Scaffold(
      backgroundColor: Pal.black,
      body: Backdrop(
        child: SafeArea(
          child: ListView(padding: const EdgeInsets.fromLTRB(28, 16, 28, 40), children: [
            Row(children: [
              IconButton(autofocus: true, tooltip: tr('Back'), onPressed: () => Navigator.pop(context), icon: const Icon(Icons.arrow_back_rounded)),
            ]),
            const SizedBox(height: 10),
            Text(tr('Your {0} in Lunarwave', [y?['year'] ?? DateTime.now().year]),
                style: const TextStyle(fontFamily: 'Outfit', fontSize: 34, fontWeight: FontWeight.w600, letterSpacing: -0.8)),
            const SizedBox(height: 24),
            if (_error != null)
              Text(_error!, style: const TextStyle(color: Pal.amber))
            else if (y == null)
              const Padding(padding: EdgeInsets.all(40), child: Center(child: CircularProgressIndicator()))
            else if ((y['hours'] as num) < 0.2)
              Text(tr('Nothing watched yet this year. Your summary fills in as you watch.'), style: TextStyle(color: Pal.quiet, fontSize: 16))
            else ...[
              Wrap(spacing: 14, runSpacing: 14, children: [
                stat(_hours(y['hours'] as num), tr('hours watched')),
                stat('${y['films']}', tr(y['films'] == 1 ? 'film' : 'films')),
                stat('${y['episodes']}', tr(y['episodes'] == 1 ? 'episode' : 'episodes')),
                stat('${y['days']}', tr('days with something on')),
              ]),
              const SizedBox(height: 22),
              Wrap(spacing: 14, runSpacing: 14, children: [
                if (y['busiest_month'] != null) stat(_month(y['busiest_month'] as String?), tr('your busiest month')),
                if (y['longest_day'] != null)
                  stat(_day(y['longest_day'] as String?), tr('{0} hours on your longest day', [_hours(y['longest_day_hours'] as num)])),
                if (y['top_genre'] != null) stat(genreName('${y['top_genre']}'), tr('your genre')),
              ]),
              const SizedBox(height: 30),
              if ((y['top_films'] as List).isNotEmpty) tops(tr('Your top films'), y['top_films'] as List),
              if ((y['top_shows'] as List).isNotEmpty) tops(tr('Your top shows'), y['top_shows'] as List),
              if (y['actor'] case final Map a)
                Row(children: [
                  ClipOval(
                    child: SizedBox(
                      width: 84,
                      height: 84,
                      child: a['photo_url'] == null
                          ? const ColoredBox(color: Pal.glass)
                          : netImage('$base${a['photo_url']}', width: 168, fallback: const ColoredBox(color: Pal.glass)),
                    ),
                  ),
                  const SizedBox(width: 18),
                  Expanded(
                    child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                      Text(tr('Seen the most'), style: TextStyle(color: Pal.quiet)),
                      Text('${a['name']}', style: const TextStyle(fontFamily: 'Outfit', fontSize: 22, fontWeight: FontWeight.w600)),
                      Text(tr('in {0} of your films', [a['films']]), style: const TextStyle(color: Pal.quiet)),
                    ]),
                  ),
                ]),
            ],
          ]),
        ),
      ),
    );
  }
}
