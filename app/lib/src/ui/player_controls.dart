import 'dart:async';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:media_kit/media_kit.dart';

import 'theme.dart';
import 'wave.dart';
import 'trickplay.dart';
import 'widgets.dart';
import '../words.dart';
import 'screen_scale.dart';

/// Lunarwave's own controls for phones and computers (TVs have theirs):
/// a timeline that shows a picture of where you would land, big buttons
/// away from the screen edges, double-tap to skip on phones, and the
/// keyboard and mouse on computers.
class PlayerControls extends StatefulWidget {
  final Player player;
  final bool desktop;
  /// A TV remote drives it (OK, left/right); no pointer.
  final bool tv;
  final String title;
  final String? subtitle;
  final String? logo;

  /// Seconds into the film, and its length (null while unknown).
  final double Function() position;
  final double? Function() duration;
  final Future<void> Function(double secs) seekTo;
  final void Function(double by) jump;

  /// Audio/subtitles, next episode, small window…
  final List<Widget> buttons;
  /// At the top right.
  final Widget? corner;
  final Trickplay? trick;
  final VoidCallback onBack;
  /// Where chapters start (seconds), marked on the bar.
  final List<double> chapters;

  /// Room the screen needs around the edges (rounded corners, gesture bar).
  final EdgeInsets safe;

  const PlayerControls({
    required this.player,
    required this.desktop,
    this.tv = false,
    required this.title,
    this.subtitle,
    this.logo,
    required this.position,
    required this.duration,
    required this.seekTo,
    required this.jump,
    required this.buttons,
    this.corner,
    required this.trick,
    required this.onBack,
    required this.safe,
    this.chapters = const [],
    super.key,
  });

  @override
  State<PlayerControls> createState() => _PlayerControlsState();
}

class _PlayerControlsState extends State<PlayerControls> {
  static const _channel = MethodChannel('com.alexmercerind/media_kit_video');
  bool _visible = true;
  Timer? _hide;

  /// Where the finger (or the mouse button) is on the timeline, 0–1.
  double? _drag;

  /// Where the mouse hovers over the timeline, 0–1.
  double? _hover;

  /// "−10 s" / "+10 s" after a double tap, on that side.
  ({bool right, int at})? _flash;
  Offset? _tapAt;
  bool _fullscreen = false;
  final _focus = FocusNode();
  final List<StreamSubscription> _subs = [];

  @override
  void initState() {
    super.initState();
    _subs.add(widget.player.stream.playing.listen((playing) {
      if (!mounted) return;
      if (!playing) {
        _hide?.cancel();
        setState(() => _visible = true);
      } else {
        _later();
      }
    }));
    _later();
  }

  @override
  void dispose() {
    _hide?.cancel();
    for (final s in _subs) {
      s.cancel();
    }
    _focus.dispose();
    if (_fullscreen) _channel.invokeMethod('Utils.ExitNativeFullscreen').catchError((_) => null);
    super.dispose();
  }

  /// A screen reader is on: the buttons stay, so there is time to find them.
  bool get _spoken => mounted && (MediaQuery.maybeAccessibleNavigationOf(context) ?? false);

  void _later() {
    _hide?.cancel();
    if (_spoken) return;
    _hide = Timer(const Duration(milliseconds: 3500), () {
      if (mounted && widget.player.state.playing && _drag == null && _hover == null) setState(() => _visible = false);
    });
  }

  void _show() {
    if (!_visible) setState(() => _visible = true);
    _later();
  }

  void _toggle() {
    if (_visible && !_spoken) {
      _hide?.cancel();
      setState(() => _visible = false);
    } else {
      _show();
    }
  }

  Future<void> _toggleFullscreen() async {
    try {
      await _channel.invokeMethod(_fullscreen ? 'Utils.ExitNativeFullscreen' : 'Utils.EnterNativeFullscreen');
      setState(() => _fullscreen = !_fullscreen);
    } catch (_) {}
  }

  void _doubleTap() {
    final at = _tapAt;
    if (at == null) return;
    final w = context.size?.width ?? 1;
    if (at.dx > w * 0.35 && at.dx < w * 0.65) {
      widget.player.playOrPause();
      return;
    }
    final right = at.dx >= w * 0.65;
    widget.jump(right ? 10 : -10);
    final stamp = DateTime.now().millisecondsSinceEpoch;
    setState(() => _flash = (right: right, at: stamp));
    Timer(const Duration(milliseconds: 650), () {
      if (mounted && _flash?.at == stamp) setState(() => _flash = null);
    });
  }

  KeyEventResult _key(FocusNode _, KeyEvent e) {
    if (e is KeyUpEvent) return KeyEventResult.ignored;
    final k = e.logicalKey;
    final p = widget.player;
    if (k == LogicalKeyboardKey.space || k == LogicalKeyboardKey.keyK || k == LogicalKeyboardKey.mediaPlayPause ||
        (widget.tv && (k == LogicalKeyboardKey.select || k == LogicalKeyboardKey.enter || k == LogicalKeyboardKey.gameButtonA))) {
      if (e is! KeyRepeatEvent) p.playOrPause();
    } else if (k == LogicalKeyboardKey.arrowLeft || k == LogicalKeyboardKey.keyJ) {
      widget.jump(-10);
    } else if (k == LogicalKeyboardKey.arrowRight || k == LogicalKeyboardKey.keyL) {
      widget.jump(e is KeyRepeatEvent ? 30 : 10);
    } else if (k == LogicalKeyboardKey.arrowUp) {
      p.setVolume((p.state.volume + 10).clamp(0, 100));
    } else if (k == LogicalKeyboardKey.arrowDown) {
      p.setVolume((p.state.volume - 10).clamp(0, 100));
    } else if (k == LogicalKeyboardKey.keyM) {
      p.setVolume(p.state.volume > 0 ? 0 : 100);
    } else if (k == LogicalKeyboardKey.keyF || k == LogicalKeyboardKey.f11) {
      if (e is! KeyRepeatEvent) _toggleFullscreen();
    } else if (k == LogicalKeyboardKey.escape && _fullscreen) {
      _toggleFullscreen();
    } else {
      return KeyEventResult.ignored;
    }
    _show();
    return KeyEventResult.handled;
  }

  static String clock(double secs) {
    final s = secs.round();
    final h = s ~/ 3600, m = (s % 3600) ~/ 60, x = s % 60;
    String two(int v) => v.toString().padLeft(2, '0');
    return h > 0 ? '$h:${two(m)}:${two(x)}' : '$m:${two(x)}';
  }

  @override
  Widget build(BuildContext context) {
    final desktop = widget.desktop;
    final safe = widget.safe;
    final layer = desktop
        ? MouseRegion(
            onHover: (_) => _show(),
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              excludeFromSemantics: _visible,
              onTap: () {
                widget.player.playOrPause();
                _show();
              },
              onDoubleTap: _toggleFullscreen,
            ),
          )
        : GestureDetector(
            behavior: HitTestBehavior.opaque,
            excludeFromSemantics: _visible,
            onTap: _toggle,
            onDoubleTapDown: (d) => _tapAt = d.localPosition,
            onDoubleTap: _doubleTap,
          );

    final controls = StreamBuilder<Duration>(
      stream: widget.player.stream.position,
      builder: (context, _) {
        final pos = widget.position();
        final len = widget.duration();
        final playing = widget.player.state.playing;
        final white = const Color(0xFFFFFFFF);
        // Big and easy to read across a room: where it is, and what's left.
        final time = Text.rich(
          TextSpan(children: [
            TextSpan(text: clock(pos)),
            if (len != null && len > pos)
              TextSpan(text: '   −${clock(len - pos)}', style: const TextStyle(color: Pal.quiet, fontWeight: FontWeight.w500, fontSize: 15)),
          ]),
          style: const TextStyle(color: Colors.white, fontSize: 18, fontWeight: FontWeight.w600, fontFeatures: [FontFeature.tabularFigures()]),
        );
        IconButton round(IconData icon, VoidCallback onTap, {double size = 30, String? tip}) => IconButton(
              tooltip: tip,
              onPressed: () {
                onTap();
                _show();
              },
              iconSize: size,
              icon: Icon(icon, color: white),
            );
        return Container(
          decoration: const BoxDecoration(
            gradient: LinearGradient(
              begin: Alignment.topCenter,
              end: Alignment.bottomCenter,
              colors: [Color(0xA6000000), Color(0x00000000), Color(0x00000000), Color(0xC7000000)],
              stops: [0, 0.22, 0.6, 1], transform: SoftFade(),
            ),
          ),
          padding: EdgeInsets.fromLTRB(safe.left + 12, safe.top + 8, safe.right + 12, safe.bottom + 10),
          child: Column(children: [
            Row(children: [
              IconButton(onPressed: widget.onBack, icon: const Icon(Icons.arrow_back_rounded, color: Colors.white), tooltip: tr('Back')),
              const SizedBox(width: 6),
              Expanded(
                child: Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisSize: MainAxisSize.min, children: [
                  if (widget.logo != null)
                    ConstrainedBox(
                      constraints: BoxConstraints(maxHeight: desktop ? 52 : 40, maxWidth: desktop ? 260 : 200),
                      child: netImage(widget.logo!, width: 520, fit: BoxFit.contain, fallback: Text(widget.title,
                          maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: Colors.white, fontWeight: FontWeight.w600, fontSize: 16))),
                    )
                  else
                    Text(widget.title,
                        maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: Colors.white, fontWeight: FontWeight.w600, fontSize: 16)),
                  if (widget.subtitle != null)
                    Text(widget.subtitle!, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: Pal.quiet, fontSize: 13)),
                ]),
              ),
              ?widget.corner,
            ]),
            const Spacer(),
            if (!desktop)
              Row(mainAxisAlignment: MainAxisAlignment.center, children: [
                round(Icons.replay_10_rounded, () => widget.jump(-10), size: 36, tip: tr('Back 10 seconds')),
                const SizedBox(width: 36),
                Container(
                  decoration: const BoxDecoration(color: Colors.white, shape: BoxShape.circle),
                  child: IconButton(
                    tooltip: playing ? tr('Pause') : tr('Play'),
                    onPressed: () {
                      widget.player.playOrPause();
                      _show();
                    },
                    iconSize: 48,
                    icon: Icon(playing ? Icons.pause_rounded : Icons.play_arrow_rounded, color: Pal.black),
                  ),
                ),
                const SizedBox(width: 36),
                round(Icons.forward_30_rounded, () => widget.jump(30), size: 36, tip: tr('Forward 30 seconds')),
              ]),
            const Spacer(),
            _Timeline(
              position: pos,
              length: len,
              moving: playing && _visible,
              chapters: widget.chapters,
              onStep: (by) => widget.jump(by.toDouble()),
              drag: _drag,
              hover: _hover,
              trick: widget.trick,
              previewWidth: desktop ? 220 : 168,
              onDrag: (f) {
                _hide?.cancel();
                setState(() => _drag = f);
              },
              onDragEnd: () {
                final f = _drag;
                setState(() => _drag = null);
                if (f != null && len != null) widget.seekTo(f * len);
                _later();
              },
              onHover: desktop ? (f) => setState(() => _hover = f) : null,
            ),
            SizedBox(
              height: 48,
              child: Row(children: [
                if (desktop) ...[
                  round(playing ? Icons.pause_rounded : Icons.play_arrow_rounded, widget.player.playOrPause, tip: playing ? tr('Pause') : tr('Play')),
                  const SizedBox(width: 4),
                ] else
                  const SizedBox(width: 8),
                time,
                const Spacer(),
                ...widget.buttons,
                if (desktop) ...[
                  VolumeControl(player: widget.player, onChange: _show),
                  round(_fullscreen ? Icons.fullscreen_exit_rounded : Icons.fullscreen_rounded, _toggleFullscreen,
                      tip: _fullscreen ? tr('Leave full screen') : tr('Full screen')),
                ],
              ]),
            ),
          ]),
        );
      },
    );

    final flash = _flash;
    return Focus(
      focusNode: _focus,
      autofocus: desktop || widget.tv,
      onKeyEvent: desktop || widget.tv ? _key : null,
      child: MouseRegion(
        cursor: _visible || !desktop ? MouseCursor.defer : SystemMouseCursors.none,
        child: Stack(fit: StackFit.expand, children: [
          Positioned.fill(child: _visible ? layer : Semantics(button: true, label: tr('Show the buttons'), onTap: _show, child: ExcludeSemantics(child: layer))),
          if (flash != null)
            Align(
              alignment: flash.right ? const Alignment(0.7, 0) : const Alignment(-0.7, 0),
              child: IgnorePointer(
                child: Container(
                  padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 12),
                  decoration: BoxDecoration(color: const Color(0x99000000), borderRadius: BorderRadius.circular(40)),
                  child: Row(mainAxisSize: MainAxisSize.min, children: [
                    Icon(flash.right ? Icons.fast_forward_rounded : Icons.fast_rewind_rounded, color: Colors.white),
                    const SizedBox(width: 6),
                    Text(flash.right ? '+10 s' : '−10 s', style: const TextStyle(color: Colors.white, fontWeight: FontWeight.w600)),
                  ]),
                ),
              ),
            ),
          IgnorePointer(
            ignoring: !_visible,
            child: AnimatedOpacity(
              opacity: _visible ? 1 : 0,
              duration: const Duration(milliseconds: 220),
              child: controls,
            ),
          ),
        ]),
      ),
    );
  }
}

/// The seek bar: a thick, easy-to-grab line; while dragging (or hovering
/// with a mouse) a picture of that moment floats above it.
class _Timeline extends StatelessWidget {
  final double position;
  final double? length;
  /// It plays, and the controls are in view: the line waves.
  final bool moving;
  final List<double> chapters;
  final double? drag;
  final double? hover;
  final Trickplay? trick;
  final double previewWidth;
  final ValueChanged<double> onDrag;
  final VoidCallback onDragEnd;
  final ValueChanged<double?>? onHover;
  /// Screen readers: 30 seconds forward or back.
  final ValueChanged<int> onStep;

  const _Timeline({
    required this.position,
    required this.length,
    required this.moving,
    this.chapters = const [],
    required this.onStep,
    required this.drag,
    required this.hover,
    required this.trick,
    required this.previewWidth,
    required this.onDrag,
    required this.onDragEnd,
    required this.onHover,
  });

  @override
  Widget build(BuildContext context) {
    final len = length;
    return LayoutBuilder(builder: (context, c) {
      const side = 14.0;
      final w = c.maxWidth - side * 2;
      double frac(Offset p) => ((p.dx - side) / w).clamp(0.0, 1.0);
      final played = len == null || len <= 0 ? 0.0 : (position / len).clamp(0.0, 1.0);
      final shown = drag ?? played;
      final active = drag != null;
      final peek = drag ?? hover;
      final bar = SizedBox(
        height: 44,
        child: Stack(clipBehavior: Clip.none, alignment: Alignment.centerLeft, children: [
          Positioned(
            left: side,
            right: side,
            top: 0,
            bottom: 0,
            // Thicker under a finger or the mouse.
            child: TweenAnimationBuilder<double>(
              tween: Tween(end: active ? 1 : (hover != null ? .5 : 0)),
              duration: const Duration(milliseconds: 150),
              builder: (_, big, _) => WaveLine(
                value: shown,
                moving: moving && !active,
                height: 44,
                thick: 6 + 3 * big,
                knob: 10 + 4 * big,
                marks: [
                  if (len != null && len > 0)
                    for (final c in chapters)
                      if (c > 1 && c < len - 1) c / len,
                ],
              ),
            ),
          ),
          if (peek != null && len != null && len > 0)
            Positioned(
              left: (side + w * peek - previewWidth / 2).clamp(0.0, (c.maxWidth - previewWidth).clamp(0.0, double.infinity)),
              bottom: 40,
              width: previewWidth,
              child: IgnorePointer(
                child: TrickFrame(
                  trick: trick,
                  secs: peek * len,
                  width: previewWidth,
                  label: _PlayerControlsState.clock(peek * len),
                ),
              ),
            ),
        ]),
      );
      if (len == null || len <= 0) return bar;
      return Semantics(
        container: true,
        slider: true,
        label: tr('Place in the film'),
        value: tr('{0} of {1}', [_PlayerControlsState.clock(position), _PlayerControlsState.clock(len)]),
        increasedValue: _PlayerControlsState.clock((position + 30).clamp(0, len)),
        decreasedValue: _PlayerControlsState.clock((position - 30).clamp(0, len)),
        onIncrease: () => onStep(30),
        onDecrease: () => onStep(-30),
        excludeSemantics: true,
        child: MouseRegion(
        cursor: SystemMouseCursors.click,
        onHover: onHover == null ? null : (e) => onHover!(frac(e.localPosition)),
        onExit: onHover == null ? null : (_) => onHover!(null),
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onHorizontalDragStart: (d) => onDrag(frac(d.localPosition)),
          onHorizontalDragUpdate: (d) => onDrag(frac(d.localPosition)),
          onHorizontalDragEnd: (_) => onDragEnd(),
          onHorizontalDragCancel: onDragEnd,
          onTapDown: (d) => onDrag(frac(d.localPosition)),
          onTapUp: (_) => onDragEnd(),
          onTapCancel: () {},
          child: bar,
        ),
      ),
      );
    });
  }
}

/// Computers: the speaker button (mute) and the volume slider.
class VolumeControl extends StatelessWidget {
  final Player player;
  final VoidCallback onChange;
  /// What the speaker button does, instead of going between 0 and 100.
  final VoidCallback? onMute;
  const VolumeControl({required this.player, required this.onChange, this.onMute, super.key});

  @override
  Widget build(BuildContext context) => StreamBuilder<double>(
        stream: player.stream.volume,
        initialData: player.state.volume,
        builder: (context, snap) {
          final v = snap.data ?? 100;
          return Row(mainAxisSize: MainAxisSize.min, children: [
            IconButton(
              tooltip: v > 0 ? tr('Mute') : tr('Sound on'),
              onPressed: () {
                if (onMute case final mute?) {
                  mute();
                } else {
                  player.setVolume(v > 0 ? 0 : 100);
                }
                onChange();
              },
              icon: Icon(v == 0 ? Icons.volume_off_rounded : (v < 50 ? Icons.volume_down_rounded : Icons.volume_up_rounded), color: Colors.white),
            ),
            SizedBox(
              width: 96,
              child: SliderTheme(
                data: const SliderThemeData(
                  trackHeight: 3,
                  activeTrackColor: Colors.white,
                  inactiveTrackColor: Color(0x40FFFFFF),
                  thumbColor: Colors.white,
                  overlayShape: RoundSliderOverlayShape(overlayRadius: 12),
                  thumbShape: RoundSliderThumbShape(enabledThumbRadius: 6),
                ),
                child: Slider(
                  semanticFormatterCallback: (x) => tr('Volume {0} percent', [x.round()]),
                  value: v.clamp(0, 100),
                  max: 100,
                  onChanged: (x) {
                    player.setVolume(x);
                    onChange();
                  },
                ),
              ),
            ),
          ]);
        },
      );
}

/// Small gaps in the seek bar where chapters start.
class ChapterTicks extends StatelessWidget {
  final List<double> chapters;
  final double length;
  final double height;
  const ChapterTicks({required this.chapters, required this.length, this.height = 8, super.key});

  @override
  Widget build(BuildContext context) => SizedBox(
        height: height,
        child: LayoutBuilder(
          builder: (context, c) => Stack(children: [
            for (final s in chapters)
              if (s > 1 && s < length - 1)
                Positioned(
                  left: c.maxWidth * s / length - 1.5,
                  top: 0,
                  bottom: 0,
                  child: Container(width: 3, color: const Color(0xCC000000)),
                ),
          ]),
        ),
      );
}
