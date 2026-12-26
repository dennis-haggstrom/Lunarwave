import 'package:material_ui/material_ui.dart';

import '../release.dart';
import '../rust/api/palantiri.dart';
import '../session.dart';
import '../words.dart';
import 'theme.dart';
import 'widgets.dart';

/// "Coming up": episodes of the shows this person follows and the films and
/// shows that were asked for, day by day.
class ComingPage extends StatelessWidget {
  final ReleaseCalendar calendar;
  final void Function(bool isShow, int libraryId) onOpen;
  const ComingPage({required this.calendar, required this.onOpen, super.key});

  String _day(DateTime d) {
    final away = DateTime.utc(d.year, d.month, d.day).difference(DateTime.utc(calendar.today.year, calendar.today.month, calendar.today.day)).inDays;
    if (away == 0) return tr('Today');
    if (away == 1) return tr('Tomorrow');
    if (away == -1) return tr('Yesterday');
    final days = [tr('Monday'), tr('Tuesday'), tr('Wednesday'), tr('Thursday'), tr('Friday'), tr('Saturday'), tr('Sunday')];
    return '${days[d.weekday - 1]} ${dayName(d)}';
  }

  @override
  Widget build(BuildContext context) {
    final width = MediaQuery.sizeOf(context).width;
    final pad = width > 900 ? 56.0 : 22.0;
    final base = serverBase(baseUrl: SessionScope.of(context).serverUrl);
    final list = calendar.entries;
    return Scaffold(
      backgroundColor: Colors.black,
      body: SafeArea(
        child: ListView(padding: EdgeInsets.fromLTRB(pad, 18, pad, 48), children: [
          Row(children: [
            IconButton(tooltip: tr('Back'), autofocus: list.isEmpty, onPressed: () => Navigator.of(context).maybePop(), icon: const Icon(Icons.arrow_back_rounded)),
            const SizedBox(width: 10),
            Expanded(
              child: Text(tr('Coming up'), style: TextStyle(fontFamily: 'Outfit', fontSize: pageTitleSize(context), fontWeight: FontWeight.w600, letterSpacing: -0.3)),
            ),
          ]),
          const SizedBox(height: 6),
          Text(tr('Episodes of the shows you follow, and what has been asked for.'), style: const TextStyle(color: Pal.quiet, fontSize: 14.5)),
          if (list.isEmpty)
            Padding(
              padding: const EdgeInsets.only(top: 40),
              child: Text(tr('Nothing with a date right now. Follow a show and its episodes are listed here.'), style: const TextStyle(color: Pal.quiet, fontSize: 15)),
            ),
          for (final (i, e) in list.indexed) ...[
            if (i == 0 || list[i - 1].date != e.date)
              Padding(
                padding: const EdgeInsets.fromLTRB(4, 26, 4, 10),
                child: Text(_day(e.date), style: const TextStyle(fontFamily: 'Outfit', fontSize: 18, fontWeight: FontWeight.w600)),
              ),
            Align(
              alignment: Alignment.centerLeft,
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 760),
                child: Padding(
                  padding: const EdgeInsets.only(bottom: 8),
                  child: Lift(
                    radius: 18,
                    grow: 1.015,
                    autofocus: i == 0,
                    label: '${e.title}, ${e.detail}, ${_day(e.date)}',
                    onTap: () {
                      if (e.showId != null) onOpen(true, e.showId!);
                    },
                    child: ColoredBox(
                      color: Pal.glass,
                      child: Padding(
                        padding: const EdgeInsets.all(12),
                        child: Row(children: [
                          ClipRRect(
                            borderRadius: BorderRadius.circular(10),
                            child: SizedBox(
                              width: 44,
                              height: 66,
                              child: Art(e.posterUrl == null ? null : '$base${e.posterUrl}', icon: e.what == 'episode' ? Icons.tv_rounded : Icons.movie_outlined),
                            ),
                          ),
                          const SizedBox(width: 16),
                          Expanded(
                            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                              Text(e.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w600)),
                              const SizedBox(height: 3),
                              Text(e.detail, maxLines: 2, overflow: TextOverflow.ellipsis, style: const TextStyle(color: Pal.quiet, fontSize: 13.5)),
                            ]),
                          ),
                        ]),
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ],
        ]),
      ),
    );
  }
}
