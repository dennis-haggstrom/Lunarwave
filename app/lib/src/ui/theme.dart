import 'package:material_ui/material_ui.dart';

/// Black, white and grey, rounded and soft.
class Pal {
  static const black = Color(0xFF050506);
  static const ink = Color(0xFF0D0D10);
  static const glass = Color(0x14FFFFFF);
  static const glassHigh = Color(0x24FFFFFF);
  static const line = Color(0x1FFFFFFF);
  static const text = Color(0xFFF2F2F4);
  static const quiet = Color(0xFF9A9AA3);
  static const faint = Color(0xFF5C5C66);
  static const ember = Color(0xFFF25C0F);
  static const radius = 20.0;
}

ThemeData palantiriTheme() {
  const scheme = ColorScheme.dark(
    surface: Pal.black,
    primary: Colors.white,
    onPrimary: Colors.black,
    secondary: Color(0xFFBDBDC6),
    onSurface: Pal.text,
    error: Color(0xFFFF8A80),
  );
  final base = ThemeData(useMaterial3: true, colorScheme: scheme, fontFamily: 'Inter', brightness: Brightness.dark);
  return base.copyWith(
    scaffoldBackgroundColor: Pal.black,
    splashFactory: InkSparkle.splashFactory,
    textTheme: base.textTheme.apply(bodyColor: Pal.text, displayColor: Pal.text),
    inputDecorationTheme: InputDecorationTheme(
      filled: true,
      fillColor: Pal.glass,
      labelStyle: const TextStyle(color: Pal.quiet),
      floatingLabelStyle: const TextStyle(color: Pal.text),
      contentPadding: const EdgeInsets.symmetric(horizontal: 20, vertical: 18),
      border: OutlineInputBorder(borderRadius: BorderRadius.circular(16), borderSide: BorderSide.none),
      focusedBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(16),
        borderSide: const BorderSide(color: Color(0x66FFFFFF), width: 1.2),
      ),
    ),
    filledButtonTheme: FilledButtonThemeData(
      style: FilledButton.styleFrom(
        backgroundColor: Colors.white,
        foregroundColor: Colors.black,
        minimumSize: const Size(0, 54),
        padding: const EdgeInsets.symmetric(horizontal: 28),
        shape: const StadiumBorder(),
        textStyle: const TextStyle(fontWeight: FontWeight.w600, fontSize: 16, fontFamily: 'Inter'),
      ).copyWith(
        // Reached with a TV remote or keyboard: a white glow around the pill.
        elevation: _whenFocused(14.0, 0.0),
        shadowColor: const WidgetStatePropertyAll(Colors.white),
        side: _whenFocused(const BorderSide(color: Color(0xFFDADAE0), width: 3), BorderSide.none),
      ),
    ),
    outlinedButtonTheme: OutlinedButtonThemeData(
      style: OutlinedButton.styleFrom(
        foregroundColor: Colors.white,
        backgroundColor: Pal.glass,
        side: BorderSide.none,
        minimumSize: const Size(0, 54),
        padding: const EdgeInsets.symmetric(horizontal: 24),
        shape: const StadiumBorder(),
        textStyle: const TextStyle(fontWeight: FontWeight.w600, fontSize: 16, fontFamily: 'Inter'),
      ).copyWith(side: _ring, backgroundColor: _whenFocused(Pal.glassHigh, Pal.glass)),
    ),
    textButtonTheme: TextButtonThemeData(style: ButtonStyle(side: _ring)),
    iconButtonTheme: IconButtonThemeData(style: ButtonStyle(side: _ring)),
    chipTheme: base.chipTheme.copyWith(
      side: WidgetStateBorderSide.resolveWith(
        (s) => s.contains(WidgetState.focused) ? const BorderSide(color: Colors.white, width: 2.5) : const BorderSide(color: Pal.line),
      ),
    ),
    pageTransitionsTheme: PageTransitionsTheme(
      builders: {for (final p in TargetPlatform.values) p: const _FadeScale()},
    ),
  );
}

/// The wordmark: Marcellus, wide-spaced, the way the website writes it.
class Wordmark extends StatelessWidget {
  final double size;
  const Wordmark({this.size = 34, super.key});

  @override
  Widget build(BuildContext context) => ShaderMask(
        shaderCallback: (r) => const LinearGradient(
          begin: Alignment.topCenter,
          end: Alignment.bottomCenter,
          colors: [Colors.white, Color(0xFFB9BAC4)],
        ).createShader(r),
        child: Text(
          'PALANTÍRI',
          style: TextStyle(fontFamily: 'Marcellus', fontSize: size, letterSpacing: size * 0.32, color: Colors.white),
        ),
      );
}

WidgetStateProperty<T> _whenFocused<T>(T focused, T other) =>
    WidgetStateProperty.resolveWith((s) => s.contains(WidgetState.focused) ? focused : other);

/// The white ring every control shows when a TV remote or keyboard is on it.
final _ring = _whenFocused<BorderSide?>(const BorderSide(color: Colors.white, width: 2.5), BorderSide.none);

/// For segmented buttons (sort order, TV list choices): the segment the
/// remote is on is shaded, even when it is the selected white one.
ButtonStyle withFocusRing(ButtonStyle style) => style.copyWith(
      // (A border per segment outlines its neighbours too, so a strong
      // shade marks the segment instead; grey shows on white and on dark.)
      overlayColor: _whenFocused<Color?>(const Color(0x99808088), null),
    );


/// Pages open with a short fade and a slight grow (a poster flies into its
/// page with its Hero), and close the same way backwards.
class _FadeScale extends PageTransitionsBuilder {
  const _FadeScale();

  @override
  Duration get transitionDuration => const Duration(milliseconds: 260);

  @override
  Widget buildTransitions<T>(PageRoute<T> route, BuildContext context, Animation<double> animation,
      Animation<double> secondaryAnimation, Widget child) {
    final inCurve = CurvedAnimation(parent: animation, curve: Curves.easeOutCubic, reverseCurve: Curves.easeInCubic);
    return FadeTransition(
      opacity: inCurve,
      child: ScaleTransition(scale: Tween(begin: 0.97, end: 1.0).animate(inCurve), child: child),
    );
  }
}
