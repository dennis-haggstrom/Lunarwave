import 'package:material_ui/material_ui.dart';

import '../plain.dart';
import '../device.dart';
import '../rust/api/palantiri.dart';
import '../session.dart';
import 'film_page.dart';
import 'backdrop.dart';
import 'wave.dart';
import 'screen_scale.dart';
import 'theme.dart';
import 'widgets.dart';
import '../words.dart';

/// A film series: its backdrop, and the films in the order they came out.
class CollectionPage extends StatefulWidget {
  final int id;
  final String name;
  const CollectionPage({required this.id, required this.name, super.key});

  @override
  State<CollectionPage> createState() => _CollectionPageState();
}

class _CollectionPageState extends State<CollectionPage> {
  CollectionInfo? _c;
  String? _error;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_c == null && _error == null) _load();
  }

  Future<void> _load() async {
    try {
      final c = await SessionScope.of(context).collection(widget.id);
      if (mounted) setState(() => _c = c);
    } catch (e) {
      if (mounted) setState(() => _error = plain(e));
    }
  }

  Future<void> _open(Film f) async {
    await Navigator.of(context).push(MaterialPageRoute(builder: (_) => FilmPage(film: f)));
    _load();
  }

  @override
  Widget build(BuildContext context) {
    final c = _c;
    final size = MediaQuery.sizeOf(context);
    final wide = size.width > 820;
    final pad = wide ? 56.0 : 22.0;
    // Phones: as many as fit fill the width.
    final room = size.width - pad * 2, across = ((room + 18) / (140 + 18)).floor().clamp(2, 20);
    final pw = Device.isTv ? 128.0 : (wide ? 170.0 : ((room - 18 * (across - 1)) / across).floorToDouble());
    final backdrop = c?.backdropUrl ?? c?.films.firstOrNull?.backdropUrl;
    final watched = c?.films.where((f) => f.watched).length ?? 0;
    return Scaffold(
      body: Backdrop(
        child: Stack(fit: StackFit.expand, children: [
          if (backdrop != null)
            Positioned(
              top: 0,
              left: 0,
              right: 0,
              // (Whole pixels: a part of one stays outside the fade, as a line.)
              height: (size.height * 0.7).floorToDouble(),
              child: ShaderMask(
                shaderCallback: (r) => const SoftFade(
                  begin: Alignment.topCenter,
                  end: Alignment.bottomCenter,
                  colors: [Colors.white, Colors.transparent],
                  stops: [0.3, 1],
                ).createShader(r),
                blendMode: BlendMode.dstIn,
                child: Opacity(opacity: 0.5, child: WideArt(child: Art(backdrop))),
              ),
            ),
          SafeArea(
            child: SingleChildScrollView(
              padding: EdgeInsets.fromLTRB(pad, 12, pad, 40),
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                if (!Device.isTv)
                  IconButton.filledTonal(
                    tooltip: tr('Back'),
                    onPressed: () => Navigator.of(context).pop(),
                    style: IconButton.styleFrom(backgroundColor: Pal.glassHigh),
                    icon: const Icon(Icons.arrow_back_rounded, color: Colors.white),
                  ),
                SizedBox(height: Device.isTv ? size.height * 0.2 : (wide ? size.height * 0.18 : 28)),
                Text(c?.name ?? widget.name,
                    style: TextStyle(fontFamily: 'Outfit', fontSize: wide ? 44 : 30, fontWeight: FontWeight.w600, letterSpacing: -1.1, height: 1.05)),
                const SizedBox(height: 10),
                if (c != null)
                  Text(
                    [
                      count(c.films.length, 'film'),
                      if (watched > 0) watched == c.films.length ? tr('all watched') : tr('{0} watched', [watched]),
                      if (c.films.isNotEmpty && c.films.first.year != null && c.films.last.year != null && c.films.first.year != c.films.last.year)
                        '${c.films.first.year}–${c.films.last.year}',
                    ].join('   ·   '),
                    style: const TextStyle(color: Pal.quiet, fontSize: 15),
                  ),
                const SizedBox(height: 28),
                if (_error != null)
                  Text(_error!, style: const TextStyle(color: Pal.quiet))
                else if (c == null)
                  const SizedBox(height: 200, child: WaveLoader())
                else
                  Wrap(spacing: 18, runSpacing: 22, children: [
                    for (final (i, f) in c.films.indexed)
                      Reveal(
                        index: i,
                        child: PosterCard(film: f, width: pw, autofocus: i == 0 && Device.isTv, onTap: () => _open(f)),
                      ),
                  ]),
              ]),
            ),
          ),
        ]),
      ),
    );
  }
}
