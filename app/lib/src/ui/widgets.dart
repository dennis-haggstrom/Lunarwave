import 'package:cached_network_image/cached_network_image.dart';
import 'package:material_ui/material_ui.dart';

import '../rust/api/palantiri.dart';
import 'theme.dart';

/// Lifts and brightens on mouse hover; shows a soft white ring only when
/// reached with a keyboard or TV remote.
class Lift extends StatefulWidget {
  final Widget child;
  final VoidCallback onTap;
  final double radius;
  final bool autofocus;
  const Lift({required this.child, required this.onTap, this.radius = 16, this.autofocus = false, super.key});

  @override
  State<Lift> createState() => _LiftState();
}

class _LiftState extends State<Lift> {
  bool _hover = false;
  bool _focus = false;

  @override
  Widget build(BuildContext context) {
    final up = _hover || _focus;
    return FocusableActionDetector(
      autofocus: widget.autofocus,
      onShowHoverHighlight: (v) => setState(() => _hover = v),
      onShowFocusHighlight: (v) {
        setState(() => _focus = v);
        if (v) Scrollable.ensureVisible(context, alignment: 0.5, duration: const Duration(milliseconds: 300), curve: Curves.easeOutCubic);
      },
      actions: {ActivateIntent: CallbackAction<ActivateIntent>(onInvoke: (_) => widget.onTap())},
      mouseCursor: SystemMouseCursors.click,
      child: GestureDetector(
        onTap: widget.onTap,
        child: AnimatedScale(
          scale: up ? 1.05 : 1,
          duration: const Duration(milliseconds: 260),
          curve: Curves.easeOutBack,
          child: AnimatedContainer(
            duration: const Duration(milliseconds: 260),
            decoration: BoxDecoration(
              borderRadius: BorderRadius.circular(widget.radius + 3),
              border: Border.all(color: _focus ? Colors.white : Colors.transparent, width: 2.5),
              boxShadow: [
                BoxShadow(
                  color: Colors.black.withValues(alpha: up ? 0.7 : 0.35),
                  blurRadius: up ? 30 : 14,
                  offset: Offset(0, up ? 14 : 6),
                ),
              ],
            ),
            padding: const EdgeInsets.all(2),
            child: ClipRRect(borderRadius: BorderRadius.circular(widget.radius), child: widget.child),
          ),
        ),
      ),
    );
  }
}

/// A poster image, or a dark card with the title when there is none.
class Poster extends StatelessWidget {
  final Film film;
  final bool wide;
  final bool label;
  const Poster(this.film, {this.wide = false, this.label = true, super.key});

  @override
  Widget build(BuildContext context) {
    final url = wide ? (film.backdropUrl ?? film.posterUrl) : film.posterUrl;
    final placeholder = Container(
      decoration: const BoxDecoration(
        gradient: LinearGradient(
          begin: Alignment.topLeft,
          end: Alignment.bottomRight,
          colors: [Color(0xFF2A2A31), Color(0xFF121216)],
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
    return CachedNetworkImage(
      imageUrl: url,
      fit: BoxFit.cover,
      fadeInDuration: const Duration(milliseconds: 400),
      placeholder: (_, _) => placeholder,
      errorWidget: (_, _, _) => placeholder,
    );
  }
}

class PosterCard extends StatelessWidget {
  final Film film;
  final VoidCallback onTap;
  final double width;
  final bool autofocus;
  const PosterCard({required this.film, required this.onTap, this.width = 150, this.autofocus = false, super.key});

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
                child: Stack(
                  fit: StackFit.expand,
                  children: [
                    Poster(film, label: false),
                    if (film.watched)
                      const Positioned(
                        top: 8,
                        right: 8,
                        child: CircleAvatar(radius: 12, backgroundColor: Colors.white, child: Icon(Icons.check_rounded, size: 16, color: Colors.black)),
                      ),
                  ],
                ),
              ),
            ),
            const SizedBox(height: 10),
            Text(film.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontWeight: FontWeight.w500, fontSize: 14)),
            if (film.year != null) Text('${film.year}', style: const TextStyle(color: Pal.quiet, fontSize: 12.5)),
          ],
        ),
      );
}

/// Landscape card with a progress line, for Continue watching.
class ResumeCard extends StatelessWidget {
  final Film film;
  final VoidCallback onTap;
  final bool autofocus;
  const ResumeCard({required this.film, required this.onTap, this.autofocus = false, super.key});

  @override
  Widget build(BuildContext context) {
    final total = film.durationSecs ?? ((film.runtimeMin ?? 0) * 60.0);
    final done = total > 0 ? (film.positionSecs / total).clamp(0.0, 1.0) : 0.0;
    final left = total > 0 ? ((total - film.positionSecs) / 60).round() : null;
    return SizedBox(
      width: 300,
      child: Lift(
        onTap: onTap,
        autofocus: autofocus,
        child: AspectRatio(
          aspectRatio: 16 / 9,
          child: Stack(
            fit: StackFit.expand,
            children: [
              Poster(film, wide: true, label: false),
              const DecoratedBox(
                decoration: BoxDecoration(
                  gradient: LinearGradient(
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
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(film.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 15)),
                    if (left != null) Text(left < 1 ? 'Less than a minute left' : '$left min left', style: const TextStyle(color: Pal.quiet, fontSize: 12.5)),
                    const SizedBox(height: 8),
                    ClipRRect(
                      borderRadius: BorderRadius.circular(4),
                      child: LinearProgressIndicator(value: done, minHeight: 4, color: Colors.white, backgroundColor: const Color(0x33FFFFFF)),
                    ),
                  ],
                ),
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
  Widget build(BuildContext context) => TweenAnimationBuilder<double>(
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
