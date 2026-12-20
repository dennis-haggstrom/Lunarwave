import 'package:material_ui/material_ui.dart';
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
