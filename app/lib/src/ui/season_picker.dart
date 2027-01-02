import 'package:material_ui/material_ui.dart';

import '../device.dart';
import '../rust/api/palantiri.dart';
import '../words.dart';
import 'theme.dart';

/// Whether this season can still be asked for.
bool canPick(SeasonChoice s) => s.state == 'open';

/// "Which seasons?": ticks for those that can be asked for; those that are
/// here or on their way are shown but stay as they are. Returns the picked
/// numbers, or null when closed.
Future<List<int>?> pickSeasons(BuildContext context, String title, List<SeasonChoice> seasons) =>
    showDialog<List<int>>(context: context, builder: (_) => SeasonPicker(title: title, seasons: seasons));

class SeasonPicker extends StatefulWidget {
  final String title;
  final List<SeasonChoice> seasons;
  const SeasonPicker({required this.title, required this.seasons, super.key});

  @override
  State<SeasonPicker> createState() => _SeasonPickerState();
}

class _SeasonPickerState extends State<SeasonPicker> {
  late final Set<int> _open = {for (final s in widget.seasons) if (canPick(s)) s.number};

  /// A show nobody has anything of starts with everything ticked, so that
  /// asking for all of it is still one press.
  late final Set<int> _picked = _open.length == widget.seasons.length ? {..._open} : {};

  String _about(SeasonChoice s) {
    if (s.state == 'here') return tr('In your library');
    if (s.state == 'asked') return tr('Already asked for');
    if (s.here > 0 && s.episodes != null) return tr('{0} of {1} episodes here', [s.here, s.episodes]);
    return s.episodes == null ? '' : count(s.episodes!, 'episode');
  }

  Widget _row({required bool? ticked, required String label, String about = '', VoidCallback? onTap, bool autofocus = false}) {
    final locked = onTap == null;
    return InkWell(
      autofocus: autofocus,
      onTap: onTap,
      focusColor: Colors.white24,
      child: Padding(
        padding: EdgeInsets.symmetric(horizontal: 24, vertical: Device.isTv ? 7 : 12),
        child: Row(children: [
          Icon(
            locked ? Icons.check_rounded : ticked! ? Icons.check_box_rounded : Icons.check_box_outline_blank_rounded,
            size: 22,
            color: locked ? Pal.quiet : Colors.white,
          ),
          const SizedBox(width: 16),
          Expanded(child: Text(label, style: TextStyle(fontSize: 15.5, fontWeight: FontWeight.w500, color: locked ? Pal.quiet : Colors.white))),
          const SizedBox(width: 12),
          Text(about, style: const TextStyle(color: Pal.quiet, fontSize: 13)),
        ]),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final all = _picked.length == _open.length;
    final first = widget.seasons.where(canPick).firstOrNull?.number;
    return Dialog(
      backgroundColor: const Color(0xFF111114),
      insetPadding: const EdgeInsets.symmetric(horizontal: 20, vertical: 24),
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 440),
        child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(24, 20, 24, 8),
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Text(tr('Which seasons?'), style: const TextStyle(fontFamily: 'Outfit', fontSize: 22, fontWeight: FontWeight.w600)),
              const SizedBox(height: 2),
              Text(widget.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: Pal.quiet, fontSize: 14)),
            ]),
          ),
          Flexible(
            child: ListView(shrinkWrap: true, children: [
              if (_open.length > 1)
                _row(
                  ticked: all,
                  label: tr('All seasons'),
                  onTap: () => setState(() => all ? _picked.clear() : _picked.addAll(_open)),
                ),
              for (final s in widget.seasons)
                _row(
                  autofocus: s.number == first,
                  ticked: _picked.contains(s.number),
                  label: tr('Season {0}', [s.number]),
                  about: _about(s),
                  onTap: canPick(s) ? () => setState(() => _picked.contains(s.number) ? _picked.remove(s.number) : _picked.add(s.number)) : null,
                ),
            ]),
          ),
          Padding(
            padding: const EdgeInsets.fromLTRB(20, 12, 20, 16),
            child: Wrap(alignment: WrapAlignment.end, spacing: 10, runSpacing: 10, children: [
              TextButton(onPressed: () => Navigator.of(context).pop(), child: Text(tr('Cancel'))),
              FilledButton(
                onPressed: _picked.isEmpty ? null : () => Navigator.of(context).pop(_picked.toList()..sort()),
                child: Text(_picked.isEmpty
                    ? tr('Pick a season')
                    : tr(_picked.length == 1 ? 'Ask for 1 season' : 'Ask for {0} seasons', [_picked.length])),
              ),
            ]),
          ),
        ]),
      ),
    );
  }
}
