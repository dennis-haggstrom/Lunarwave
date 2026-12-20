import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:media_kit/media_kit.dart';

import 'src/device.dart';
import 'src/rust/frb_generated.dart';
import 'src/session.dart';
import 'src/ui/home.dart';
import 'src/ui/sign_in.dart';
import 'src/ui/stone.dart';
import 'src/ui/theme.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  // Tool mode for making the app icon: draws only the bare stone.
  if (const bool.fromEnvironment('PALANTIRI_RENDER_STONE')) {
    runApp(const ColoredBox(
      color: Color(0xFF00FF00),
      child: Center(child: PalantirStone(size: 800, float: false, ground: false)),
    ));
    return;
  }
  MediaKit.ensureInitialized();
  await RustLib.init();
  await Device.get(); // TV or not, before the first screen
  final session = await Session.restore();
  runApp(PalantiriApp(session: session));
}

class PalantiriApp extends StatelessWidget {
  final Session session;
  const PalantiriApp({required this.session, super.key});

  @override
  Widget build(BuildContext context) {
    return SessionScope(
      session: session,
      child: MaterialApp(
        title: 'Palantíri',
        debugShowCheckedModeBanner: false,
        theme: palantiriTheme(),
        builder: (context, child) => Shortcuts(
          shortcuts: const {
            SingleActivator(LogicalKeyboardKey.select): ActivateIntent(),
            SingleActivator(LogicalKeyboardKey.gameButtonA): ActivateIntent(),
          },
          child: FocusTraversalGroup(
            policy: ReadingOrderTraversalPolicy(requestFocusCallback: smoothFocus),
            child: RemoteFocus(child: child!),
          ),
        ),
        home: ListenableBuilder(
          listenable: session,
          builder: (context, _) => AnimatedSwitcher(
            duration: const Duration(milliseconds: 600),
            switchInCurve: Curves.easeOutCubic,
            child: session.signedIn ? const HomePage(key: ValueKey('home')) : const SignInPage(key: ValueKey('sign-in')),
          ),
        ),
      ),
    );
  }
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
    if (e is! KeyDownEvent || !_keys.contains(e.logicalKey)) return false;
    final now = FocusManager.instance.primaryFocus;
    if (now != null && now is! FocusScopeNode && now.context != null && now.context!.mounted) return false;
    final scope = now is FocusScopeNode ? now : FocusManager.instance.rootScope;
    for (final n in scope.traversalDescendants) {
      if (n.canRequestFocus && !n.skipTraversal && n is! FocusScopeNode && n.context != null) {
        n.requestFocus();
        return true;
      }
    }
    return false;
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

/// Moving with the arrows glides instead of jumping: up and down keeps the
/// focused row at the same height on screen (a third from the top, so the
/// page settles smoothly at the very top when you reach the tabs), left and
/// right only scroll as much as needed.
void smoothFocus(FocusNode node, {ScrollPositionAlignmentPolicy? alignmentPolicy, double? alignment, Duration? duration, Curve? curve}) {
  node.requestFocus();
  final ctx = node.context;
  if (ctx == null) return;
  final object = ctx.findRenderObject();
  if (object == null) return;
  var s = Scrollable.maybeOf(ctx);
  while (s != null) {
    final vertical = s.position.axis == Axis.vertical;
    s.position.ensureVisible(
      object,
      alignment: vertical ? 0.3 : 0.0,
      alignmentPolicy: vertical
          ? ScrollPositionAlignmentPolicy.explicit
          : (alignmentPolicy ?? ScrollPositionAlignmentPolicy.explicit),
      duration: const Duration(milliseconds: 280),
      curve: Curves.easeOutCubic,
    );
    s = Scrollable.maybeOf(s.context);
  }
}
