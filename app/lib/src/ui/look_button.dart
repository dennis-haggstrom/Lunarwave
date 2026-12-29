import 'package:material_ui/material_ui.dart';

import 'theme.dart';
import 'widgets.dart';

/// How a button of a film or show page looks: a pill with its text
/// (computers, and films on a TV), a round icon with a small name under it
/// (phones), or a round icon that shows its name while the remote is on it.
enum ButtonLook { pill, round, tv }

class LookButton extends StatelessWidget {
  final ButtonLook look;
  final IconData icon;
  /// In place of the icon (how far a download is).
  final Widget? face;
  final String label;
  /// Under the round icon, where there is only room for a word.
  final String? short;
  final VoidCallback? onPressed;
  /// Chosen: in the list, watched, liked.
  final bool on;
  const LookButton({required this.look, required this.icon, required this.label, required this.onPressed, this.face, this.short, this.on = false, super.key});

  @override
  Widget build(BuildContext context) => switch (look) {
        ButtonLook.pill => OutlinedButton.icon(
            onPressed: onPressed,
            icon: face ?? Icon(icon),
            label: Text(label, overflow: TextOverflow.ellipsis),
          ),
        ButtonLook.round => _round(context),
        ButtonLook.tv => _TvLook(this),
      };

  Widget _round(BuildContext context) => Expanded(
        child: Semantics(
          container: true,
          button: true,
          selected: on,
          enabled: onPressed != null,
          label: label,
          excludeSemantics: true,
          onTap: onPressed,
          child: InkWell(
            onTap: onPressed,
            borderRadius: BorderRadius.circular(18),
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 2, vertical: 4),
              child: Column(mainAxisSize: MainAxisSize.min, children: [
                AnimatedContainer(
                  duration: const Duration(milliseconds: 200),
                  width: 48,
                  height: 48,
                  alignment: Alignment.center,
                  decoration: BoxDecoration(color: on ? Colors.white : Pal.glassHigh, shape: BoxShape.circle),
                  child: face ?? Icon(icon, size: 22, color: on ? Colors.black : (onPressed == null ? Pal.quiet : Colors.white)),
                ),
                const SizedBox(height: 7),
                // Smaller rather than cut off, on a narrow phone or with large text.
                FittedBox(fit: BoxFit.scaleDown, child: Text(short ?? label, maxLines: 1, softWrap: false, style: const TextStyle(fontSize: 12.5, fontWeight: FontWeight.w500, color: Pal.soft))),
              ]),
            ),
          ),
        ),
      );
}

class _TvLook extends StatefulWidget {
  final LookButton b;
  const _TvLook(this.b);

  @override
  State<_TvLook> createState() => _TvLookState();
}

class _TvLookState extends State<_TvLook> {
  bool _focus = false;

  @override
  Widget build(BuildContext context) {
    final b = widget.b;
    final c = b.on ? Colors.black : Colors.white;
    return Focus(
      canRequestFocus: false,
      skipTraversal: true,
      onFocusChange: (f) => setState(() => _focus = f),
      child: Lift(
        onTap: b.onPressed ?? () {},
        radius: 40,
        grow: 1,
        label: b.label,
        selected: b.on,
        child: Container(
          height: 42,
          constraints: const BoxConstraints(minWidth: 42),
          padding: EdgeInsets.symmetric(horizontal: _focus ? 15 : 10),
          color: b.on ? Colors.white : const Color(0x33FFFFFF),
          child: Row(mainAxisSize: MainAxisSize.min, mainAxisAlignment: MainAxisAlignment.center, children: [
            Icon(b.icon, size: 21, color: c),
            if (_focus) ...[
              const SizedBox(width: 9),
              Text(b.label, maxLines: 1, style: TextStyle(fontSize: 14, fontWeight: FontWeight.w600, color: c)),
            ],
          ]),
        ),
      ),
    );
  }
}

/// Phones: what the round More button opens, a list from the bottom.
Future<void> showMoreSheet(BuildContext context, String title, List<(IconData, String, VoidCallback)> choices) async {
  final picked = await showModalBottomSheet<VoidCallback>(
    context: context,
    backgroundColor: Pal.panel,
    showDragHandle: true,
    isScrollControlled: true,
    useSafeArea: true,
    constraints: const BoxConstraints(maxWidth: 560),
    builder: (ctx) => SafeArea(
      top: false,
      child: SingleChildScrollView(
        padding: const EdgeInsets.only(bottom: 12),
        child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(24, 0, 24, 10),
            child: Text(title, maxLines: 2, overflow: TextOverflow.ellipsis, style: const TextStyle(fontFamily: 'Outfit', fontSize: 21, fontWeight: FontWeight.w600, letterSpacing: -0.3)),
          ),
          for (final (icon, label, run) in choices)
            ListTile(
              contentPadding: const EdgeInsets.symmetric(horizontal: 24),
              leading: Icon(icon, size: 24, color: Colors.white),
              title: Text(label, style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w500)),
              onTap: () => Navigator.pop(ctx, run),
            ),
        ]),
      ),
    ),
  );
  picked?.call();
}

/// The facts of a film or show on one line, each kept whole.
class FactsLine extends StatelessWidget {
  final List<String> facts;
  const FactsLine(this.facts, {super.key});

  @override
  Widget build(BuildContext context) => Text(
        facts.map((f) => f.replaceAll(' ', '\u00A0')).join('\u00A0\u00A0·  '),
        maxLines: 3,
        overflow: TextOverflow.ellipsis,
        style: const TextStyle(fontSize: 14.5, height: 1.5, fontWeight: FontWeight.w500, color: Color(0xFFD9D9E0)),
      );
}
