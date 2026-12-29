import 'package:material_ui/material_ui.dart';

import 'screen_scale.dart';

/// The night sky: almost black with a touch of blue, white for what matters,
/// and the logo's colours for what moves.
class Pal {
  static const black = Color(0xFF08090D);
  static const ink = Color(0xFF12141D);
  /// Boxes on the page, and boxes that need to stand out a little more.
  static const panel = Color(0xFF12141D);
  static const panelHigh = Color(0xFF1B1E2A);
  /// The floating menu and round buttons, over pictures.
  static const float = Color(0xF01A1D28);
  static const glass = Color(0x14FFFFFF);
  static const glassHigh = Color(0x24FFFFFF);
  static const line = Color(0x1FFFFFFF);
  static const text = Color(0xFFF4F6FB);
  static const soft = Color(0xFFCDD2DF);
  static const quiet = Color(0xFF9AA1B3);
  static const faint = Color(0xFF5E6579);
  static const blue = Color(0xFF5B7CFF);
  /// Something needs a look (not the same as an error).
  static const amber = Color(0xFFFFB259);
  static const waveColors = [Color(0xFF2FE3FF), Color(0xFF5B7CFF), Color(0xFFB04DFF)];
  static const wave = SoftFade(colors: waveColors);
  /// One per ray of the logo, top to bottom.
  static const rayColors = [Color(0xFF2FE3FF), Color(0xFF46B0FF), Color(0xFF5B7CFF), Color(0xFF8565FF), Color(0xFFB04DFF)];
  static const radius = 26.0;
}

ThemeData lunarwaveTheme() {
  const scheme = ColorScheme.dark(
    surface: Pal.black,
    primary: Colors.white,
    onPrimary: Colors.black,
    secondary: Color(0xFFBDC3D3),
    // Round buttons over a picture.
    secondaryContainer: Color(0xCC1B1E2A),
    onSecondaryContainer: Colors.white,
    surfaceContainerHigh: Pal.panel,
    surfaceContainerHighest: Pal.panelHigh,
    surfaceContainer: Pal.panel,
    surfaceContainerLow: Pal.panel,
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
      contentPadding: const EdgeInsets.symmetric(horizontal: 24, vertical: 12),
      border: const PillBorder(),
      enabledBorder: const PillBorder(),
      focusedBorder: const PillBorder(borderSide: BorderSide(color: Color(0xFF9DB4FF), width: 2.5)),
    ),
    filledButtonTheme: FilledButtonThemeData(
      style: FilledButton.styleFrom(
        backgroundColor: Colors.white,
        foregroundColor: Pal.black,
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
    // Pills like all other buttons; the chosen one is white.
    chipTheme: base.chipTheme.copyWith(
      shape: const StadiumBorder(),
      showCheckmark: false,
      color: WidgetStateProperty.resolveWith((s) => s.contains(WidgetState.selected) ? Colors.white : Pal.glass),
      labelStyle: TextStyle(
        fontFamily: 'Inter',
        fontSize: 14,
        fontWeight: FontWeight.w600,
        color: WidgetStateColor.resolveWith((s) => s.contains(WidgetState.selected) ? Pal.black : Pal.text),
      ),
      side: WidgetStateBorderSide.resolveWith(
        (s) => s.contains(WidgetState.focused) ? const BorderSide(color: Color(0xFF9DB4FF), width: 2.5) : const BorderSide(color: Colors.transparent),
      ),
    ),
    dialogTheme: DialogThemeData(
      backgroundColor: Pal.panel,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(32)),
      titleTextStyle: const TextStyle(fontFamily: 'Outfit', fontWeight: FontWeight.w600, fontSize: 24, letterSpacing: -0.3, color: Pal.text),
    ),
    snackBarTheme: SnackBarThemeData(
      backgroundColor: Pal.panelHigh,
      contentTextStyle: const TextStyle(fontFamily: 'Inter', fontSize: 14.5, color: Pal.text),
      behavior: SnackBarBehavior.floating,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(24)),
    ),
    progressIndicatorTheme: const ProgressIndicatorThemeData(color: Pal.blue, linearTrackColor: Color(0x26FFFFFF)),
    pageTransitionsTheme: PageTransitionsTheme(
      builders: {for (final p in TargetPlatform.values) p: const _FadeScale()},
    ),
  );
}

/// A fully rounded field whose label floats inside it. (An outline's label
/// would sit across the round edge.)
class PillBorder extends OutlineInputBorder {
  const PillBorder({super.borderSide = BorderSide.none, super.borderRadius = const BorderRadius.all(Radius.circular(30))});

  @override
  bool get isOutline => false;

  /// (No gap in the line for the label: it isn't on the line.)
  @override
  void paint(Canvas canvas, Rect rect, {double? gapStart, double gapExtent = 0, double gapPercentage = 0, TextDirection? textDirection}) =>
      super.paint(canvas, rect, textDirection: textDirection);

  @override
  PillBorder copyWith({BorderSide? borderSide, BorderRadius? borderRadius, double? gapPadding}) =>
      PillBorder(borderSide: borderSide ?? this.borderSide, borderRadius: borderRadius ?? this.borderRadius);

  @override
  PillBorder scale(double t) => PillBorder(borderSide: borderSide.scale(t), borderRadius: borderRadius * t);

  @override
  ShapeBorder? lerpFrom(ShapeBorder? a, double t) => a is PillBorder
      ? PillBorder(borderSide: BorderSide.lerp(a.borderSide, borderSide, t), borderRadius: BorderRadius.lerp(a.borderRadius, borderRadius, t)!)
      : super.lerpFrom(a, t);

  @override
  ShapeBorder? lerpTo(ShapeBorder? b, double t) => b is PillBorder
      ? PillBorder(borderSide: BorderSide.lerp(borderSide, b.borderSide, t), borderRadius: BorderRadius.lerp(borderRadius, b.borderRadius, t)!)
      : super.lerpTo(b, t);
}

/// The name as it is written beside the logo.
class Wordmark extends StatelessWidget {
  final double size;
  const Wordmark({this.size = 34, super.key});

  @override
  Widget build(BuildContext context) => Text(
        'Lunarwave',
        maxLines: 1,
        softWrap: false,
        style: TextStyle(fontFamily: 'Outfit', fontWeight: FontWeight.w600, fontSize: size, height: 1.2, letterSpacing: -size * 0.02, color: Colors.white),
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
