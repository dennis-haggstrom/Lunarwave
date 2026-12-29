import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';

import '../device.dart';
import '../words.dart';
import 'theme.dart';

/// The letter a title is found under when a list is sorted A–Z.
String letterOf(String title) {
  final t = title.trimLeft();
  if (t.isEmpty) return '#';
  final c = t[0].toUpperCase();
  if (RegExp('[A-ZÅÄÖ]').hasMatch(c)) return c;
  const from = 'ÀÁÂÃÈÉÊËÌÍÎÏÒÓÔÕÙÚÛÜÝÑÇØÆ', to = 'AAAAEEEEIIIIOOOOUUUUYNCOA';
  final i = from.indexOf(c);
  return i < 0 ? '#' : to[i];
}

/// Every letter there is a title for, with the first place it has in the list.
List<(String, int)> lettersOf(List<String> titles) {
  final at = <String, int>{};
  for (final (i, t) in titles.indexed) {
    at.putIfAbsent(letterOf(t), () => i);
  }
  return [for (final e in at.entries) (e.key, e.value)];
}

/// With fewer titles than this everything is close anyway.
const lettersFrom = 40;

/// Phones and computers: the letters down the right edge. Press one, or slide
/// a finger along them; the letter under it shows big beside them.
class LetterStrip extends StatefulWidget {
  final List<(String, int)> letters;
  final ValueChanged<int> onGo;
  const LetterStrip({required this.letters, required this.onGo, super.key});

  static const width = 26.0;

  @override
  State<LetterStrip> createState() => _LetterStripState();
}

class _LetterStripState extends State<LetterStrip> {
  int? _at;

  void _to(double y, double height) {
    final n = widget.letters.length;
    final i = (y / height * n).floor().clamp(0, n - 1);
    if (i == _at) return;
    setState(() => _at = i);
    if (Device.isPhone) HapticFeedback.selectionClick();
    widget.onGo(widget.letters[i].$2);
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(builder: (context, box) {
        final n = widget.letters.length;
        final each = (box.maxHeight / n).clamp(0.0, 22.0);
        // (Lower than this nobody could hit them.)
        if (n < 3 || each < 9) return const SizedBox.shrink();
        final height = each * n;
        final at = _at;
        return Center(
          child: SizedBox(
            height: height,
            width: LetterStrip.width,
            child: Semantics(
              container: true,
              label: tr('Letters'),
              child: ExcludeSemantics(
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onVerticalDragDown: (d) => _to(d.localPosition.dy, height),
                  onVerticalDragUpdate: (d) => _to(d.localPosition.dy, height),
                  onVerticalDragEnd: (_) => setState(() => _at = null),
                  onVerticalDragCancel: () => setState(() => _at = null),
                  child: Stack(clipBehavior: Clip.none, children: [
                    Column(children: [
                      for (final (i, (letter, _)) in widget.letters.indexed)
                        Container(
                          height: each,
                          width: LetterStrip.width,
                          alignment: Alignment.center,
                          child: Container(
                            width: each.clamp(0, 18),
                            height: each.clamp(0, 18),
                            alignment: Alignment.center,
                            decoration: BoxDecoration(color: i == at ? Colors.white : Colors.transparent, shape: BoxShape.circle),
                            child: Text(letter,
                                textScaler: TextScaler.noScaling,
                                style: TextStyle(fontSize: (each * .66).clamp(7.0, 12.0), height: 1, fontWeight: FontWeight.w600, color: i == at ? Colors.black : const Color(0xCCFFFFFF))),
                          ),
                        ),
                    ]),
                    if (at != null && at < n)
                      Positioned(
                        right: LetterStrip.width + 14,
                        top: each * (at + .5) - 30,
                        child: IgnorePointer(
                          child: Container(
                            width: 60,
                            height: 60,
                            alignment: Alignment.center,
                            decoration: BoxDecoration(color: Colors.white, borderRadius: BorderRadius.circular(18)),
                            child: Text(widget.letters[at].$1,
                                textScaler: TextScaler.noScaling, style: const TextStyle(fontFamily: 'Outfit', fontSize: 32, fontWeight: FontWeight.w600, color: Colors.black)),
                          ),
                        ),
                      ),
                  ]),
                ),
              ),
            ),
          ),
        );
      });
}

/// TVs: the letters on the heading's line. OK on one goes to its first title.
class LetterRow extends StatelessWidget {
  final List<(String, int)> letters;
  final ValueChanged<int> onGo;
  const LetterRow({required this.letters, required this.onGo, super.key});

  @override
  Widget build(BuildContext context) => Row(mainAxisAlignment: MainAxisAlignment.end, children: [
        for (final (letter, i) in letters)
          Flexible(child: ConstrainedBox(constraints: const BoxConstraints(maxWidth: 26), child: _TvLetter(letter, () => onGo(i)))),
      ]);
}

class _TvLetter extends StatefulWidget {
  final String letter;
  final VoidCallback onTap;
  const _TvLetter(this.letter, this.onTap);

  @override
  State<_TvLetter> createState() => _TvLetterState();
}

class _TvLetterState extends State<_TvLetter> {
  bool _focus = false;

  @override
  Widget build(BuildContext context) => Material(
        color: Colors.transparent,
        child: InkWell(
          onTap: widget.onTap,
          onFocusChange: (f) => setState(() => _focus = f),
          child: Container(
            height: 36,
            alignment: Alignment.center,
            decoration: BoxDecoration(color: _focus ? Colors.white : Colors.transparent, borderRadius: BorderRadius.circular(8)),
            child: Text(widget.letter,
                textScaler: TextScaler.noScaling, style: TextStyle(fontSize: 14, fontWeight: FontWeight.w600, color: _focus ? Pal.black : Pal.soft)),
          ),
        ),
      );
}
