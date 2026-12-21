import 'package:material_ui/material_ui.dart';

import '../rust/api/palantiri.dart';
import '../session.dart';
import 'collection_page.dart';
import '../downloads.dart';
import 'downloads_ui.dart';
import 'player.dart';
import 'stone.dart';
import 'theme.dart';
import 'widgets.dart';

class FilmPage extends StatefulWidget {
  final Film film;
  const FilmPage({required this.film, super.key});

  @override
  State<FilmPage> createState() => _FilmPageState();
}

class _FilmPageState extends State<FilmPage> {
  late Film _film = widget.film;

  Future<void> _reload() async {
    try {
      final f = await SessionScope.of(context).film(_film.id);
      if (mounted) setState(() => _film = f);
    } catch (_) {}
  }

  Future<void> _play({required bool resume}) async {
    await Navigator.of(context).push(MaterialPageRoute(builder: (_) => PlayerPage(item: Playable.film(_film), resume: resume)));
    _reload();
  }

  Future<void> _toggleWatched() async {
    await SessionScope.of(context).setWatched(_film.id, !_film.watched);
    _reload();
  }

  @override
  Widget build(BuildContext context) {
    final f = _film;
    final size = MediaQuery.sizeOf(context);
    final wide = size.width > 820;
    final resume = f.positionSecs > 0 && !f.watched;
    final facts = [
      if (f.year != null) '${f.year}',
      if (f.runtimeMin != null) '${f.runtimeMin! ~/ 60 > 0 ? '${f.runtimeMin! ~/ 60} h ' : ''}${f.runtimeMin! % 60} min',
      if (f.rating != null && f.rating! > 0) '★ ${f.rating!.toStringAsFixed(1)}',
    ].join('   ·   ');

    final info = Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(f.title, style: TextStyle(fontSize: wide ? 48 : 34, fontWeight: FontWeight.w700, letterSpacing: -1.2, height: 1.05)),
        const SizedBox(height: 12),
        if (facts.isNotEmpty || f.certification != null)
          Wrap(spacing: 14, crossAxisAlignment: WrapCrossAlignment.center, children: [
            if (f.certification != null) RatingBadge(f.certification!),
            if (facts.isNotEmpty) Text(facts, style: const TextStyle(color: Pal.quiet, fontSize: 15)),
          ]),
        if (f.genres != null) ...[
          const SizedBox(height: 14),
          Wrap(spacing: 8, runSpacing: 8, children: [
            for (final g in f.genres!.split(', '))
              Container(
                padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 7),
                decoration: BoxDecoration(color: Pal.glass, borderRadius: BorderRadius.circular(40)),
                child: Text(g, style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w500)),
              ),
          ]),
        ],
        if (f.tagline != null) ...[
          const SizedBox(height: 20),
          Text(f.tagline!, style: const TextStyle(fontSize: 17, fontStyle: FontStyle.italic, color: Color(0xFFCFCFD6))),
        ],
        if (f.overview != null) ...[
          const SizedBox(height: 14),
          ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 640),
            child: Text(f.overview!, style: const TextStyle(fontSize: 16, height: 1.55, color: Color(0xFFD5D5DB))),
          ),
        ],
        const SizedBox(height: 28),
        Wrap(spacing: 12, runSpacing: 12, children: [
          FilledButton.icon(
            autofocus: true,
            onPressed: () => _play(resume: resume),
            icon: const Icon(Icons.play_arrow_rounded, size: 26),
            label: Text(resume ? 'Resume from ${_clock(f.positionSecs)}' : 'Play'),
          ),
          if (resume) OutlinedButton(onPressed: () => _play(resume: false), child: const Text('From the start')),
          OutlinedButton.icon(
            onPressed: _toggleWatched,
            icon: Icon(f.watched ? Icons.check_circle_rounded : Icons.check_circle_outline_rounded),
            label: Text(f.watched ? 'Watched' : 'Mark watched'),
          ),
          if (Downloads.supported) FilmDownloadButton(film: f),
          if (f.trailer != null)
            OutlinedButton.icon(
              onPressed: () => openTrailer(context, f.trailer!),
              icon: const Icon(Icons.smart_display_outlined),
              label: const Text('Trailer'),
            ),
          if (f.collectionId != null)
            OutlinedButton.icon(
              onPressed: () => Navigator.of(context).push(MaterialPageRoute(
                  builder: (_) => CollectionPage(id: f.collectionId!, name: f.collectionName ?? 'Collection'))),
              icon: const Icon(Icons.collections_bookmark_outlined),
              label: Text(f.collectionName ?? 'Collection', overflow: TextOverflow.ellipsis),
            ),
        ]),
      ],
    );

    return Scaffold(
      body: Backdrop(
        child: Stack(children: [
          if (f.backdropUrl != null)
            Positioned(
              top: 0,
              left: 0,
              right: 0,
              height: size.height * 0.75,
              child: ShaderMask(
                shaderCallback: (r) => const LinearGradient(
                  begin: Alignment.topCenter,
                  end: Alignment.bottomCenter,
                  colors: [Colors.white, Colors.transparent],
                  stops: [0.35, 1],
                ).createShader(r),
                blendMode: BlendMode.dstIn,
                child: Opacity(opacity: 0.55, child: Poster(f, wide: true, label: false)),
              ),
            ),
          SafeArea(
            child: SingleChildScrollView(
              padding: EdgeInsets.fromLTRB(wide ? 56 : 22, 12, wide ? 56 : 22, 40),
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                IconButton.filledTonal(
                  onPressed: () => Navigator.of(context).pop(),
                  style: IconButton.styleFrom(backgroundColor: Pal.glassHigh),
                  icon: const Icon(Icons.arrow_back_rounded, color: Colors.white),
                ),
                SizedBox(height: wide ? size.height * 0.16 : 24),
                Reveal(
                  index: 0,
                  child: wide
                      ? Row(crossAxisAlignment: CrossAxisAlignment.end, children: [
                          SizedBox(
                            width: 240,
                            child: AspectRatio(
                              aspectRatio: 2 / 3,
                              child: Container(
                                decoration: BoxDecoration(
                                  borderRadius: BorderRadius.circular(20),
                                  boxShadow: const [BoxShadow(color: Colors.black87, blurRadius: 40, offset: Offset(0, 20))],
                                ),
                                child: ClipRRect(borderRadius: BorderRadius.circular(20), child: Poster(f)),
                              ),
                            ),
                          ),
                          const SizedBox(width: 44),
                          Expanded(child: info),
                        ])
                      : info,
                ),
              ]),
            ),
          ),
        ]),
      ),
    );
  }
}

String _clock(double secs) {
  final d = Duration(seconds: secs.round());
  final h = d.inHours;
  final m = d.inMinutes % 60;
  final s = d.inSeconds % 60;
  return h > 0 ? '$h:${m.toString().padLeft(2, '0')}:${s.toString().padLeft(2, '0')}' : '$m:${s.toString().padLeft(2, '0')}';
}

/// Shown while a page waits for the server.
class StoneLoader extends StatelessWidget {
  const StoneLoader({super.key});
  @override
  Widget build(BuildContext context) => const Center(child: PalantirStone(size: 90));
}
