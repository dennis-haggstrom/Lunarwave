import 'dart:async';
import 'dart:math' as math;

import 'package:cached_network_image/cached_network_image.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../device.dart';
import '../rust/api/palantiri.dart';
import 'wave.dart';
import 'widgets.dart';
import '../words.dart';
import 'screen_scale.dart';

String? _backdropOf(Object? item) => switch (item) {
      Film f => f.backdropUrl ?? f.posterUrl,
      ShowInfo s => s.backdropUrl ?? s.posterUrl,
      EpisodeInfo e => e.backdropUrl ?? e.stillUrl,
      CollectionInfo c => c.backdropUrl ?? c.posterUrl,
      _ => null,
    };

/// TV home: the backdrop of whatever the remote is on fills the top right
/// of the screen and fades into the dark. It waits a moment before
/// changing, so running along a row doesn't flicker through pictures.
class TvBackdrop extends StatefulWidget {
  final Object? fallback;
  const TvBackdrop({this.fallback, super.key});

  @override
  State<TvBackdrop> createState() => _TvBackdropState();
}

class _TvBackdropState extends State<TvBackdrop> {
  String? _url;
  Timer? _wait;

  @override
  void initState() {
    super.initState();
    _url = _backdropOf(tvFocus.value ?? widget.fallback);
    tvFocus.addListener(_changed);
  }

  @override
  void didUpdateWidget(TvBackdrop old) {
    super.didUpdateWidget(old);
    if (tvFocus.value == null) _url = _backdropOf(widget.fallback);
  }

  void _changed() {
    _wait?.cancel();
    _wait = Timer(const Duration(milliseconds: 350), () {
      final url = _backdropOf(tvFocus.value ?? widget.fallback);
      if (mounted && url != null && url != _url) setState(() => _url = url);
    });
  }

  @override
  void dispose() {
    _wait?.cancel();
    tvFocus.removeListener(_changed);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final url = _url;
    return IgnorePointer(
      child: Stack(fit: StackFit.expand, children: [
        Align(
          alignment: Alignment.topRight,
          child: FractionallySizedBox(
            widthFactor: 1,
            heightFactor: 0.86,
            child: AnimatedSwitcher(
              duration: Duration(milliseconds: Device.lite ? 400 : 700),
              layoutBuilder: (current, previous) => Stack(fit: StackFit.expand, children: [...previous, ?current]),
              child: url == null
                  ? const SizedBox.expand(key: ValueKey('none'))
                  : CachedNetworkImage(
                      key: ValueKey(url),
                      imageUrl: sized(url, screenImageWidth(context)),
                      fit: BoxFit.cover,
                      alignment: Alignment.topCenter,
                      fadeInDuration: Duration.zero,
                      // Enough for a TV, and much less memory on a stick.
                      memCacheWidth: screenImageWidth(context),
                      errorWidget: (_, _, _) => const SizedBox.expand(),
                    ),
            ),
          ),
        ),
        // Fade it into the page on the left and below.
        const Align(
          alignment: Alignment.topRight,
          child: FractionallySizedBox(
            widthFactor: 1,
            heightFactor: 0.86,
            child: DecoratedBox(
              decoration: BoxDecoration(
                gradient: LinearGradient(
                  begin: Alignment.centerLeft,
                  end: Alignment.centerRight,
                  colors: [Color(0xF008090D), Color(0x9908090D), Color(0x0008090D)],
                  stops: [0, 0.42, 0.78], transform: SoftFade(),
                ),
              ),
            ),
          ),
        ),
        const Align(
          alignment: Alignment.topRight,
          child: FractionallySizedBox(
            widthFactor: 1,
            heightFactor: 0.86,
            child: DecoratedBox(
              decoration: BoxDecoration(
                gradient: LinearGradient(
                  begin: Alignment.topCenter,
                  end: Alignment.bottomCenter,
                  colors: [Color(0x9908090D), Color(0x0008090D), Color(0xCC08090D), Color(0xFF08090D)],
                  stops: [0, 0.25, 0.75, 1], transform: SoftFade(),
                ),
              ),
            ),
          ),
        ),
      ]),
    );
  }
}

/// TV home: title, facts and the story of whatever the remote is on,
/// above the rows.
class TvDetails extends StatelessWidget {
  final double height;
  final double pad;
  final Object? fallback;
  const TvDetails({required this.height, required this.pad, this.fallback, super.key});

  @override
  Widget build(BuildContext context) => SizedBox(
        height: height,
        child: ValueListenableBuilder<Object?>(
          valueListenable: tvFocusSettled,
          builder: (context, focused, _) {
            final item = focused ?? fallback;
            final logo = switch (item) {
              Film f => f.logoUrl,
              ShowInfo s => s.logoUrl,
              _ => null,
            };
            final (title, facts, story, key) = switch (item) {
              Film f => (
                  f.title,
                  [
                    if (f.year != null) '${f.year}',
                    if (f.certification != null) RegExp(r'^\d+$').hasMatch(f.certification!) ? '${f.certification}+' : f.certification!,
                    if (f.runtimeMin != null) _runtime(f.runtimeMin!),
                    if (f.rating != null && f.rating! > 0) '★ ${f.rating!.toStringAsFixed(1)}',
                    if (f.genres != null) f.genres!.split(', ').take(3).map(genreName).join(', '),
                  ],
                  f.overview,
                  'f${f.id}',
                ),
              ShowInfo s => (
                  s.title,
                  [
                    if (s.year != null) '${s.year}',
                    s.seasonCount == 1 ? tr('1 season') : tr('{0} seasons', [s.seasonCount]),
                    if (s.rating != null && s.rating! > 0) '★ ${s.rating!.toStringAsFixed(1)}',
                    if (s.genres != null) s.genres!.split(', ').take(3).map(genreName).join(', '),
                  ],
                  s.overview,
                  's${s.id}',
                ),
              CollectionInfo c => (
                  c.name,
                  [
                    count(c.filmCount, 'film'),
                    if (c.watchedCount > 0) c.watchedCount >= c.filmCount ? tr('all watched') : tr('{0} watched', [c.watchedCount]),
                  ],
                  null,
                  'c${c.id}',
                ),
              EpisodeInfo e => (
                  e.showTitle,
                  [
                    'S${e.season} · E${e.episode}${e.title == null ? '' : '  ${e.title}'}',
                    if (e.runtimeMin != null) _runtime(e.runtimeMin!),
                  ],
                  e.overview,
                  'e${e.id}',
                ),
              _ => ('', const <String>[], null, 'none'),
            };
            return AnimatedSwitcher(
              duration: const Duration(milliseconds: 220),
              layoutBuilder: (current, previous) =>
                  Stack(alignment: Alignment.bottomLeft, children: [...previous, ?current]),
              child: Padding(
                key: ValueKey(key),
                padding: EdgeInsets.fromLTRB(pad, 4, pad, 18),
                child: Align(
                  alignment: Alignment.bottomLeft,
                  child: ConstrainedBox(
                    constraints: BoxConstraints(maxWidth: math.max(420, MediaQuery.sizeOf(context).width * 0.5)),
                    child: LayoutBuilder(builder: (context, box) {
                      final chips = MediaQuery.textScalerOf(context).scale(24);
                      final fit = share(box.maxHeight,
                          line: MediaQuery.textScalerOf(context).scale(14) * 1.4 + .5,
                          facts: facts.isEmpty ? 0 : chips,
                          story: story != null && story.isNotEmpty,
                          art: logo != null);
                      return Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisSize: MainAxisSize.min, children: [
                      // The title as art when there is one (TMDB logo).
                      if (logo != null)
                        // Fixed box, empty until the art is there: no title in
                        // letters flashing first, nothing jumping.
                        TitleArt(
                          url: logo,
                          title: title,
                          maxWidth: 380,
                          height: fit.title,
                          style: const TextStyle(fontFamily: 'Outfit', fontSize: 30, fontWeight: FontWeight.w600, letterSpacing: -0.8, height: 1.1),
                        )
                      else
                        SizedBox(height: fit.title, child: FittedBox(fit: BoxFit.scaleDown, alignment: Alignment.bottomLeft, child: _titleText(title, box.maxWidth))),
                      if (facts.isNotEmpty) ...[
                        const SizedBox(height: 8),
                        // The facts as small chips, as on phones and computers.
                        SizedBox(
                          height: chips,
                          child: ClipRect(
                            child: Wrap(spacing: 7, clipBehavior: Clip.hardEdge, children: [
                              for (final m in facts.expand((f) => f.contains(', ') ? f.split(', ') : [f]))
                                Container(
                                  padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
                                  decoration: BoxDecoration(color: const Color(0x26FFFFFF), borderRadius: BorderRadius.circular(20)),
                                  child: Text(m, style: const TextStyle(fontSize: 12.5, fontWeight: FontWeight.w600, color: Color(0xFFE4E4EA))),
                                ),
                            ]),
                          ),
                        ),
                      ],
                      if (fit.lines > 0) ...[
                        const SizedBox(height: 8),
                        Text(story!,
                            maxLines: fit.lines,
                            overflow: TextOverflow.ellipsis,
                            style: const TextStyle(fontSize: 14, height: 1.4, color: Color(0xFFD5D5DB))),
                      ],
                    ]);
                    }),
                  ),
                ),
              ),
            );
          },
        ),
      );

  /// How the space is shared: lines of the story (0 to 3) and how high the
  /// title is. A long story gives way before the title gets too small, and
  /// nothing is ever drawn over the row below.
  static ({int lines, double title}) share(double room, {required double line, required double facts, required bool story, required bool art}) {
    final rest = room - (facts > 0 ? facts + 8 : 0);
    final least = art ? 60.0 : 36.0, most = art ? 88.0 : 40.0;
    for (var n = story ? 3 : 0; n > 0; n--) {
      final title = rest - 8 - n * line;
      if (title >= least) return (lines: n, title: math.min(title, most));
    }
    return (lines: 0, title: rest.clamp(0.0, most));
  }

  static Widget _titleText(String title, double width) => ConstrainedBox(constraints: BoxConstraints(maxWidth: width), child: Text(title,
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
      style: const TextStyle(fontFamily: 'Outfit', fontSize: 30, fontWeight: FontWeight.w600, letterSpacing: -0.8, height: 1.1)));

  static String _runtime(int min) => min >= 60 ? '${min ~/ 60} h ${min % 60} min' : '$min min';
}

/// Pictures for the screensaver: backdrops and titles, filled in by the
/// home page when it loads.
final screensaverArt = <(String, String)>[];

/// True while a video plays, so the screensaver stays away.
final screensaverHold = ValueNotifier<bool>(false);

/// TV only: after a few idle minutes, film backdrops drift slowly across
/// the screen with the logo and the time. Any button brings you back to
/// where you were (that press does nothing else).
class TvScreensaver extends StatefulWidget {
  final Widget child;
  const TvScreensaver({required this.child, super.key});

  /// --dart-define=PALANTIRI_SAVER_SECS=10 for testing.
  static const idle = Duration(seconds: int.fromEnvironment('PALANTIRI_SAVER_SECS', defaultValue: 300));

  @override
  State<TvScreensaver> createState() => _TvScreensaverState();
}

class _TvScreensaverState extends State<TvScreensaver> {
  Timer? _idle;
  bool _on = false;
  /// While the screensaver shows it holds the focus, so the button that
  /// wakes it does nothing else; the focus then goes back where it was.
  final _saverFocus = FocusNode(debugLabel: 'screensaver');
  FocusNode? _was;

  @override
  void initState() {
    super.initState();
    if (!Device.isTv) return;
    HardwareKeyboard.instance.addHandler(_key);
    screensaverHold.addListener(_reset);
    _reset();
  }

  @override
  void dispose() {
    _idle?.cancel();
    HardwareKeyboard.instance.removeHandler(_key);
    screensaverHold.removeListener(_reset);
    _saverFocus.dispose();
    super.dispose();
  }

  void _reset() {
    _idle?.cancel();
    if (screensaverHold.value) return;
    _idle = Timer(TvScreensaver.idle, () {
      if (mounted && !screensaverHold.value && screensaverArt.isNotEmpty) _start();
    });
  }

  void _start() {
    _was = FocusManager.instance.primaryFocus;
    setState(() => _on = true);
    _saverFocus.requestFocus();
  }

  void _stop() {
    if (!_on) return;
    setState(() => _on = false);
    final was = _was;
    if (was != null && was.context != null && was.canRequestFocus) {
      was.requestFocus();
    } else {
      _saverFocus.unfocus();
    }
    _reset();
  }

  /// Notices every press. While the screensaver shows, any button only
  /// wakes it and does nothing else (the player keeps taking the focus
  /// back, so the screensaver's own focus can't be relied on).
  bool _key(KeyEvent e) {
    if (!_on) {
      _reset();
      return false;
    }
    if (e is KeyDownEvent) _stop();
    return true;
  }

  @override
  Widget build(BuildContext context) {
    if (!Device.isTv) return widget.child;
    return Listener(
      behavior: HitTestBehavior.translucent,
      onPointerDown: (_) {
        if (_on) _stop();
        _reset();
      },
      child: Stack(children: [
        widget.child,
        Positioned.fill(
          child: IgnorePointer(
            ignoring: !_on,
            child: Focus(
              focusNode: _saverFocus,
              skipTraversal: true,
              onKeyEvent: (_, e) {
                if (e is KeyDownEvent) _stop();
                return KeyEventResult.handled;
              },
              child: AnimatedOpacity(
                opacity: _on ? 1 : 0,
                duration: const Duration(milliseconds: 1200),
                child: _on ? const _Saver() : const SizedBox.shrink(),
              ),
            ),
          ),
        ),
      ]),
    );
  }
}

class _Saver extends StatefulWidget {
  const _Saver();
  @override
  State<_Saver> createState() => _SaverState();
}

class _SaverState extends State<_Saver> {
  static const _each = Duration(seconds: 20);
  late final List<(String, String)> _art = [...screensaverArt]..shuffle();
  int _i = 0;
  Timer? _next;
  Timer? _clock;
  DateTime _now = DateTime.now();

  @override
  void initState() {
    super.initState();
    _next = Timer.periodic(_each, (_) => setState(() => _i++));
    _clock = Timer.periodic(const Duration(seconds: 15), (_) => setState(() => _now = DateTime.now()));
  }

  @override
  void dispose() {
    _next?.cancel();
    _clock?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final (url, title) = _art[_i % _art.length];
    // Every picture drifts a different way.
    final dir = [const Offset(-1, 0), const Offset(1, -0.4), const Offset(0.5, 0.5), const Offset(-0.6, -0.6)][_i % 4];
    final time = '${_now.hour.toString().padLeft(2, '0')}:${_now.minute.toString().padLeft(2, '0')}';
    // (Above the app's pages, so it brings its own Material for text.)
    return Material(
      color: Colors.black,
      child: Stack(fit: StackFit.expand, children: [
        AnimatedSwitcher(
          duration: const Duration(milliseconds: 2000),
          layoutBuilder: (current, previous) => Stack(fit: StackFit.expand, children: [...previous, ?current]),
          child: KeyedSubtree(
            key: ValueKey(_i),
            child: Device.lite
                ? CachedNetworkImage(imageUrl: sized(url, screenImageWidth(context)), fit: BoxFit.cover, memCacheWidth: screenImageWidth(context), errorWidget: (_, _, _) => const SizedBox())
                : TweenAnimationBuilder<double>(
                    tween: Tween(begin: 0, end: 1),
                    duration: _each + const Duration(seconds: 2),
                    builder: (context, t, c) => Transform.translate(
                      offset: dir * (18 * t),
                      child: Transform.scale(scale: 1.06 + 0.08 * t, child: c),
                    ),
                    child: CachedNetworkImage(imageUrl: sized(url, screenImageWidth(context)), fit: BoxFit.cover, memCacheWidth: screenImageWidth(context), errorWidget: (_, _, _) => const SizedBox()),
                  ),
          ),
        ),
        const DecoratedBox(
          decoration: BoxDecoration(
            gradient: LinearGradient(
              begin: Alignment.topCenter,
              end: Alignment.bottomCenter,
              colors: [Color(0x66000000), Colors.transparent, Colors.transparent, Color(0xCC000000)],
              stops: [0, 0.25, 0.6, 1], transform: SoftFade(),
            ),
          ),
        ),
        Positioned(
          top: 36,
          right: 48,
          child: Text(time, style: const TextStyle(fontSize: 34, fontWeight: FontWeight.w300, color: Colors.white, letterSpacing: 1)),
        ),
        Positioned(
          left: 48,
          bottom: 40,
          right: 48,
          child: Row(crossAxisAlignment: CrossAxisAlignment.end, children: [
            const WaveLogo(size: 46),
            const SizedBox(width: 18),
            Expanded(
              child: AnimatedSwitcher(
                duration: const Duration(milliseconds: 1200),
                layoutBuilder: (current, previous) =>
                    Stack(alignment: Alignment.bottomLeft, children: [...previous, ?current]),
                child: Text(title,
                    key: ValueKey(_i),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(fontFamily: 'Outfit', fontSize: 22, fontWeight: FontWeight.w600, color: Color(0xE6FFFFFF))),
              ),
            ),
          ]),
        ),
      ]),
    );
  }
}
