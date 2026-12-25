import 'package:cached_network_image/cached_network_image.dart';
import 'package:material_ui/material_ui.dart';

import '../downloads.dart';
import '../plain.dart';
import '../rust/api/palantiri.dart';
import '../session.dart';
import 'player.dart';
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

Future<bool> _confirmSize(BuildContext context, String title, int size) async {
  final store = Downloads.instance;
  final free = await store.freeSpace();
  final others = store.othersBytes, left = store.leftBytes;
  if (!context.mounted) return false;
  if (size > 0 && free != null && size > free - 500e6) {
    await showDialog<void>(
      context: context,
      builder: (ctx) => AlertDialog(
        backgroundColor: const Color(0xFF141418),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(28)),
        title: Text(tr('Not enough room')),
        content: Text([
          tr('{0} is {1}, and the phone has {2} free.', [title, gigabytes(size), gigabytes(free)]),
          if (others > 0) tr('Other people’s downloads on this phone take {0}.', [gigabytes(others)]),
        ].join(' ')),
        actions: [
          // Only of people who no longer use the phone, and not for children.
          if (left > 0 && !SessionScope.read(context).isKid && !SessionScope.read(context).looking)
            TextButton(
              onPressed: () {
                Navigator.pop(ctx);
                store.removeLeft();
              },
              child: Text(tr('Remove those of people signed out here ({0})', [gigabytes(left)]), style: const TextStyle(color: Pal.amber)),
            ),
          TextButton(onPressed: () => Navigator.pop(ctx), child: Text(tr('OK'))),
        ],
      ),
    );
    return false;
  }
  return true;
}

/// Film page: download, how far it is, or remove the copy.
class FilmDownloadButton extends StatelessWidget {
  final Film film;
  const FilmDownloadButton({required this.film, super.key});

  @override
  Widget build(BuildContext context) {
    if (!Downloads.supported) return const SizedBox.shrink();
    final store = Downloads.instance;
    return ListenableBuilder(
      listenable: store,
      builder: (context, _) {
        final d = store.of('movie', film.id);
        if (d == null || d.failed) {
          return OutlinedButton.icon(
            onPressed: () async {
              if (d != null) await orSay(context, () => store.remove(d));
              if (!context.mounted || (!store.has('movie', film.id) && !await _confirmSize(context, film.title, film.sizeBytes))) return;
              if (context.mounted) await orSay(context, () => store.film(SessionScope.read(context), film));
            },
            icon: Icon(d?.failed == true ? Icons.error_outline_rounded : Icons.download_rounded),
            label: Text(d?.failed == true
                ? tr('Download failed, try again')
                : film.sizeBytes > 0
                    ? tr('Download ({0})', [gigabytes(film.sizeBytes)])
                    : tr('Download')),
          );
        }
        if (d.done) {
          return OutlinedButton.icon(
            onPressed: () async {
              if (await _confirmRemove(context, d) && context.mounted) await orSay(context, () => store.remove(d));
            },
            icon: const Icon(Icons.download_done_rounded),
            label: Text(tr('On this phone')),
          );
        }
        final p = d.progress;
        return OutlinedButton.icon(
          onPressed: () async {
            if (await _confirmRemove(context, d) && context.mounted) await orSay(context, () => store.remove(d));
          },
          icon: SizedBox(
            width: 18,
            height: 18,
            child: CircularProgressIndicator(value: p, strokeWidth: 2.4, color: Colors.white, backgroundColor: const Color(0x33FFFFFF)),
          ),
          label: Text(p == null ? tr('Waiting to download') : tr('Downloading {0}%', [(p * 100).round()])),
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
              if (context.mounted) await orSay(context, () => store.episode(SessionScope.read(context), episode));
            },
            icon: Icon(d?.failed == true ? Icons.error_outline_rounded : Icons.download_rounded, color: Pal.quiet),
          );
        }
        return IconButton(
          tooltip: d.done ? tr('On this phone') : tr('Downloading'),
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
                              d.done ? (d.subtitle ?? tr('Ready')) : tr('Downloading {0}%', [((d.progress ?? 0) * 100).round()]),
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
        final missing = episodes.where((e) {
          final d = store.of('episode', e.id);
          return d == null || d.failed;
        }).toList();
        final busy = episodes.where((e) => store.of('episode', e.id)?.done == false).length;
        return OutlinedButton.icon(
          onPressed: missing.isEmpty
              ? null
              : () async {
                  final s = SessionScope.read(context);
                  await orSay(context, () async {
                    for (final e in missing) {
                      await store.episode(s, e);
                    }
                  });
                },
          icon: Icon(missing.isEmpty && busy == 0 ? Icons.download_done_rounded : Icons.download_rounded),
          label: Text(missing.isEmpty
              ? (busy > 0 ? tr('Downloading {0}…', [busy]) : tr('{0} on this phone', [label]))
              : tr('Download {0}', [label])),
        );
      },
    );
  }
}
