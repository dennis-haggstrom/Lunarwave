import 'package:material_ui/material_ui.dart';

import '../device.dart';
import '../downloads.dart';
import '../home_rows.dart';
import '../plain.dart';
import '../session.dart';
import '../words.dart';
import 'account.dart' show Toggle;
import 'theme.dart';
import 'widgets.dart';

/// Settings: which rows Home has, and their order. Dragged with a finger or
/// the mouse; on a TV each row has buttons for up and down.
class HomeRowsPage extends StatelessWidget {
  const HomeRowsPage({super.key});

  @override
  Widget build(BuildContext context) {
    final s = SessionScope.of(context);
    final rows = HomeRows.instance;
    final tv = Device.isTv;
    return Scaffold(
      backgroundColor: Pal.black,
      body: SafeArea(
        child: Align(
          alignment: Alignment.topCenter,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 680),
            child: ListenableBuilder(
              listenable: rows,
              builder: (context, _) {
                final order = [for (final id in rows.order) if (id != 'downloads' || Downloads.supported) id];
                void move(int from, int to) {
                  if (to < 0 || to >= order.length) return;
                  final list = [...order];
                  list.insert(to, list.removeAt(from));
                  orSay(context, () => rows.save(s, order: list));
                }

                final head = Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                  if (!tv)
                    IconButton(tooltip: tr('Back'), onPressed: () => Navigator.of(context).pop(), icon: const Icon(Icons.arrow_back_rounded)),
                  Padding(
                    padding: const EdgeInsets.fromLTRB(8, 6, 8, 18),
                    child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                      Text(tr('Your Home page'), style: TextStyle(fontFamily: 'Outfit', fontSize: pageTitleSize(context) - 2, height: 1.15, fontWeight: FontWeight.w600, letterSpacing: -0.4)),
                      const SizedBox(height: 6),
                      Text(
                        tv ? tr('Choose the rows you want, and move them with the arrows.') : tr('Choose the rows you want, and drag them into your own order.'),
                        style: const TextStyle(color: Pal.quiet, fontSize: 15, height: 1.4),
                      ),
                    ]),
                  ),
                ]);
                final foot = Padding(
                  padding: const EdgeInsets.fromLTRB(8, 14, 8, 24),
                  child: Align(
                    alignment: Alignment.centerLeft,
                    child: OutlinedButton(onPressed: rows.changed ? () => orSay(context, () => rows.reset(s)) : null, child: Text(tr('Back to the usual'))),
                  ),
                );
                Widget line(int i) => _RowLine(
                      key: ValueKey(order[i]),
                      index: i,
                      title: HomeRows.title(order[i]),
                      on: rows.shows(order[i]),
                      onToggle: () => orSay(context, () => rows.show(s, order[i], !rows.shows(order[i]))),
                      onUp: i == 0 ? null : () => move(i, i - 1),
                      onDown: i == order.length - 1 ? null : () => move(i, i + 1),
                    );
                if (tv) {
                  return ListView(padding: const EdgeInsets.fromLTRB(16, 24, 16, 32), children: [
                    head,
                    // (One block, so a row keeps the remote when it moves.)
                    Column(children: [for (var i = 0; i < order.length; i++) line(i)]),
                    foot,
                  ]);
                }
                return ReorderableListView.builder(
                  padding: const EdgeInsets.fromLTRB(16, 10, 16, 32),
                  buildDefaultDragHandles: false,
                  header: head,
                  footer: foot,
                  proxyDecorator: (child, _, _) => Material(color: Colors.transparent, child: child),
                  itemCount: order.length,
                  onReorderItem: move,
                  itemBuilder: (_, i) => line(i),
                );
              },
            ),
          ),
        ),
      ),
    );
  }
}

class _RowLine extends StatelessWidget {
  final int index;
  final String title;
  final bool on;
  final VoidCallback onToggle;
  final VoidCallback? onUp;
  final VoidCallback? onDown;
  const _RowLine({required this.index, required this.title, required this.on, required this.onToggle, this.onUp, this.onDown, super.key});

  @override
  Widget build(BuildContext context) {
    final tv = Device.isTv;
    final radius = BorderRadius.circular(18);
    Widget arrow(IconData icon, String label, VoidCallback? go) =>
        // (Kept pressable at the ends, or the remote would lose its place.)
        IconButton(tooltip: label, onPressed: go ?? () {}, icon: Icon(icon, size: 22, color: go == null ? const Color(0x33FFFFFF) : Colors.white));
    return Padding(
      padding: EdgeInsets.only(bottom: tv ? 6 : 8),
      child: Material(
        color: Pal.panel,
        borderRadius: radius,
        clipBehavior: Clip.antiAlias,
        child: Row(children: [
          if (tv) ...[
            const SizedBox(width: 6),
            arrow(Icons.keyboard_arrow_up_rounded, tr('Move up'), onUp),
            arrow(Icons.keyboard_arrow_down_rounded, tr('Move down'), onDown),
          ] else
            ReorderableDragStartListener(
              index: index,
              child: MouseRegion(
                cursor: SystemMouseCursors.grab,
                child: Padding(
                  padding: const EdgeInsets.fromLTRB(18, 18, 14, 18),
                  child: Icon(Icons.drag_handle_rounded, size: 22, color: Pal.quiet, semanticLabel: tr('Drag to move')),
                ),
              ),
            ),
          Expanded(
            child: MergeSemantics(
              child: Semantics(
                toggled: on,
                child: InkWell(
                  autofocus: tv && index == 0,
                  onTap: onToggle,
                  child: Padding(
                    padding: EdgeInsets.fromLTRB(tv ? 12 : 4, tv ? 9 : 14, 16, tv ? 9 : 14),
                    child: Row(children: [
                      Expanded(child: Text(title, style: TextStyle(fontSize: 16, fontWeight: FontWeight.w600, color: on ? Pal.text : Pal.quiet))),
                      const SizedBox(width: 12),
                      ExcludeSemantics(child: Toggle(on: on)),
                    ]),
                  ),
                ),
              ),
            ),
          ),
        ]),
      ),
    );
  }
}
