import 'package:material_ui/material_ui.dart';

import '../device.dart';
import '../plain.dart';
import '../session.dart';
import '../sub_look.dart';
import '../words.dart';
import 'theme.dart';

Map<String, String> get _sizes => {'small': tr('Small'), 'normal': tr('Normal'), 'large': tr('Large'), 'huge': tr('Very large')};
Map<String, String> get _colors => {'white': tr('White'), 'yellow': tr('Yellow'), 'grey': tr('Grey')};
Map<String, String> get _backs => {'none': tr('Nothing'), 'shade': tr('A shade'), 'box': tr('A black box')};

/// "Large · yellow", for the row in Settings.
String subLookName(SubLook l) => [
      _sizes[l.size]!,
      if (l.color != 'white') _colors[l.color]!.toLowerCase(),
      if (l.back != 'none') _backs[l.back]!.toLowerCase(),
    ].join(' · ');

/// Size, colour and what is behind the letters. Each press shows at once, in
/// the sample and in a film that is playing, and is kept for all of the
/// person's devices.
Future<void> showSubLook(BuildContext context, Session session) => showDialog<void>(
      context: context,
      builder: (_) => _SubLookDialog(session: session),
    );

class _SubLookDialog extends StatelessWidget {
  final Session session;
  const _SubLookDialog({required this.session});

  @override
  Widget build(BuildContext context) => Dialog(
        backgroundColor: const Color(0xF2141418),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(28)),
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 520),
          child: ValueListenableBuilder(
            valueListenable: subLook,
            builder: (context, look, _) {
              Widget group(String title, Map<String, String> options, String now, SubLook Function(String) then) =>
                  Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                    Padding(
                      padding: const EdgeInsets.only(top: 14, bottom: 8),
                      child: Text(title, style: const TextStyle(color: Pal.quiet, fontSize: 13.5, fontWeight: FontWeight.w600)),
                    ),
                    Wrap(spacing: 8, runSpacing: 8, children: [
                      for (final e in options.entries)
                        _Choice(
                          label: e.value,
                          on: e.key == now,
                          autofocus: title == tr('Size') && e.key == now,
                          onTap: () => orSay(context, () => session.setSubLook(then(e.key))),
                        ),
                    ]),
                  ]);
              return SingleChildScrollView(
                padding: EdgeInsets.all(Device.isTv ? 18 : 24),
                child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, mainAxisSize: MainAxisSize.min, children: [
                  Text(tr('How subtitles look'), style: const TextStyle(fontFamily: 'Outfit', fontSize: 22, fontWeight: FontWeight.w600)),
                  const SizedBox(height: 14),
                  Container(
                    height: Device.isTv ? 84 : 110,
                    alignment: Alignment.center,
                    decoration: BoxDecoration(
                      borderRadius: BorderRadius.circular(18),
                      gradient: const LinearGradient(
                        begin: Alignment.topCenter,
                        end: Alignment.bottomCenter,
                        colors: [Color(0xFF6C86A8), Color(0xFFB9A58E)],
                      ),
                    ),
                    child: Text(tr('This is how it will look.'),
                        textAlign: TextAlign.center, textScaler: const TextScaler.linear(0.62), style: look.style),
                  ),
                  group(tr('Size'), _sizes, look.size, (v) => look.but(size: v)),
                  group(tr('Colour'), _colors, look.color, (v) => look.but(color: v)),
                  group(tr('Behind the letters'), _backs, look.back, (v) => look.but(back: v)),
                  const SizedBox(height: 14),
                  Text(tr('For you, on all your devices. Subtitles that are pictures, as on some Blu-rays, keep their own look.'),
                      style: const TextStyle(color: Pal.quiet, fontSize: 13, height: 1.35)),
                  const SizedBox(height: 14),
                  Align(
                    alignment: Alignment.centerRight,
                    child: FilledButton(onPressed: () => Navigator.of(context).pop(), child: Text(tr('Done'))),
                  ),
                ]),
              );
            },
          ),
        ),
      );
}

class _Choice extends StatelessWidget {
  final String label;
  final bool on, autofocus;
  final VoidCallback onTap;
  const _Choice({required this.label, required this.on, required this.onTap, this.autofocus = false});

  @override
  Widget build(BuildContext context) => Semantics(
        selected: on,
        child: OutlinedButton(
          autofocus: autofocus,
          onPressed: onTap,
          style: ButtonStyle(
            backgroundColor: WidgetStatePropertyAll(on ? Colors.white : const Color(0x14FFFFFF)),
            foregroundColor: WidgetStatePropertyAll(on ? Colors.black : Colors.white),
            // The remote's place shows on the chosen one too.
            side: WidgetStateProperty.resolveWith((s) => s.contains(WidgetState.focused)
                ? const BorderSide(color: Color(0xFF9DB4FF), width: 3)
                : const BorderSide(color: Color(0x00000000), width: 3)),
          ),
          child: Text(label),
        ),
      );
}
