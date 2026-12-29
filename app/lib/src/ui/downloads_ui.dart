import 'package:cached_network_image/cached_network_image.dart';
import 'package:material_ui/material_ui.dart';

import '../downloads.dart';
import '../plain.dart';
import '../rust/api/palantiri.dart';
import '../session.dart';
import 'player.dart';
import 'look_button.dart';
import 'theme.dart';
import '../words.dart';

Future<void> playDownload(BuildContext context, Download d) => Navigator.of(context).push(MaterialPageRoute(
      builder: (_) => PlayerPage(
        item: Playable.download(d, positionSecs: Downloads.instance.positionOf(d)),
        resume: true,
      ),
    ));

Future<bool> _confirmRemove(BuildContext context, Download d) async =>
    await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        backgroundColor: const Color(0xFF141418),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(28)),
        title: Text(d.done ? tr('Remove from this phone?') : tr('Stop the download?')),
        content: Text(d.done ? tr('{0} will only play from the server again.', [d.title]) : tr('What has been downloaded of {0} is removed.', [d.title])),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx, false), child: Text(tr('Keep'))),
          TextButton(onPressed: () => Navigator.pop(ctx, true), child: Text(tr('Remove'), style: TextStyle(color: Pal.amber))),
        ],
      ),
    ) ==
    true;

/// Asks which copy to fetch, with how big each is, and says so when the
/// phone has no room for it. True: the smaller one. Null: never mind.
/// [sizes] is what will be fetched: one film, or a season's episodes.
Future<bool?> _askSize(BuildContext context, String title, List<(int, int?)> sizes) async {
  final store = Downloads.instance;
  final free = await store.freeSpace();
  final whole = sizes.fold(0, (a, x) => a + x.$1);
  // An episode that isn't worth making smaller comes as it is.
  final small = sizes.any((x) => x.$2 != null) ? sizes.fold(0, (a, x) => a + (x.$2 ?? x.$1)) : null;
  if (!context.mounted) return null;
  if (whole <= 0) return false; // nobody knows: Android says when it is full
  final others = store.othersBytes, left = store.leftBytes;
  bool fits(int n) => free == null || n <= free - 500e6;
  final many = sizes.length > 1;
  return showDialog<bool>(
    context: context,
    builder: (ctx) {
      Widget choice(String name, String about, int size, bool value) => Padding(
            padding: const EdgeInsets.only(top: 10),
            child: ListTile(
              enabled: fits(size),
              tileColor: Pal.glass,
              shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(18)),
              title: Text(name),
              subtitle: Text(about, style: const TextStyle(color: Pal.quiet, fontSize: 13)),
              trailing: Text(gigabytes(size), style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w600)),
              onTap: () => Navigator.pop(ctx, value),
            ),
          );
      final room = [
        if (free != null) tr('The phone has {0} free.', [gigabytes(free)]),
        if (others > 0) tr('Other people\u2019s downloads on this phone take {0}.', [gigabytes(others)]),
      ].join(' ');
      return AlertDialog(
        backgroundColor: const Color(0xFF141418),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(28)),
        title: Text(fits(small ?? whole) ? tr('Download {0}', [title]) : tr('Not enough room')),
        content: SingleChildScrollView(
          child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text([if (many) count(sizes.length, 'episode'), if (room.isNotEmpty) room].join(many ? '. ' : ''), style: const TextStyle(color: Pal.soft)),
            const SizedBox(height: 6),
            if (small != null)
              choice(tr('Smaller'), tr('1080p. The server makes it first, so it takes a while before it starts.'), small, true),
            choice(tr('As it is'), tr('The same picture and sound as on the server.'), whole, false),
          ]),
        ),
        actions: [
          // Only of people who no longer use the phone, and not for children.
          if (!fits(small ?? whole) && left > 0 && !SessionScope.read(context).isKid && !SessionScope.read(context).looking)
            TextButton(
              onPressed: () {
                Navigator.pop(ctx);
                store.removeLeft();
              },
              child: Text(tr('Remove those of people signed out here ({0})', [gigabytes(left)]), style: const TextStyle(color: Pal.amber)),
            ),
          TextButton(onPressed: () => Navigator.pop(ctx), child: Text(tr('Cancel'))),
        ],
      );
    },
  );
}

Future<void> _getFilm(BuildContext context, Film film) async {
  final store = Downloads.instance, s = SessionScope.read(context);
  // Somebody else on this phone has it: the same file, nothing to ask.
  if (store.has('movie', film.id)) return orSay(context, () => store.film(s, film));
  final size = (await Downloads.sizes(s, film: film.id))[film.id] ?? (film.sizeBytes, null);
  if (!context.mounted) return;
  final small = await _askSize(context, film.title, [size]);
  if (small == null || !context.mounted) return;
  await orSay(context, () => store.film(s, film, small: small, bytes: small ? size.$2 : size.$1));
}

Future<void> _getEpisodes(BuildContext context, List<EpisodeInfo> list, String title) async {
  final store = Downloads.instance, s = SessionScope.read(context);
  final sizes = await Downloads.sizes(s, show: list.first.showId);
  if (!context.mounted) return;
  final ask = [for (final e in list) if (!store.has('episode', e.id)) sizes[e.id] ?? (0, null)];
  final small = ask.isEmpty ? false : await _askSize(context, title, ask);
  if (small == null || !context.mounted) return;
  await orSay(context, () async {
    for (final e in list) {
      final (whole, less) = sizes[e.id] ?? (0, null);
      final fetchSmall = small && less != null;
      await store.episode(s, e, small: fetchSmall, bytes: fetchSmall ? less : whole);
    }
  });
}

/// Film page: download, how far it is, or remove the copy.
class FilmDownloadButton extends StatelessWidget {
  final Film film;
  final ButtonLook look;
  const FilmDownloadButton({required this.film, this.look = ButtonLook.pill, super.key});

  @override
  Widget build(BuildContext context) {
    if (!Downloads.supported) return const SizedBox.shrink();
    final store = Downloads.instance;
    return ListenableBuilder(
      listenable: store,
      builder: (context, _) {
        final d = store.of('movie', film.id);
        if (d == null || d.failed) {
          return LookButton(
            look: look,
            onPressed: () async {
              if (d != null) await orSay(context, () => store.remove(d));
              if (context.mounted) await _getFilm(context, film);
            },
            icon: d?.failed == true ? Icons.error_outline_rounded : Icons.download_rounded,
            short: d?.failed == true ? tr('Try again') : tr('Download'),
            label: d?.failed == true
                ? tr('Download failed, try again')
                : film.sizeBytes > 0
                    ? tr('Download ({0})', [gigabytes(film.sizeBytes)])
                    : tr('Download'),
          );
        }
        if (d.done) {
          return LookButton(
            look: look,
            onPressed: () async {
              if (await _confirmRemove(context, d) && context.mounted) await orSay(context, () => store.remove(d));
            },
            icon: Icons.download_done_rounded,
            label: tr('On this phone'),
            short: tr('Saved'),
            on: true,
          );
        }
        final p = d.progress;
        return LookButton(
            look: look,
          onPressed: () async {
            if (await _confirmRemove(context, d) && context.mounted) await orSay(context, () => store.remove(d));
          },
          icon: Icons.download_rounded,
          short: p == null || d.beingMade ? tr('Waiting') : '${(p * 100).round()}%',
          face: SizedBox(
            width: 18,
            height: 18,
            child: CircularProgressIndicator(value: p, strokeWidth: 2.4, color: Colors.white, backgroundColor: const Color(0x33FFFFFF)),
          ),
          label: d.beingMade ? tr('Making a smaller copy') : p == null ? tr('Waiting to download') : tr('Downloading {0}%', [(p * 100).round()]),
        );
      },
    );
  }
}

/// Episode row: a small download / progress / done icon.
class EpisodeDownloadIcon extends StatelessWidget {
  final EpisodeInfo episode;
  const EpisodeDownloadIcon({required this.episode, super.key});

  @override
  Widget build(BuildContext context) {
    if (!Downloads.supported) return const SizedBox.shrink();
    final store = Downloads.instance;
    return ListenableBuilder(
      listenable: store,
      builder: (context, _) {
        final d = store.of('episode', episode.id);
        if (d == null || d.failed) {
          return IconButton(
            tooltip: tr('Download'),
            onPressed: () async {
              if (d != null) await orSay(context, () => store.remove(d));
              if (context.mounted) await _getEpisodes(context, [episode], 'S${episode.season} E${episode.episode}');
            },
            icon: Icon(d?.failed == true ? Icons.error_outline_rounded : Icons.download_rounded, color: Pal.quiet),
          );
        }
        return IconButton(
          tooltip: d.done ? tr('On this phone') : d.beingMade ? tr('Making a smaller copy') : tr('Downloading'),
          onPressed: () async {
            if (await _confirmRemove(context, d) && context.mounted) await orSay(context, () => store.remove(d));
          },
          icon: d.done
              ? const Icon(Icons.download_done_rounded, color: Colors.white)
              : SizedBox(
                  width: 20,
                  height: 20,
                  child: CircularProgressIndicator(value: d.progress, strokeWidth: 2.4, color: Colors.white, backgroundColor: const Color(0x33FFFFFF)),
                ),
        );
      },
    );
  }
}

/// Home on a phone: what is downloaded, to watch anywhere.
class DownloadsRow extends StatelessWidget {
  final double pad;
  const DownloadsRow({required this.pad, super.key});

  @override
  Widget build(BuildContext context) {
    final store = Downloads.instance;
    return ListenableBuilder(
      listenable: store,
      builder: (context, _) {
        final list = store.all.where((d) => !d.failed).toList();
        if (list.isEmpty) return const SizedBox.shrink();
        return Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Padding(
            padding: EdgeInsets.fromLTRB(pad, 22, pad, 12),
            child: Text(tr('On this phone'), style: TextStyle(fontFamily: 'Outfit', fontSize: 20, fontWeight: FontWeight.w600)),
          ),
          SizedBox(
            height: 150,
            child: ListView.separated(
              scrollDirection: Axis.horizontal,
              padding: EdgeInsets.symmetric(horizontal: pad),
              itemCount: list.length,
              separatorBuilder: (_, _) => const SizedBox(width: 14),
              itemBuilder: (context, i) {
                final d = list[i];
                final img = d.backdropUrl ?? d.posterUrl;
                return Semantics(container: true, button: d.done, onLongPressHint: tr('remove it'), child: GestureDetector(
                  onTap: d.done ? () => playDownload(context, d) : null,
                  onLongPress: () async {
                    if (await _confirmRemove(context, d) && context.mounted) await orSay(context, () => store.remove(d));
                  },
                  child: SizedBox(
                    width: 220,
                    child: ClipRRect(
                      borderRadius: BorderRadius.circular(18),
                      child: Stack(fit: StackFit.expand, children: [
                        if (img != null)
                          CachedNetworkImage(imageUrl: img, memCacheWidth: 480, fit: BoxFit.cover, errorWidget: (_, _, _) => const ColoredBox(color: Pal.glass))
                        else
                          const ColoredBox(color: Pal.glass),
                        const DecoratedBox(
                          decoration: BoxDecoration(
                            gradient: LinearGradient(
                              begin: Alignment.topCenter,
                              end: Alignment.bottomCenter,
                              colors: [Color(0x00000000), Color(0xDD000000)],
                            ),
                          ),
                        ),
                        Positioned(
                          left: 12,
                          right: 12,
                          bottom: 10,
                          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                            Text(d.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontWeight: FontWeight.w600)),
                            Text(
                              d.done ? (d.subtitle ?? tr('Ready')) : d.beingMade ? tr('Making a smaller copy') : tr('Downloading {0}%', [((d.progress ?? 0) * 100).round()]),
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: const TextStyle(color: Pal.quiet, fontSize: 12.5),
                            ),
                            if (!d.done) ...[
                              const SizedBox(height: 6),
                              LinearProgressIndicator(value: d.progress, minHeight: 3, color: Colors.white, backgroundColor: const Color(0x33FFFFFF)),
                            ],
                          ]),
                        ),
                        if (d.done)
                          const Center(child: Icon(Icons.play_circle_fill_rounded, size: 44, color: Color(0xDDFFFFFF))),
                      ]),
                    ),
                  ),
                ));
              },
            ),
          ),
        ]);
      },
    );
  }
}

/// The episodes of a season that aren't on this phone yet.
List<EpisodeInfo> notHere(List<EpisodeInfo> episodes) => [
      for (final e in episodes)
        if (Downloads.instance.of('episode', e.id) case final d when d == null || d.failed) e,
    ];

Future<void> downloadEpisodes(BuildContext context, List<EpisodeInfo> episodes, String label) => _getEpisodes(context, episodes, label);

/// Phones: every episode of a season onto the phone in one go (the ones
/// already there are left alone).
class SeasonDownloadButton extends StatelessWidget {
  final List<EpisodeInfo> episodes;
  final String label;
  const SeasonDownloadButton({required this.episodes, required this.label, super.key});

  @override
  Widget build(BuildContext context) {
    if (!Downloads.supported || episodes.isEmpty) return const SizedBox.shrink();
    final store = Downloads.instance;
    return ListenableBuilder(
      listenable: store,
      builder: (context, _) {
        final missing = notHere(episodes);
        final busy = episodes.where((e) => store.of('episode', e.id)?.done == false).length;
        return OutlinedButton.icon(
          onPressed: missing.isEmpty
              ? null
              : () => _getEpisodes(context, missing, label),
          icon: Icon(missing.isEmpty && busy == 0 ? Icons.download_done_rounded : Icons.download_rounded),
          label: Text(missing.isEmpty
              ? (busy > 0 ? tr('Downloading {0}…', [busy]) : tr('{0} on this phone', [label]))
              : tr('Download {0}', [label])),
        );
      },
    );
  }
}
