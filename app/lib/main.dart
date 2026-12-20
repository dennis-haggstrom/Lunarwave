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
          child: RemoteFocus(child: child!),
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

  @override
  void initState() {
    super.initState();
    HardwareKeyboard.instance.addHandler(_onKey);
  }

  @override
  void dispose() {
    HardwareKeyboard.instance.removeHandler(_onKey);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.child;
}
