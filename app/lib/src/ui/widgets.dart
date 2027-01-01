import 'dart:async';
import 'dart:math' as math;

import 'package:cached_network_image/cached_network_image.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/gestures.dart' show PointerDeviceKind;
import 'package:flutter/services.dart';
import 'package:url_launcher/url_launcher.dart';

import '../rust/api/palantiri.dart';
import '../device.dart';
import '../session.dart';
import 'theme.dart';
import 'wave.dart';
import '../words.dart';
import 'screen_scale.dart';

/// On a TV: the film, show or episode the remote is on. The home page
/// shows its backdrop and details above the rows, like Jellyfin and
/// Google TV.
final tvFocus = ValueNotifier<Object?>(null);

/// [tvFocus] once the remote has rested on it for a moment. The details
/// above the rows follow this one, so racing along a row doesn't load and
/// lay out the title art of every card passed on the way.
final tvFocusSettled = ValueNotifier<Object?>(null);
Timer? _settle;
void setTvFocus(Object? item) {
  tvFocus.value = item;
  _settle?.cancel();
  _settle = Timer(Duration(milliseconds: Device.lite ? 250 : 160), () => tvFocusSettled.value = item);
}

/// Lifts and brightens on mouse hover; shows a soft white ring only when
/// reached with a keyboard or TV remote.
String _howFar(bool watched, double position, double? length, int? minutes) {
  if (position > 0) {
    final total = length ?? (minutes ?? 0) * 60.0;
    final left = ((total - position) / 60).round();
    return total <= 0 ? tr('started') : (left < 1 ? tr('less than a minute left') : tr('{0} {1} left', [left, tr(left == 1 ? 'minute' : 'minutes')]));
  }
  return watched ? tr('watched') : '';
}

/// How a screen reader names a film, show, episode or film series.
String? spoken(Object? item) {
  final parts = switch (item) {
    Film f => [f.title, '${f.year ?? ''}', _howFar(f.watched, f.positionSecs, f.durationSecs, f.runtimeMin)],
    ShowInfo s => [
        s.title,
        s.seasonCount == 1 ? tr('1 season') : tr('{0} seasons', [s.seasonCount]),
        if (s.episodeCount > 0 && s.watchedCount >= s.episodeCount)
          tr('watched')
        else if (s.watchedCount > 0)
          tr('{0} of {1} episodes watched', [s.watchedCount, s.episodeCount]),
      ],
    EpisodeInfo e => [
        e.showTitle,
        tr('season {0}, episode {1}', [e.season, e.episode]),
        e.title ?? '',
        _howFar(e.watched, e.positionSecs, e.durationSecs, e.runtimeMin),
      ],
    CollectionInfo c => [c.name, tr('{0} of {1} films watched', [c.watchedCount, c.filmCount])],
    _ => const <String>[],
  };
  final said = parts.where((p) => p.isNotEmpty).join(', ');
  return said.isEmpty ? null : said;
}

class Lift extends StatefulWidget {
  final Widget child;
  final VoidCallback onTap;
  final double radius;
  /// Focus this at start. Only done on TVs, where the remote needs a
  /// starting point; on computers and phones nothing is pre-selected.
  final bool autofocus;
  /// How much it grows on hover/focus. Wide rows grow less, so they
  /// don't poke out past the page edge.
  final double grow;
  /// What this card shows (a Film, ShowInfo or EpisodeInfo), told to
  /// [tvFocus] when the remote reaches it.
  final Object? item;
  /// Called when the mouse rests on it a moment.
  final VoidCallback? onRest;
  /// What a screen reader says for it. Without one it is said by [item],
  /// or by the texts inside.
  final String? label;
  /// The chosen one of a row of choices.
  final bool? selected;
  /// Holding it does this (screen readers offer it as "more choices").
  final VoidCallback? onMore;
  const Lift({required this.child, required this.onTap, this.radius = 22, this.autofocus = false, this.grow = 1.05, this.item, this.onRest, this.label, this.selected, this.onMore, super.key});

  @override
  State<Lift> createState() => _LiftState();
}

class _LiftState extends State<Lift> {
  bool _hover = false;
  Timer? _linger;

  /// Resting on a card a moment (not racing past it) starts loading what
  /// opening it will show, so the page is ready when OK is pressed.
  void _rest(bool on) {
    _linger?.cancel();
    if (!on || widget.item == null) return;
    _linger = Timer(const Duration(milliseconds: 350), () {
      if (!mounted) return;
      prefetchItem(context, widget.item!);
      if (_hover) widget.onRest?.call();
    });
  }

  @override
  void dispose() {
    _linger?.cancel();
    super.dispose();
  }
  bool _focus = false;

  Widget _inside(String? label) =>
      ClipRRect(borderRadius: BorderRadius.circular(widget.radius), child: ExcludeSemantics(excluding: label != null, child: widget.child));

  // The lite build (Chromecast 4K) skips the soft shadow: big blurs are what
  // that chip struggles with.
  static List<BoxShadow>? _shadow(bool up) => Device.lite
      ? null
      : [
          BoxShadow(
            color: Colors.black.withValues(alpha: up ? 0.7 : 0.35),
            blurRadius: up ? 30 : 14,
            offset: Offset(0, up ? 14 : 6),
          ),
        ];

  Border get _ring => Border.all(color: _focus ? Colors.white : Colors.transparent, width: 2.5);

  /// TVs: room for the ring around the card.
  Widget _ringed(bool up, Widget child) => AnimatedContainer(
        duration: const Duration(milliseconds: 260),
        decoration: BoxDecoration(borderRadius: BorderRadius.circular(widget.radius + 3), border: _ring, boxShadow: _shadow(up)),
        padding: const EdgeInsets.all(2),
        child: child,
      );

  /// Elsewhere the card fills its place, in line with the headings and the
  /// texts under it. The ring (keyboards) lies outside.
  Widget _bare(bool up, Widget child) => Stack(clipBehavior: Clip.none, fit: StackFit.passthrough, children: [
        AnimatedContainer(
          duration: const Duration(milliseconds: 260),
          decoration: BoxDecoration(borderRadius: BorderRadius.circular(widget.radius), boxShadow: _shadow(up)),
          child: child,
        ),
        if (_focus)
          Positioned(
            left: -4.5,
            top: -4.5,
            right: -4.5,
            bottom: -4.5,
            child: IgnorePointer(child: DecoratedBox(decoration: BoxDecoration(borderRadius: BorderRadius.circular(widget.radius + 4.5), border: _ring))),
          ),
      ]);

  @override
  Widget build(BuildContext context) {
    final up = _hover || _focus;
    final label = widget.label ?? spoken(widget.item);
    return Semantics(
      container: true,
      button: true,
      label: label,
      selected: widget.selected,
      onLongPress: widget.onMore,
      onLongPressHint: widget.onMore == null ? null : tr('more choices'),
      child: FocusableActionDetector(
      autofocus: widget.autofocus && Device.isTv,
      onShowHoverHighlight: (v) {
        setState(() => _hover = v);
        _rest(v);
      },
      onShowFocusHighlight: (v) {
        setState(() => _focus = v);
        _rest(v);
        if (v && widget.item != null && Device.isTv) setTvFocus(widget.item);
        if (v && Device.isTv && (SessionScope.maybeOf(context)?.clicks ?? false)) {
          SystemSound.play(SystemSoundType.click);
        }
        // (Scrolling to it is done by the remote's move, smoothFocus in
        // main.dart; a second scroll here fought it and made moves jumpy.)
      },
      actions: {ActivateIntent: CallbackAction<ActivateIntent>(onInvoke: (_) => widget.onTap())},
      mouseCursor: SystemMouseCursors.click,
      child: GestureDetector(
        onTap: () {
          if (Device.isPhone && (SessionScope.maybeOf(context)?.haptics ?? false)) HapticFeedback.selectionClick();
          widget.onTap();
        },
        child: AnimatedScale(
          scale: up ? widget.grow : 1,
          duration: Duration(milliseconds: Device.lite ? 160 : 260),
          curve: Device.lite ? Curves.easeOut : Curves.easeOutBack,
          child: Device.isTv ? _ringed(up, _inside(label)) : _bare(up, _inside(label)),
        ),
      ),
    ),
    );
  }
}

/// The server makes each picture in the size asked for (`?w=`, WebP), so
/// a TV poster is a few KB instead of a full-size JPEG. Older servers just
/// ignore it. `v` goes up when the server makes them better, so devices
/// don't go on showing the copies they kept.
String sized(String url, int width) => url.contains('/images/') && !url.contains('?') ? '$url?w=$width&v=3' : url;

/// The widths the server makes (sized.rs).
const _widths = [240, 300, 360, 480, 600, 720, 960, 1280, 1920, 2560, 3840];

int _roundUp(double px) => _widths.firstWhere((w) => w >= px, orElse: () => _widths.last);

/// The width to ask for: [wanted], or more when it is [drawn] bigger.
int pictureWidth(int wanted, double drawn) {
  // A little extra for cards, which grow when they are pointed at. Not for
  // pictures as wide as the screen: those are fetched ahead at exactly
  // [wanted], and would be loaded a second time.
  final px = wanted < 720 ? drawn * 1.05 : drawn;
  if (px <= wanted) return wanted;
  // TVs have little memory for pictures.
  return math.max(wanted, math.min(_roundUp(px), _widest));
}

int get _widest => Device.lite ? 1280 : (Device.isTv ? 2560 : 3840);

/// How wide the whole picture gets when it fills [box]: a wide one in an
/// upright card is cut off at the sides, and wider than the card.
double coverWidth(String url, int wanted, BoxConstraints box) {
  final w = box.hasBoundedWidth ? box.maxWidth : 0.0;
  if (wanted >= 720 || !box.hasBoundedHeight || !(url.contains('/w1280-') || url.contains('/w300-'))) return w;
  return math.max(w, box.maxHeight * 16 / 9);
}

/// A server picture, at least [width] pixels wide and more where it is drawn
/// bigger (a poster on a 4K monitor). While it loads, a 32-pixel copy (a few
/// hundred bytes) is stretched over the card, which looks like a blurred
/// preview of it.
Widget netImage(String url, {required int width, required Widget fallback, BoxFit fit = BoxFit.cover}) => LayoutBuilder(builder: (context, box) {
      final w = pictureWidth(width, coverWidth(url, width, box) * MediaQuery.devicePixelRatioOf(context));
      final tiny = sized(url, 32);
      return CachedNetworkImage(
        imageUrl: sized(url, w),
        fit: fit,
        // Decode at card size, not the full picture: fast scrolling on a TV
        // otherwise fills its memory with big images.
        memCacheWidth: w,
        fadeInDuration: const Duration(milliseconds: 300),
        // (Not on a TV: twice the pictures to fetch for every card passed.)
        placeholder: (_, _) => tiny == url || Device.isTv
            ? fallback
            : Stack(fit: StackFit.expand, children: [
                fallback,
                CachedNetworkImage(
                  imageUrl: tiny,
                  fit: fit,
                  filterQuality: FilterQuality.medium,
                  fadeInDuration: const Duration(milliseconds: 120),
                  errorWidget: (_, _, _) => const SizedBox(),
                ),
              ]),
        errorWidget: (_, _, _) => fallback,
      );
    });

/// The title as art (TMDB logo, e.g. "1917"), in a box of fixed size so
/// nothing moves when it arrives. While it loads the box stays empty; the
/// title in letters shows only if there is no picture.
class TitleArt extends StatelessWidget {
  final String url;
  final String title;
  final double maxWidth;
  final double height;
  final TextStyle style;
  const TitleArt({required this.url, required this.title, required this.maxWidth, required this.height, required this.style, super.key});

  @override
  Widget build(BuildContext context) => Semantics(
        label: title,
        child: SizedBox(
          width: maxWidth,
          height: height,
          child: CachedNetworkImage(
            imageUrl: sized(url, 960),
            memCacheWidth: 960,
            fit: BoxFit.contain,
            alignment: Alignment.centerLeft,
            fadeInDuration: const Duration(milliseconds: 160),
            placeholderFadeInDuration: Duration.zero,
            placeholder: (_, _) => const SizedBox.expand(),
            errorWidget: (_, _, _) => Align(alignment: Alignment.centerLeft, child: Text(title, maxLines: 2, style: style)),
          ),
        ),
      );
}

/// Warm the pictures (and a show's episode list) a card's page opens with.
void prefetchItem(BuildContext context, Object item) {
  void warm(String? url, int width) {
    if (url == null) return;
    precacheImage(ResizeImage.resizeIfNeeded(width, null, CachedNetworkImageProvider(sized(url, width))), context, onError: (_, _) {});
  }

  // The TV's backdrop above the rows, at the size it is drawn.
  final bw = screenImageWidth(context, fraction: Device.isTv ? 0.74 : 1);
  switch (item) {
    case Film f:
      warm(f.backdropUrl ?? f.posterUrl, bw);
      warm(f.logoUrl, 960);
    case ShowInfo s:
      warm(s.backdropUrl, bw);
      warm(s.logoUrl, 960);
      SessionScope.of(context).prefetchShow(s.id);
    case EpisodeInfo e:
      warm(e.backdropUrl, bw);
  }
}

/// A poster image, or a dark card with the title when there is none.
class Poster extends StatelessWidget {
  final Film film;
  final bool wide;
  final bool label;
  /// Pixels wide to fetch; by default card size.
  final int? imageWidth;
  const Poster(this.film, {this.wide = false, this.label = true, this.imageWidth, super.key});

  @override
  Widget build(BuildContext context) {
    final url = wide ? (film.backdropUrl ?? film.posterUrl) : film.posterUrl;
    final placeholder = Container(
      decoration: const FadeBox(
        gradient: SoftFade(
          begin: Alignment.topLeft,
          end: Alignment.bottomRight,
          colors: [Color(0xFF252A3C), Color(0xFF12141D)],
        ),
      ),
      padding: const EdgeInsets.all(14),
      alignment: label ? Alignment.bottomLeft : Alignment.center,
      child: label
          ? Text(
              film.year == null ? film.title : '${film.title}\n${film.year}',
              style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 15, height: 1.3),
            )
          : const Icon(Icons.movie_outlined, color: Color(0x33FFFFFF), size: 36),
    );
    if (url == null) return placeholder;
    return netImage(url, width: imageWidth ?? (wide ? 720 : (Device.lite ? 240 : 360)), fallback: placeholder);
  }
}

/// How much memory a TV may use for pictures it has shown. While a film plays
/// almost nothing: the posters behind it aren't seen, and the film needs it.
class PictureRoom {
  static int _full = 100 << 20;
  static int _films = 0;

  static void set(int bytes) {
    _full = bytes;
    _apply();
  }

  // (Counted: the next episode's page opens before the one before it closes.)
  static void filmStarts() {
    _films++;
    _apply();
  }

  static void filmEnds() {
    if (_films > 0) _films--;
    _apply();
  }

  static void _apply() => PaintingBinding.instance.imageCache.maximumSizeBytes = _films > 0 ? math.min(_full, 12 << 20) : _full;
}

/// Pixels wide for a picture that fills the screen's width: sharp on a big
/// monitor (the server fetches TMDB's full size above 1280), smaller on the
/// Chromecast.
int screenImageWidth(BuildContext context, {double fraction = 1}) {
  final mq = MediaQuery.of(context);
  final px = mq.size.width * fraction * mq.devicePixelRatio;
  if (Device.lite) return 1280;
  // A TV holds a few of these at once, so there it stops at 2560.
  return math.max(720, _roundUp(Device.isTv ? math.min(px, 2560) : px));
}

/// How much of a film is watched, 0–1.
double watchedPart(Film f) {
  final total = f.durationSecs ?? ((f.runtimeMin ?? 0) * 60.0);
  if (f.positionSecs > 0 && total > 0) return (f.positionSecs / total).clamp(0.0, 1.0);
  return f.watched ? 1 : 0;
}

/// The big heading of a page like Films or Discover.
double pageTitleSize(BuildContext context) => Device.isTv ? 24 : (context.narrow || context.low ? 32 : 40);

/// Room for the title and the year under a poster, also with large text.
double posterText(BuildContext context) {
  final t = MediaQuery.textScalerOf(context);
  return (10 + (t.scale(14) + t.scale(12.5)) * 1.5).ceilToDouble();
}

/// Posters across a page [width] wide, each at most [largest], with exactly
/// the room their text needs whatever their size.
SliverGridDelegateWithFixedCrossAxisCount posterGrid(double width, {required double largest, required double text, bool three = false}) {
  // Phones: three across, closer together.
  final gap = three ? 12.0 : 22.0;
  final across = three ? 3 : math.max(1, (width / (largest + gap)).ceil());
  return SliverGridDelegateWithFixedCrossAxisCount(
    crossAxisCount: across,
    mainAxisSpacing: three ? 18 : 26,
    crossAxisSpacing: gap,
    mainAxisExtent: (width - gap * (across - 1)) / across * 1.5 + text,
  );
}

/// TVs, Films and Shows: seven posters across, low enough that two whole
/// rows show at once, each with a line for the title.
SliverGridDelegateWithFixedCrossAxisCount tvGrid(double width, TextScaler text) {
  const gap = 16.0;
  final across = ((width + gap) / 124).round().clamp(4, 12);
  final poster = (width - gap * (across - 1)) / across;
  return SliverGridDelegateWithFixedCrossAxisCount(
    crossAxisCount: across,
    mainAxisSpacing: 13,
    crossAxisSpacing: gap,
    mainAxisExtent: poster * 1.5 + TvCardTitle.height(text),
  );
}

/// One line under a poster on a TV.
class TvCardTitle extends StatelessWidget {
  final String title;
  const TvCardTitle(this.title, {super.key});

  static const _size = 12.5, _line = 1.3, _above = 5.0;

  static double height(TextScaler text) => (_above + text.scale(_size) * _line).ceilToDouble() + 1;

  @override
  Widget build(BuildContext context) => ExcludeSemantics(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(4, _above, 4, 0),
          child: Text(title, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: _size, height: _line, fontWeight: FontWeight.w500, color: Pal.soft)),
        ),
      );
}

class PosterCard extends StatelessWidget {
  final Film film;
  final VoidCallback onTap;
  final double width;
  final bool autofocus;
  /// The poster flies into the film page (same tag there); unique per row.
  final String? hero;
  /// The title under it on a TV too, where nothing above the posters says it.
  final bool tvTitle;
  const PosterCard({required this.film, required this.onTap, this.width = 150, this.autofocus = false, this.hero, this.tvTitle = false, super.key});

  @override
  Widget build(BuildContext context) => SizedBox(
        width: width,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            AspectRatio(
              aspectRatio: 2 / 3,
              child: Lift(
                onTap: onTap,
                autofocus: autofocus,
                item: film,
                child: Stack(
                  fit: StackFit.expand,
                  children: [
                    if (hero != null && !Device.lite) Hero(tag: hero!, child: Poster(film, label: false)) else Poster(film, label: false),
                    if (watchedPart(film) case final part when part > 0) SeenMark(part),
                  ],
                ),
              ),
            ),
            // On a TV the details sit above the rows instead.
            if (Device.isTv && tvTitle) TvCardTitle(film.title),
            if (!Device.isTv) ExcludeSemantics(child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              const SizedBox(height: 10),
              Text(film.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontWeight: FontWeight.w500, fontSize: 14)),
              if (film.year != null) Text('${film.year}', style: const TextStyle(color: Pal.quiet, fontSize: 12.5)),
            ])),
          ],
        ),
      );
}

/// Landscape card with a progress line, for Continue watching.
/// Long-press (phones), right-click (computers) or hold OK (TV remote) on
/// [child] opens a small menu; a short OK press still does [onTap].
class HoldMenu extends StatefulWidget {
  final Widget child;
  final VoidCallback onTap;
  final String title;
  final List<(IconData, String, VoidCallback)> actions;
  const HoldMenu({required this.child, required this.onTap, required this.title, required this.actions, super.key});

  @override
  State<HoldMenu> createState() => _HoldMenuState();
}

class _HoldMenuState extends State<HoldMenu> {
  Timer? _hold;
  bool _held = false;

  static bool _ok(LogicalKeyboardKey k) =>
      k == LogicalKeyboardKey.select || k == LogicalKeyboardKey.enter || k == LogicalKeyboardKey.gameButtonA;

  KeyEventResult _key(FocusNode _, KeyEvent e) {
    if (!Device.isTv || !_ok(e.logicalKey)) return KeyEventResult.ignored;
    if (e is KeyDownEvent) {
      _held = false;
      _hold?.cancel();
      _hold = Timer(const Duration(milliseconds: 600), () {
        _held = true;
        _menu();
      });
    } else if (e is KeyUpEvent) {
      _hold?.cancel();
      if (!_held) widget.onTap();
      _held = false;
    }
    return KeyEventResult.handled;
  }

  Future<void> _menu() async {
    final picked = await showDialog<VoidCallback>(
      context: context,
      builder: (ctx) => SimpleDialog(
        title: Text(widget.title, maxLines: 2, overflow: TextOverflow.ellipsis),
        backgroundColor: const Color(0xFA12141D),
        children: [
          for (final (i, (icon, label, run)) in widget.actions.indexed)
            ListTile(
              autofocus: i == 0 && Device.isTv,
              leading: Icon(icon, size: 22),
              title: Text(label),
              contentPadding: const EdgeInsets.symmetric(horizontal: 24),
              onTap: () => Navigator.pop(ctx, run),
            ),
        ],
      ),
    );
    picked?.call();
  }

  @override
  void dispose() {
    _hold?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Focus(
        canRequestFocus: false,
        skipTraversal: true,
        onKeyEvent: _key,
        child: MergeSemantics(
          child: Semantics(
            onLongPressHint: tr('more choices'),
            child: GestureDetector(onLongPress: _menu, onSecondaryTap: _menu, child: widget.child),
          ),
        ),
      );
}

class ResumeCard extends StatelessWidget {
  final Film film;
  final VoidCallback onTap;
  final bool autofocus;
  final double width;
  final VoidCallback? onRest;
  const ResumeCard({required this.film, required this.onTap, this.onRest, this.autofocus = false, this.width = 300, super.key});

  @override
  Widget build(BuildContext context) {
    final total = film.durationSecs ?? ((film.runtimeMin ?? 0) * 60.0);
    final done = total > 0 ? (film.positionSecs / total).clamp(0.0, 1.0) : 0.0;
    final left = total > 0 ? ((total - film.positionSecs) / 60).round() : null;
    return SizedBox(
      width: width,
      child: Lift(
        onTap: onTap,
        autofocus: autofocus,
        item: film,
        onRest: onRest,
        child: AspectRatio(
          aspectRatio: 16 / 9,
          child: Stack(
            fit: StackFit.expand,
            children: [
              Poster(film, wide: true, label: false),
              const DecoratedBox(
                decoration: FadeBox(
                  gradient: SoftFade(
                    begin: Alignment.topCenter,
                    end: Alignment.bottomCenter,
                    colors: [Colors.transparent, Color(0xE6000000)],
                    stops: [0.4, 1],
                  ),
                ),
              ),
              Positioned(
                left: 14,
                right: 14,
                bottom: 12,
                child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                  Text(film.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 15)),
                  if (left != null) Text(left < 1 ? tr('Less than a minute left') : tr('{0} min left', [left]), style: const TextStyle(color: Pal.soft, fontSize: 12.5)),
                  const SizedBox(height: 8),
                  ClipRRect(
                    borderRadius: BorderRadius.circular(4),
                    child: LinearProgressIndicator(value: done, minHeight: 4, color: Colors.white, backgroundColor: const Color(0x33FFFFFF)),
                  ),
                ]),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Fades and slides a child in, delayed by its place in a list.
class Reveal extends StatelessWidget {
  final int index;
  final Widget child;
  const Reveal({required this.index, required this.child, super.key});

  @override
  // Not on a TV: rows are built as the remote gets to them, and fading in
  // a whole row of cards while the page moves is what it has no time for.
  Widget build(BuildContext context) => Device.lite || Device.isTv ? child : TweenAnimationBuilder<double>(
        tween: Tween(begin: 0, end: 1),
        duration: Duration(milliseconds: 500 + 60 * index.clamp(0, 10)),
        curve: Curves.easeOutCubic,
        builder: (context, v, c) {
          final t = ((v * (500 + 60 * index.clamp(0, 10)) - 60 * index.clamp(0, 10)) / 500).clamp(0.0, 1.0);
          return Opacity(opacity: t, child: Transform.translate(offset: Offset(0, 18 * (1 - t)), child: c));
        },
        child: child,
      );
}

/// Network art with a dark fallback card.
class Art extends StatelessWidget {
  final String? url;
  final String? label;
  final IconData icon;
  const Art(this.url, {this.label, this.icon = Icons.movie_outlined, super.key});

  @override
  Widget build(BuildContext context) {
    final placeholder = Container(
      decoration: const FadeBox(
        gradient: SoftFade(begin: Alignment.topLeft, end: Alignment.bottomRight, colors: [Color(0xFF252A3C), Color(0xFF12141D)]),
      ),
      padding: const EdgeInsets.all(14),
      alignment: label != null ? Alignment.bottomLeft : Alignment.center,
      child: label != null
          ? Text(label!, style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 15, height: 1.3))
          : Icon(icon, color: const Color(0x33FFFFFF), size: 36),
    );
    if (url == null) return placeholder;
    return netImage(url!, width: 480, fallback: placeholder);
  }
}

/// Poster card for a show, with how much of it has been watched.
/// A film series on a row: its poster with the number of films on it.
class CollectionCard extends StatelessWidget {
  final CollectionInfo collection;
  final VoidCallback onTap;
  final double width;
  const CollectionCard({required this.collection, required this.onTap, this.width = 150, super.key});

  @override
  Widget build(BuildContext context) {
    final c = collection;
    final done = c.watchedCount >= c.filmCount;
    return SizedBox(
      width: width,
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        AspectRatio(
          aspectRatio: 2 / 3,
          child: Lift(
            onTap: onTap,
            item: c,
            child: Stack(fit: StackFit.expand, children: [
              Art(c.posterUrl ?? c.backdropUrl, label: c.name, icon: Icons.collections_bookmark_outlined),
              Positioned(
                top: 8,
                right: 8,
                child: Container(
                  padding: const EdgeInsets.symmetric(horizontal: 9, vertical: 4),
                  decoration: BoxDecoration(
                    color: done ? Colors.white : const Color(0xBF08090D),
                    borderRadius: BorderRadius.circular(20),
                  ),
                  child: Text(
                    done ? '✓ ${c.filmCount}' : count(c.filmCount, 'film'),
                    style: TextStyle(fontSize: 11.5, fontWeight: FontWeight.w600, color: done ? Colors.black : Colors.white),
                  ),
                ),
              ),
            ]),
          ),
        ),
        if (!Device.isTv) ExcludeSemantics(child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          const SizedBox(height: 10),
          Text(c.name, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontWeight: FontWeight.w500, fontSize: 14)),
          Text(
            c.watchedCount == 0 ? count(c.filmCount, 'film') : tr('{0} of {1} watched', [c.watchedCount, c.filmCount]),
            style: const TextStyle(color: Pal.quiet, fontSize: 12.5),
          ),
        ])),
      ]),
    );
  }
}

/// Opens a trailer (a YouTube key) in the YouTube app, or the browser.
Future<void> openTrailer(BuildContext context, String key) async {
  final ok = await launchUrl(Uri.parse('https://www.youtube.com/watch?v=$key'), mode: LaunchMode.externalApplication)
      .catchError((_) => false);
  if (!ok && context.mounted) {
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(tr('No app here can play the trailer (YouTube).'))));
  }
}

/// The age rating as a small outlined badge, e.g. "11" or "PG-13".
class RatingBadge extends StatelessWidget {
  final String text;
  const RatingBadge(this.text, {super.key});

  @override
  Widget build(BuildContext context) => Container(
        padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
        decoration: BoxDecoration(
          border: Border.all(color: const Color(0x80FFFFFF)),
          borderRadius: BorderRadius.circular(6),
        ),
        child: Text(
          RegExp(r'^\d+$').hasMatch(text) ? '$text+' : text,
          style: const TextStyle(fontSize: 12.5, fontWeight: FontWeight.w600, color: Color(0xFFE0E0E6)),
        ),
      );
}

/// What a film's picture or sound is ("Dolby Atmos", "Dolby Vision"), with the
/// double D in front of Dolby's own formats.
class FormatBadge extends StatelessWidget {
  final String text;
  const FormatBadge(this.text, {super.key});

  @override
  Widget build(BuildContext context) {
    const ink = Color(0xFFF2F2F6);
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 11, vertical: 5),
      decoration: BoxDecoration(color: const Color(0xCC1B1E2A), borderRadius: BorderRadius.circular(9)),
      child: Row(mainAxisSize: MainAxisSize.min, children: [
        if (text.startsWith('Dolby ')) ...[
          const CustomPaint(size: Size(18, 12), painter: _DoubleD(ink)),
          const SizedBox(width: 7),
        ],
        Flexible(child: Text(text, style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w600, color: ink))),
      ]),
    );
  }
}

/// The badges under the facts of a film or show. They come a moment after
/// the page, and make their own room.
class FormatBadges extends StatelessWidget {
  final List<String> badges;
  const FormatBadges(this.badges, {super.key});

  @override
  Widget build(BuildContext context) => AnimatedSize(
        duration: const Duration(milliseconds: 220),
        curve: Curves.easeOutCubic,
        alignment: Alignment.topLeft,
        child: badges.isEmpty
            ? const SizedBox.shrink()
            : Padding(
                padding: EdgeInsets.only(top: Device.isTv ? 8 : 10),
                child: Wrap(spacing: 8, runSpacing: 6, children: [for (final b in badges) FormatBadge(b)]),
              ),
      );
}

/// Two D's back to back: flat sides out, round sides in.
class _DoubleD extends CustomPainter {
  final Color color;
  const _DoubleD(this.color);

  @override
  void paint(Canvas canvas, Size size) {
    final r = size.height / 2;
    final paint = Paint()..color = color;
    canvas.drawPath(
      Path()
        ..addArc(Rect.fromLTWH(size.width * 0.46 - 2 * r, 0, 2 * r, 2 * r), -math.pi / 2, math.pi)
        ..lineTo(0, 2 * r)
        ..lineTo(0, 0)
        ..close(),
      paint,
    );
    canvas.drawPath(
      Path()
        ..addArc(Rect.fromLTWH(size.width * 0.54, 0, 2 * r, 2 * r), math.pi / 2, math.pi)
        ..lineTo(size.width, 0)
        ..lineTo(size.width, 2 * r)
        ..close(),
      paint,
    );
  }

  @override
  bool shouldRepaint(_DoubleD old) => old.color != color;
}

class ShowCard extends StatelessWidget {
  final ShowInfo show;
  final VoidCallback onTap;
  final double width;
  /// The title under it on a TV too, like [PosterCard.tvTitle].
  final bool tvTitle;
  const ShowCard({required this.show, required this.onTap, this.width = 150, this.tvTitle = false, super.key});

  @override
  Widget build(BuildContext context) {
    final all = show.episodeCount;
    final seen = show.watchedCount;
    final done = all > 0 && seen >= all;
    return SizedBox(
      width: width,
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        AspectRatio(
          aspectRatio: 2 / 3,
          child: Lift(
            onTap: onTap,
            item: show,
            child: Stack(fit: StackFit.expand, children: [
              Art(show.posterUrl, icon: Icons.tv_rounded),
              if (seen > 0 && all > 0) SeenMark(done ? 1 : seen / all),
            ]),
          ),
        ),
        if (Device.isTv && tvTitle) TvCardTitle(show.title),
        if (!Device.isTv) ExcludeSemantics(child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          const SizedBox(height: 10),
          Text(show.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontWeight: FontWeight.w500, fontSize: 14)),
          Text(
            show.seasonCount == 1 ? tr('1 season') : tr('{0} seasons', [show.seasonCount]),
            style: const TextStyle(color: Pal.quiet, fontSize: 12.5),
          ),
        ])),
      ]),
    );
  }
}

/// Landscape card for the next episode to watch.
class EpisodeCard extends StatelessWidget {
  final EpisodeInfo episode;
  final VoidCallback onTap;
  final VoidCallback? onRest;
  const EpisodeCard({required this.episode, required this.onTap, this.onRest, super.key});

  @override
  Widget build(BuildContext context) {
    final e = episode;
    final total = e.durationSecs ?? ((e.runtimeMin ?? 0) * 60.0);
    final done = total > 0 ? (e.positionSecs / total).clamp(0.0, 1.0) : 0.0;
    final left = total > 0 && e.positionSecs > 0 ? ((total - e.positionSecs) / 60).round() : null;
    final code = 'S${e.season} E${e.episode}${left != null ? tr(' · {0} left', [left < 1 ? tr('under a minute') : '$left min']) : ''}';
    return SizedBox(
      width: 300,
      child: Lift(
        onTap: onTap,
        item: episode,
        onRest: onRest,
        child: AspectRatio(
          aspectRatio: 16 / 9,
          child: Stack(fit: StackFit.expand, children: [
            Art(e.stillUrl ?? e.backdropUrl, icon: Icons.tv_rounded),
            const DecoratedBox(
              decoration: FadeBox(
                gradient: SoftFade(
                  begin: Alignment.topCenter,
                  end: Alignment.bottomCenter,
                  colors: [Colors.transparent, Color(0xE6000000)],
                  stops: [0.35, 1],
                ),
              ),
            ),
            Positioned(
              left: 14,
              right: 14,
              bottom: 12,
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                Text(e.showTitle, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 15)),
                Text(e.title == null ? code : '$code  ${e.title}',
                    maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: Pal.soft, fontSize: 12.5)),
                if (done > 0) ...[
                  const SizedBox(height: 8),
                  ClipRRect(
                    borderRadius: BorderRadius.circular(4),
                    child: LinearProgressIndicator(value: done, minHeight: 4, color: Colors.white, backgroundColor: const Color(0x33FFFFFF)),
                  ),
                ],
              ]),
            ),
          ]),
        ),
      ),
    );
  }
}

/// A text field that works with a TV remote. On phones and computers it is a
/// plain [TextField]. On a TV it is a button you move to with the arrows;
/// pressing it opens a small box with the keyboard, so the remote never gets
/// stuck inside a field.
class TvField extends StatefulWidget {
  final TextEditingController? controller;
  final InputDecoration? decoration;
  final bool obscureText;
  final bool autofocus;
  final bool autocorrect;
  final TextInputType? keyboardType;
  final TextInputAction? textInputAction;
  final ValueChanged<String>? onSubmitted;
  final ValueChanged<String>? onChanged;
  final Iterable<String>? autofillHints;
  final TextStyle? style;
  final TextAlign textAlign;
  final TextCapitalization textCapitalization;
  final List<TextInputFormatter>? inputFormatters;
  final int? minLines;
  final int? maxLines;
  const TvField({
    this.controller,
    this.decoration,
    this.obscureText = false,
    this.autofocus = false,
    this.autocorrect = true,
    this.keyboardType,
    this.textInputAction,
    this.onSubmitted,
    this.onChanged,
    this.autofillHints,
    this.style,
    this.textAlign = TextAlign.start,
    this.textCapitalization = TextCapitalization.none,
    this.inputFormatters,
    this.minLines,
    this.maxLines = 1,
    super.key,
  });
  @override
  State<TvField> createState() => _TvFieldState();
}

class _TvFieldState extends State<TvField> {
  TextEditingController? _own;
  TextEditingController get _c => widget.controller ?? (_own ??= TextEditingController());
  bool _focused = false;

  @override
  void dispose() {
    _own?.dispose();
    super.dispose();
  }

  Widget _field({required bool autofocus, ValueChanged<String>? onSubmitted, TextEditingController? controller}) => TextField(
        controller: controller ?? _c,
        decoration: widget.decoration ?? const InputDecoration(),
        obscureText: widget.obscureText,
        autofocus: autofocus,
        autocorrect: widget.autocorrect,
        keyboardType: widget.keyboardType,
        textInputAction: controller == null ? widget.textInputAction : TextInputAction.done,
        onSubmitted: onSubmitted,
        onChanged: controller == null ? widget.onChanged : null,
        autofillHints: widget.autofillHints,
        style: widget.style,
        textAlign: widget.textAlign,
        textCapitalization: widget.textCapitalization,
        inputFormatters: widget.inputFormatters,
        // (In the TV's own dialog OK must finish, so one line there.)
        minLines: controller == null ? widget.minLines : null,
        maxLines: controller == null ? widget.maxLines : 1,
      );

  /// The phone-style editor (Android's own keyboard). Some TV sticks
  /// (Chromecast 4K) show that keyboard but never give it the remote, so the
  /// TV gets Lunarwave's own keyboard first, with this one behind a button.
  Future<String?> _systemKeyboard(TextEditingController temp, String label) => showDialog<String>(
        context: context,
        builder: (ctx) => AlertDialog(
          backgroundColor: const Color(0xFF141418),
          shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(28)),
          title: label.isEmpty ? null : Text(label),
          content: SizedBox(width: 520, child: _field(autofocus: true, controller: temp, onSubmitted: (v) => Navigator.pop(ctx, v))),
          actions: [
            TextButton(onPressed: () => Navigator.pop(ctx), child: Text(tr('Cancel'))),
            FilledButton(onPressed: () => Navigator.pop(ctx, temp.text), child: Text(tr('OK'))),
          ],
        ),
      );

  Future<void> _edit() async {
    final temp = TextEditingController(text: _c.text);
    final label = widget.decoration?.labelText ?? widget.decoration?.hintText ?? '';
    // The Streamer's own keyboard works fine; the Chromecast 4K (the lite
    // build) shows it but never gives it the remote, so it gets ours.
    Object? v = Device.lite
        ? await showDialog<Object>(
            context: context,
            builder: (ctx) => TvKeyboard(label: label, initial: _c.text, obscure: widget.obscureText),
          )
        : TvKeyboard.system;
    if (v == TvKeyboard.system && mounted) {
      v = await _systemKeyboard(temp, label);
    }
    temp.dispose();
    if (v is! String || !mounted) return;
    final text = v;
    setState(() => _c.text = text);
    widget.onChanged?.call(text);
    if (widget.onSubmitted != null) {
      widget.onSubmitted!(text);
    } else if (widget.textInputAction == TextInputAction.next) {
      FocusScope.of(context).nextFocus();
    }
  }

  @override
  Widget build(BuildContext context) {
    if (!Device.isTv) return _field(autofocus: widget.autofocus, onSubmitted: widget.onSubmitted);
    final shown = widget.obscureText ? '•' * _c.text.length : _c.text;
    final d = widget.decoration ?? const InputDecoration();
    return Semantics(container: true, button: true, child: InkWell(
      autofocus: widget.autofocus,
      borderRadius: BorderRadius.circular(16),
      onFocusChange: (f) => setState(() => _focused = f),
      onTap: _edit,
      child: AnimatedContainer(
        duration: const Duration(milliseconds: 150),
        decoration: BoxDecoration(
          borderRadius: BorderRadius.circular(16),
          border: Border.all(color: _focused ? Colors.white : Colors.transparent, width: 2),
        ),
        child: IgnorePointer(
          child: InputDecorator(
            decoration: d.copyWith(hintText: shown.isEmpty ? d.hintText : null),
            isEmpty: shown.isEmpty,
            child: Text(shown, style: widget.style, textAlign: widget.textAlign, maxLines: 1, overflow: TextOverflow.ellipsis),
          ),
        ),
      ),
    ));
  }
}


/// Lunarwave's own keyboard for the TV remote: letters, digits and what a
/// server address or password needs, moved through with the arrows and typed
/// with OK. A real keyboard (or a phone remote app) can type into it too.
class TvKeyboard extends StatefulWidget {
  final String label;
  final String initial;
  final bool obscure;
  const TvKeyboard({required this.label, required this.initial, this.obscure = false, super.key});

  /// Popped when the person asks for Android's own keyboard instead.
  static const system = Object();

  @override
  State<TvKeyboard> createState() => _TvKeyboardState();
}

class _TvKeyboardState extends State<TvKeyboard> {
  late String _text = widget.initial;
  bool _shift = false;
  bool _show = false;

  static const _rows = [
    ['1', '2', '3', '4', '5', '6', '7', '8', '9', '0'],
    ['q', 'w', 'e', 'r', 't', 'y', 'u', 'i', 'o', 'p'],
    ['a', 's', 'd', 'f', 'g', 'h', 'j', 'k', 'l', '-'],
    ['z', 'x', 'c', 'v', 'b', 'n', 'm', '.', ':', '/'],
  ];

  void _type(String c) => setState(() {
        _text += _shift ? c.toUpperCase() : c;
        _shift = false;
      });
  void _back() => setState(() {
        if (_text.isNotEmpty) _text = _text.characters.skipLast(1).toString();
      });
  void _done() => Navigator.pop(context, _text);

  Widget _key(String label, VoidCallback onTap, {int flex = 1, bool autofocus = false, IconData? icon, String? say, bool strong = false}) => Expanded(
        flex: flex,
        child: Padding(
          padding: const EdgeInsets.all(3),
          child: Material(
            color: strong ? Colors.white : Pal.glass,
            borderRadius: BorderRadius.circular(10),
            clipBehavior: Clip.antiAlias,
            child: InkWell(
              autofocus: autofocus,
              onTap: onTap,
              focusColor: strong ? const Color(0x33000000) : const Color(0x66FFFFFF),
              child: SizedBox(
                height: 38,
                child: Center(
                  child: icon != null
                      ? Icon(icon, size: 20, semanticLabel: say, color: strong ? Colors.black : Colors.white)
                      : Text(label, style: TextStyle(fontSize: 16, fontWeight: FontWeight.w600, color: strong ? Colors.black : Colors.white)),
                ),
              ),
            ),
          ),
        ),
      );

  KeyEventResult _onKey(FocusNode _, KeyEvent e) {
    if (e is KeyUpEvent) return KeyEventResult.ignored;
    final k = e.logicalKey;
    if (k == LogicalKeyboardKey.backspace) {
      _back();
      return KeyEventResult.handled;
    }
    final ch = e.character;
    if (ch != null && ch.length == 1 && ch.codeUnitAt(0) >= 32 && k != LogicalKeyboardKey.space) {
      setState(() => _text += ch);
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  @override
  Widget build(BuildContext context) {
    final shown = widget.obscure && !_show ? '•' * _text.characters.length : _text;
    return Dialog(
      backgroundColor: const Color(0xFF141418),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(24)),
      insetPadding: const EdgeInsets.all(16),
      child: Focus(
        canRequestFocus: false,
        skipTraversal: true,
        onKeyEvent: _onKey,
        child: SizedBox(
          width: 560,
          child: Padding(
            padding: const EdgeInsets.fromLTRB(18, 16, 18, 14),
            child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
              if (widget.label.isNotEmpty)
                Padding(
                  padding: const EdgeInsets.only(left: 4, bottom: 8),
                  child: Text(widget.label, style: const TextStyle(color: Pal.quiet, fontSize: 13)),
                ),
              Container(
                height: 46,
                padding: const EdgeInsets.symmetric(horizontal: 14),
                alignment: Alignment.centerLeft,
                decoration: BoxDecoration(color: const Color(0xFF0B0B0E), borderRadius: BorderRadius.circular(12)),
                child: Text(
                  shown.isEmpty ? ' ' : shown,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(fontSize: 18),
                ),
              ),
              const SizedBox(height: 10),
              for (final (i, row) in _rows.indexed)
                Row(children: [
                  for (final (j, c) in row.indexed) _key(_shift ? c.toUpperCase() : c, () => _type(c), autofocus: i == 1 && j == 0),
                ]),
              Row(children: [
                _key('', () => setState(() => _shift = !_shift), icon: _shift ? Icons.keyboard_capslock_rounded : Icons.arrow_upward_rounded, say: _shift ? tr('Capital letters, on') : tr('Capital letters')),
                _key(_shift ? 'Å' : 'å', () => _type('å')),
                _key(_shift ? 'Ä' : 'ä', () => _type('ä')),
                _key(_shift ? 'Ö' : 'ö', () => _type('ö')),
                _key('@', () => _type('@')),
                _key('_', () => _type('_')),
                _key(tr('space'), () => _type(' '), flex: 2),
                _key('', _back, icon: Icons.backspace_outlined, say: tr('Erase')),
                _key('', _done, icon: Icons.check_rounded, say: tr('Done'), strong: true),
              ]),
              const SizedBox(height: 6),
              Row(children: [
                TextButton(onPressed: () => Navigator.pop(context, TvKeyboard.system), child: Text(tr('Android keyboard'))),
                if (widget.obscure)
                  TextButton(onPressed: () => setState(() => _show = !_show), child: Text(_show ? tr('Hide') : tr('Show'))),
                const Spacer(),
                TextButton(onPressed: () => setState(() => _text = ''), child: Text(tr('Clear'))),
                TextButton(onPressed: () => Navigator.pop(context), child: Text(tr('Cancel'))),
              ]),
            ]),
          ),
        ),
      ),
    );
  }
}


/// How much of the left edge the side menu lies over, for rows that run on
/// under it (Home and Discover).
class UnderMenu extends InheritedWidget {
  final double left;
  const UnderMenu({required this.left, required super.child, super.key});

  static double of(BuildContext context) => context.dependOnInheritedWidgetOfExactType<UnderMenu>()?.left ?? 0;

  @override
  bool updateShouldNotify(UnderMenu old) => old.left != left;
}

/// A sideways row of cards. With a mouse it can be dragged, and arrow
/// buttons show at its ends while the pointer is over it.
class SideRow extends StatefulWidget {
  final double height;
  final double pad;
  final int itemCount;
  final IndexedWidgetBuilder itemBuilder;
  final double gap;
  /// Opens with this one first in sight; needs [itemWidth] (all as wide).
  final int start;
  final double? itemWidth;
  const SideRow({required this.height, required this.pad, required this.itemCount, required this.itemBuilder, this.gap = 20, this.start = 0, this.itemWidth, super.key});

  @override
  State<SideRow> createState() => _SideRowState();
}

class _SideRowState extends State<SideRow> {
  late final _c = ScrollController(initialScrollOffset: widget.start * ((widget.itemWidth ?? 0) + widget.gap));
  bool _hover = false;

  @override
  void initState() {
    super.initState();
    // For the arrows, which a TV doesn't have. (There it built every card of
    // the row again for each frame of a move.)
    if (!Device.isTv) _c.addListener(() => setState(() {}));
  }

  @override
  void dispose() {
    _c.dispose();
    super.dispose();
  }

  void _page(int dir) {
    if (!_c.hasClients) return;
    final p = _c.position;
    final to = (p.pixels + dir * p.viewportDimension * 0.8).clamp(p.minScrollExtent, p.maxScrollExtent);
    _c.animateTo(to, duration: const Duration(milliseconds: 450), curve: Curves.easeOutCubic);
  }

  Widget _arrow(int dir) {
    final p = _c.hasClients ? _c.position : null;
    final show = _hover &&
        p != null &&
        p.hasContentDimensions &&
        (dir < 0 ? p.pixels > p.minScrollExtent + 4 : p.pixels < p.maxScrollExtent - 4);
    return Positioned(
      // Clear of the side menu: under it the arrow can't be pressed, and it
      // goes away as the pointer gets there.
      left: dir < 0 ? 6 + UnderMenu.of(context) : null,
      right: dir > 0 ? 6 : null,
      top: 0,
      bottom: 0,
      child: Center(
        child: AnimatedOpacity(
          opacity: show ? 1 : 0,
          duration: const Duration(milliseconds: 180),
          child: IgnorePointer(
            ignoring: !show,
            child: Material(
              color: const Color(0xCC16161B),
              shape: const CircleBorder(),
              clipBehavior: Clip.antiAlias,
              child: InkWell(
                onTap: () => _page(dir),
                child: Padding(
                  padding: const EdgeInsets.all(10),
                  child: Icon(dir < 0 ? Icons.chevron_left_rounded : Icons.chevron_right_rounded, size: 30, semanticLabel: dir < 0 ? tr('Earlier') : tr('More')),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final list = ScrollConfiguration(
      behavior: ScrollConfiguration.of(context).copyWith(dragDevices: {
        PointerDeviceKind.touch,
        PointerDeviceKind.mouse,
        PointerDeviceKind.trackpad,
        PointerDeviceKind.stylus,
      }),
      child: widget.itemWidth != null
          // (All as wide: far into a long row without building what's before.)
          ? ListView.builder(
              controller: _c,
              scrollDirection: Axis.horizontal,
              clipBehavior: Clip.none,
              padding: EdgeInsets.fromLTRB(widget.pad, 8, math.max(0, widget.pad - widget.gap), 8),
              itemCount: widget.itemCount,
              itemExtent: widget.itemWidth! + widget.gap,
              itemBuilder: (context, i) => Padding(padding: EdgeInsets.only(right: widget.gap), child: widget.itemBuilder(context, i)),
            )
          : ListView.separated(
              controller: _c,
              scrollDirection: Axis.horizontal,
              clipBehavior: Clip.none,
              padding: EdgeInsets.symmetric(horizontal: widget.pad, vertical: 8),
              itemCount: widget.itemCount,
              separatorBuilder: (_, _) => SizedBox(width: widget.gap),
              itemBuilder: widget.itemBuilder,
            ),
    );
    final mouse = !Device.isTv;
    return SizedBox(
      height: widget.height + 24,
      child: !mouse
          ? list
          : MouseRegion(
              onEnter: (_) => setState(() => _hover = true),
              onExit: (_) => setState(() => _hover = false),
              child: Stack(clipBehavior: Clip.none, children: [Positioned.fill(child: list), _arrow(-1), _arrow(1)]),
            ),
    );
  }
}
