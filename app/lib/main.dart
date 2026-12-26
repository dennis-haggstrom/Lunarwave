import 'dart:async';
import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:media_kit/media_kit.dart';
import 'package:path_provider/path_provider.dart';

import 'src/cast.dart';
import 'src/device.dart';
import 'src/rust/api/palantiri.dart' show setCacheDir;
import 'src/rust/frb_generated.dart';
import 'src/self_update.dart';
import 'src/session.dart';
import 'src/updates.dart';
import 'src/ui/home.dart';
import 'src/ui/player.dart' show WarmPlayer;
import 'src/ui/screen_scale.dart';
import 'src/ui/sign_in.dart';
import 'src/ui/wave.dart';
import 'src/ui/theme.dart';
import 'src/ui/tv.dart';
import 'src/words.dart';

Future<void> main(List<String> args) async {
  if (Platform.isWindows && args.length >= 5 && args.first == '--finish-update') {
    await finishWindowsUpdate(args);
    exit(0);
  }
  if (Platform.isWindows && await startsLater()) exit(0);
  WidgetsFlutterBinding.ensureInitialized();
  // The logo waves from the first picture on, while the rest gets ready.
  runApp(const ScreenScale(child: StartCurtain()));
  // (Not for long: started in the background there may be no picture yet.)
  await WidgetsBinding.instance.endOfFrame.timeout(const Duration(milliseconds: 500), onTimeout: () {});
  MediaKit.ensureInitialized();
  await RustLib.init();
  // Saved copies of Home, Films and Shows: the app opens on them at once.
  try {
    setCacheDir(dir: (await getApplicationSupportDirectory()).path);
  } catch (_) {}
  await Device.get(); // TV or not, before the first screen
  unawaited(ensureStartMenuShortcut());
  unawaited(SelfUpdate.init());
  if (Device.isTv) _calmTheRemote();
  // --dart-define=PALANTIRI_FRAMELOG=true prints slow frames (testing).
  if (const bool.fromEnvironment('PALANTIRI_FRAMELOG')) {
    SchedulerBinding.instance.addTimingsCallback((ts) {
      for (final t in ts) {
        if (t.buildDuration.inMilliseconds > 30) {
          debugPrint('SLOW build ${t.buildDuration.inMilliseconds} ms, raster ${t.rasterDuration.inMilliseconds} ms');
        }
      }
    });
  }
  final session = await Session.restore();
  session.onSignedOut = () => _nav.currentState?.popUntil((r) => r.isFirst);
  // Back in the app after a while: still signed in? (Someone may have signed
  // this device out from another one.)
  var checked = DateTime.now();
  AppLifecycleListener(onResume: () {
    if (!session.signedIn || DateTime.now().difference(checked).inSeconds < 60) return;
    checked = DateTime.now();
    unawaited(session.recheck());
  });
  if (Platform.isAndroid && !Device.isTv) _spareThePhone();
  language.addListener(_sayItAgain);
  runApp(PalantiriApp(session: session));
  // Finds Chromecasts and Google TVs in the background (phones, tablets).
  unawaited(Cast.init());
}

final _nav = GlobalKey<NavigatorState>();

/// Another language: every page that is open says its words again, and stays
/// where it is.
void _sayItAgain() {
  void again(Element e) {
    e.markNeedsBuild();
    e.visitChildren(again);
  }

  WidgetsBinding.instance.rootElement?.visitChildren(again);
}

class PalantiriApp extends StatelessWidget {
  final Session session;
  const PalantiriApp({required this.session, super.key});


  /// Computers: Escape goes back a page, like the back arrow (the player and
  /// dialogs handle it themselves first).
  Widget _escapeGoesBack(Widget child) => !(Platform.isWindows || Platform.isLinux || Platform.isMacOS) || Device.isTv
      ? child
      : CallbackShortcuts(
          bindings: {const SingleActivator(LogicalKeyboardKey.escape): () => _nav.currentState?.maybePop()},
          child: child,
        );

  @override
  Widget build(BuildContext context) {
    return SessionScope(
      session: session,
      child: ValueListenableBuilder(
        valueListenable: language,
        builder: (context, speaks, child) => MaterialApp(
          title: 'Lunarwave',
          locale: Locale(speaks),
          supportedLocales: [for (final l in appLanguages.keys) Locale(l)],
          localizationsDelegates: GlobalMaterialLocalizations.delegates,
          debugShowCheckedModeBanner: false,
          theme: lunarwaveTheme(),
          builder: (context, child) => ScreenScale(child: StartCurtain(waitForHome: session.signedIn, child: TvScreensaver(child: LookBar(session: session, child: Shortcuts(
            shortcuts: const {
              // Not on repeats: holding OK (for a menu) must not also press
              // whatever the menu puts the focus on.
              SingleActivator(LogicalKeyboardKey.select, includeRepeats: false): ActivateIntent(),
              SingleActivator(LogicalKeyboardKey.gameButtonA, includeRepeats: false): ActivateIntent(),
            },
            child: FocusTraversalGroup(
              policy: RowTraversalPolicy(requestFocusCallback: smoothFocus),
              child: RemoteFocus(child: _escapeGoesBack(child!)),
            ),
          ))))),
          navigatorKey: _nav,
          home: ListenableBuilder(
            listenable: session,
            builder: (context, _) => RayGate(
              open: session.signedIn,
              child: session.signedIn ? HomePage(key: ValueKey('home-${session.user?.id}')) : const SignInPage(key: ValueKey('sign-in')),
            ),
          ),
        ),
      ),
    );
  }
}

/// While an Admin sees the app as someone else: whose eyes these are, and
/// the way back. (On a TV that is under Account, where the remote can go.)
class LookBar extends StatelessWidget {
  final Session session;
  final Widget child;
  const LookBar({required this.session, required this.child, super.key});

  @override
  Widget build(BuildContext context) => ListenableBuilder(
        listenable: session,
        child: child,
        // The same shape with and without the bar, so the pages stay as they are.
        builder: (context, page) => Column(children: [
          if (session.looking)
            Material(
              color: Pal.amber,
              child: SafeArea(
                bottom: false,
                child: Padding(
                  padding: const EdgeInsets.fromLTRB(16, 4, 8, 4),
                  child: Row(children: [
                    const Icon(Icons.visibility_rounded, size: 20, color: Colors.black),
                    const SizedBox(width: 10),
                    Expanded(
                      child: Text(tr('You see this as {0}. Nothing is saved.', [session.user?.name]),
                          maxLines: 2, overflow: TextOverflow.ellipsis, style: const TextStyle(color: Colors.black, fontWeight: FontWeight.w600)),
                    ),
                    if (Device.isTv)
                      Text(tr('Stop it under Settings'), style: TextStyle(color: Colors.black))
                    else
                      TextButton(
                        style: TextButton.styleFrom(foregroundColor: Colors.black),
                        onPressed: session.stopLooking,
                        child: Text(tr('Stop'), style: TextStyle(fontWeight: FontWeight.w800)),
                      ),
                  ]),
                ),
              ),
            ),
          Expanded(
            key: const ValueKey('page'),
            child: MediaQuery.removePadding(context: context, removeTop: session.looking, child: page!),
          ),
        ]),
      );
}

/// With a TV remote nothing happens until something has focus: the first
/// arrow press puts focus on the first thing that can take it.
class RemoteFocus extends StatefulWidget {
  final Widget child;
  const RemoteFocus({required this.child, super.key});
  @override
  State<RemoteFocus> createState() => _RemoteFocusState();
}

class _RemoteFocusState extends State<RemoteFocus> {
  static final _keys = {
    LogicalKeyboardKey.arrowUp,
    LogicalKeyboardKey.arrowDown,
    LogicalKeyboardKey.arrowLeft,
    LogicalKeyboardKey.arrowRight,
    LogicalKeyboardKey.select,
  };

  bool _onKey(KeyEvent e) {
    // A held OK repeats; nothing may treat those as new presses (a menu
    // opened by holding OK would pick its first choice at once).
    if (e is KeyRepeatEvent &&
        (e.logicalKey == LogicalKeyboardKey.select || e.logicalKey == LogicalKeyboardKey.enter ||
            e.logicalKey == LogicalKeyboardKey.numpadEnter || e.logicalKey == LogicalKeyboardKey.gameButtonA)) {
      return true;
    }
    if (e is! KeyDownEvent || !_keys.contains(e.logicalKey)) return false;
    final now = FocusManager.instance.primaryFocus;
    if (now != null && now is! FocusScopeNode && now.context != null && now.context!.mounted) return false;
    final scope = now is FocusScopeNode ? now : FocusManager.instance.rootScope;
    // Start at the top left of the screen (the first tab), like a TV app.
    final all = scope.traversalDescendants
        .where((n) => n.canRequestFocus && !n.skipTraversal && n is! FocusScopeNode && n.context != null && !n.rect.isEmpty)
        .toList();
    if (all.isEmpty) return false;
    all.sort((a, b) {
      final dy = a.rect.top - b.rect.top;
      if (dy.abs() > 24) return dy.sign.toInt();
      return a.rect.left.compareTo(b.rect.left);
    });
    all.first.requestFocus();
    return true;
  }

  // Keys reach this only while nothing below it has focus (the page's own
  // scope is focused), and handling them here stops the arrow from also
  // moving focus a second step.
  @override
  Widget build(BuildContext context) => Focus(
        canRequestFocus: false,
        skipTraversal: true,
        onKeyEvent: (_, e) => _onKey(e) ? KeyEventResult.handled : KeyEventResult.ignored,
        child: widget.child,
      );
}

/// Up and down go to the next row, the way a TV app should: the nearest
/// row above or below, then the item in it closest sideways. (Flutter's own
/// rule prefers items straight above or below, which can skip several rows.)
class RowTraversalPolicy extends ReadingOrderTraversalPolicy {
  RowTraversalPolicy({super.requestFocusCallback});

  @override
  bool inDirection(FocusNode currentNode, TraversalDirection direction) {
    final scope = currentNode.nearestScope;
    if (scope == null) return super.inDirection(currentNode, direction);
    final cur = currentNode.rect;
    if (direction == TraversalDirection.left || direction == TraversalDirection.right) {
      // Sideways stays in the row: nothing happens at its end.
      final right = direction == TraversalDirection.right;
      final same = scope.traversalDescendants
          .where((n) => n != currentNode && n.canRequestFocus && !n.skipTraversal && n is! FocusScopeNode && n.context != null)
          .where((n) => !n.rect.isEmpty && (n.rect.center.dy - cur.center.dy).abs() <= cur.height / 2)
          .where((n) => right ? n.rect.center.dx > cur.center.dx + 1 : n.rect.center.dx < cur.center.dx - 1)
          .toList();
      if (same.isEmpty) {
        // The next item of a long row may not be built yet: slide the row
        // along and try again.
        final row = Scrollable.maybeOf(currentNode.context!);
        if (row != null && row.position.axis == Axis.horizontal && _nudge(row, right, currentNode, direction)) return true;
        return false;
      }
      same.sort((a, b) => (a.rect.center.dx - cur.center.dx).abs().compareTo((b.rect.center.dx - cur.center.dx).abs()));
      requestFocusCallback(
        same.first,
        alignmentPolicy: right ? ScrollPositionAlignmentPolicy.keepVisibleAtEnd : ScrollPositionAlignmentPolicy.keepVisibleAtStart,
      );
      return true;
    }
    final down = direction == TraversalDirection.down;
    final candidates = scope.traversalDescendants
        .where((n) => n != currentNode && n.canRequestFocus && !n.skipTraversal && n is! FocusScopeNode && n.context != null)
        .where((n) => !n.rect.isEmpty)
        // Really above or below: past the middle of the current item, so a
        // button on the same row (a channel's star) never counts.
        .where((n) => down ? n.rect.top >= cur.center.dy : n.rect.bottom <= cur.center.dy)
        .toList();
    // Rows in the same scrolling list come first: a row that has slid up
    // under the fixed tabs is still the one above, even if the tabs sit lower
    // on screen than its top edge.
    final list = _verticalList(currentNode.context);
    if (list != null) {
      final inList = candidates.where((n) => identical(_verticalList(n.context), list)).toList();
      if (inList.isNotEmpty) {
        candidates
          ..clear()
          ..addAll(inList);
      } else if (_nudge(list, down, currentNode, direction)) {
        // The next row isn't built yet (lists only build what is near the
        // screen): scroll towards it and try again, rather than getting
        // stuck or leaping to the top bar.
        return true;
      }
    }
    if (candidates.isEmpty) return false;
    // The nearest row…
    final edge = down
        ? candidates.map((n) => n.rect.top).reduce((a, b) => a < b ? a : b)
        : candidates.map((n) => n.rect.top).reduce((a, b) => a > b ? a : b);
    final row = candidates.where((n) => (n.rect.top - edge).abs() <= 24).toList();
    // …and in it, the item closest sideways.
    row.sort((a, b) => (a.rect.center.dx - cur.center.dx).abs().compareTo((b.rect.center.dx - cur.center.dx).abs()));
    requestFocusCallback(
      row.first,
      alignmentPolicy: down ? ScrollPositionAlignmentPolicy.keepVisibleAtEnd : ScrollPositionAlignmentPolicy.keepVisibleAtStart,
    );
    return true;
  }
}

/// Scrolls [list] a little towards [forward] when it can go further, then
/// repeats the move once the new items are built. False at the list's end.
bool _nudge(ScrollableState list, bool forward, FocusNode node, TraversalDirection direction) {
  final pos = list.position;
  final room = forward ? pos.maxScrollExtent - pos.pixels : pos.pixels - pos.minScrollExtent;
  // Lists build what is on screen plus ~250 px around it; with less left to
  // scroll than that, everything is already built and there is nothing to
  // find: stay put (it used to creep into the empty space at the end).
  if (room <= 260) return false;
  // Never scroll the item the remote is on out of sight: at the real end of
  // a list (only empty space left) this stops, and the press does nothing.
  final box = list.context.findRenderObject();
  if (box is! RenderBox || !box.hasSize) return false;
  final view = box.localToGlobal(Offset.zero) & box.size;
  final cur = node.rect;
  final vertical = pos.axis == Axis.vertical;
  final keep = forward
      ? (vertical ? cur.top - view.top : cur.left - view.left) - 8
      : (vertical ? view.bottom - cur.bottom : view.right - cur.right) - 8;
  final by = [pos.viewportDimension * 0.4, room, keep].reduce((a, b) => a < b ? a : b);
  if (by < 40) return false;
  // A nudge that leads to another nudge is fine a few times (a long way to
  // the next row), but never without end: when the list didn't actually
  // move, or after 8 in a row, stop. (An endless chain of these, each one
  // measuring every card on the page, froze the Streamer until Android
  // closed the app.)
  final now = DateTime.now();
  if (_nudgeAt == null || now.difference(_nudgeAt!) > const Duration(seconds: 1)) _nudgeChain = 0;
  _nudgeAt = now;
  if (++_nudgeChain > 8) return false;
  final from = pos.pixels;
  pos.animateTo(pos.pixels + (forward ? by : -by), duration: const Duration(milliseconds: 160), curve: Curves.easeOut).then((_) {
    if ((pos.pixels - from).abs() < 1) return;
    // After the new items are built and laid out, not straight away.
    SchedulerBinding.instance.addPostFrameCallback((_) {
      if (node.hasPrimaryFocus && node.context != null && node.context!.mounted) {
        FocusTraversalGroup.maybeOf(node.context!)?.inDirection(node, direction);
      }
    });
    SchedulerBinding.instance.ensureVisualUpdate();
  });
  return true;
}

DateTime? _nudgeAt;
int _nudgeChain = 0;

ScrollableState? _verticalList(BuildContext? ctx) {
  if (ctx == null) return null;
  var s = Scrollable.maybeOf(ctx);
  while (s != null && s.position.axis != Axis.vertical) {
    s = Scrollable.maybeOf(s.context);
  }
  return s;
}

Object? _lastRow;

/// Moving with the arrows, the way Jellyfin's TV app does it:
/// - up/down to another row slides that row to the same spot near the top,
/// - left/right stays in the row and only scrolls the row sideways,
/// and every move glides instead of jumping.
/// Room kept above a row / a grid card at the top of the list. No more than
/// this: what is above would show as a strip, and many TVs cut off the
/// outermost few percent of the picture, so a row has to end well above the
/// bottom. (A row has room above its heading already.)
const _rowGap = 0.0;
const _cardGap = 14.0;

/// How much a TV may cut off at the bottom.
const _tvEdge = 24.0;

void smoothFocus(FocusNode node, {ScrollPositionAlignmentPolicy? alignmentPolicy, double? alignment, Duration? duration, Curve? curve}) {
  node.requestFocus();
  final ctx = node.context;
  if (ctx == null) return;
  final object = ctx.findRenderObject();
  if (object == null || !object.attached) return;
  const glide = Duration(milliseconds: 240);
  // The row: the sideways list the item sits in. Otherwise the block of the
  // page it belongs to (the big card for its Play and More buttons), as long
  // as that block fits on screen.
  ScrollableState? row = Scrollable.maybeOf(ctx);
  if (row != null && row.position.axis != Axis.horizontal) row = null;
  RenderObject? block;
  {
    // For a row too: its block holds the row's heading, so sliding the
    // block into place keeps the heading in sight above the posters.
    RenderObject? r = row?.context.findRenderObject() ?? object;
    while (r != null && r.parent is! RenderSliver) {
      r = r.parent;
    }
    final list = _verticalList(ctx);
    // (With the room kept above it.)
    if (r is RenderBox && r.hasSize && list != null && r.size.height + (row != null ? _rowGap : _cardGap) <= list.position.viewportDimension) {
      block = r;
    }
  }
  final rowKey = row ?? block ?? node;
  // (A row's identity is the row itself, not the block around it.)
  final newRow = !identical(rowKey, _lastRow);
  _lastRow = rowKey;
  var s = Scrollable.maybeOf(ctx);
  while (s != null) {
    final pos = s.position;
    if (pos.axis == Axis.horizontal) {
      pos.ensureVisible(
        object,
        alignmentPolicy: alignmentPolicy ?? ScrollPositionAlignmentPolicy.keepVisibleAtEnd,
        duration: glide,
        curve: Curves.easeOutCubic,
      );
    } else if (newRow && (row != null || block != null)) {
      // Slide the row's block (heading and posters) or the block to the
      // same spot near the top, showing all of it, with room under the fixed
      // bar for the heading. Near the start of the page, go all the way up so
      // the page's own top (headings, tabs) comes back too.
      final target = block ?? row!.context.findRenderObject()!;
      final viewport = RenderAbstractViewport.maybeOf(target);
      if (viewport != null) {
        final reveal = viewport.getOffsetToReveal(target, 0.0).offset;
        // A page without the bar starts at the edge of the screen, which
        // the TV may cut off.
        final box = s.context.findRenderObject();
        final edge = Device.isTv && box is RenderBox && box.localToGlobal(Offset.zero).dy < _tvEdge ? _tvEdge : 0.0;
        var to = reveal - edge - (block != null && row != null ? _rowGap : _cardGap);
        // (Only when it is all in sight from there.)
        final fits = reveal + target.paintBounds.height <= pos.viewportDimension - (Device.isTv ? _tvEdge : 0);
        if (to < pos.viewportDimension * 0.35 && fits) to = pos.minScrollExtent;
        to = to.clamp(pos.minScrollExtent, pos.maxScrollExtent);
        if ((to - pos.pixels).abs() > 1) pos.animateTo(to, duration: glide, curve: Curves.easeOutCubic);
      }
    } else if (row == null && block == null) {
      // Something inside a block taller than the screen: just keep it in view.
      pos.ensureVisible(
        object,
        alignmentPolicy: alignmentPolicy ?? ScrollPositionAlignmentPolicy.keepVisibleAtEnd,
        duration: glide,
        curve: Curves.easeOutCubic,
      );
    }
    s = Scrollable.maybeOf(s.context);
  }
}

/// Phones ran out of memory: pictures get a limit there too, and what
/// isn't needed is let go when the app is put away or Android asks for it.
void _spareThePhone() {
  final cache = PaintingBinding.instance.imageCache;
  cache.maximumSizeBytes = 64 << 20;
  cache.maximumSize = 500;
  AppLifecycleListener(onHide: () {
    // A film in the small window goes on, with its page.
    if (Device.pip.value) return;
    cache.clear();
    WarmPlayer.drop();
  });
}

/// TVs: a held arrow repeats ~30 times a second, and every step moves focus,
/// scrolls and loads pictures. That froze (and on small TVs crashed) the app
/// when holding left/right along a row. Held arrows now step at most every
/// 110 ms, and pictures in memory are kept to a size a TV can hold.
void _calmTheRemote() {
  final cache = PaintingBinding.instance.imageCache;
  cache.maximumSizeBytes = (Device.lite ? 48 : 80) << 20;
  cache.maximumSize = Device.lite ? 300 : 400;
  var last = Duration.zero;
  final arrows = {
    LogicalKeyboardKey.arrowLeft,
    LogicalKeyboardKey.arrowRight,
    LogicalKeyboardKey.arrowUp,
    LogicalKeyboardKey.arrowDown,
  };
  // A move waits for its frame: arrows that arrive while the last move is
  // still being drawn are dropped instead of piling up. A pile of queued
  // presses kept the app busy so long that Android closed it for not
  // answering the remote (Google TV Streamer, Dec 21).
  var busy = false;
  // How long this box takes to draw a frame, measured as it runs: a fast
  // box (the Streamer) gets held arrows at full speed, a slow one (the
  // Chromecast 4K) stays calm.
  var frameMs = 16.0;
  SchedulerBinding.instance.addTimingsCallback((ts) {
    for (final t in ts) {
      frameMs = frameMs * 0.9 + t.totalSpan.inMicroseconds / 1000 * 0.1;
    }
  });
  int repeatGap() => Device.lite ? 110 : (frameMs * 4).clamp(55, 110).round();
  int minGap() => Device.lite ? 70 : (frameMs * 2.5).clamp(35, 70).round();
  final clock = Stopwatch()..start();
  var lastAt = -1000;
  HardwareKeyboard.instance.addHandler((e) {
    if (!arrows.contains(e.logicalKey)) return false;
    if (e is KeyUpEvent) return false;
    final now = clock.elapsedMilliseconds;
    if (e is KeyDownEvent) last = e.timeStamp;
    if (e is KeyRepeatEvent) {
      if (e.timeStamp - last < Duration(milliseconds: repeatGap())) return true; // swallowed
      last = e.timeStamp;
    }
    if (busy || now - lastAt < minGap()) return true; // swallowed
    lastAt = now;
    busy = true;
    SchedulerBinding.instance.addPostFrameCallback((_) => busy = false);
    SchedulerBinding.instance.ensureVisualUpdate();
    // Never stay stuck if no frame comes (nothing changed on screen).
    Timer(const Duration(milliseconds: 400), () => busy = false);
    return false;
  });
}
