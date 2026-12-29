import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'theme.dart';
import '../words.dart';

/// After an update: a sheet with what's new since the version this device
/// had before. A fresh install shows nothing (it's all new). The list is
/// assets/changes.json, which the server shows on the web as well.
Future<void> showWhatsNewOnce(BuildContext context) async {
  if (_shown) return;
  _shown = true;
  final prefs = await SharedPreferences.getInstance();
  final List<dynamic> all;
  try {
    all = jsonDecode(await rootBundle.loadString('assets/changes.json')) as List<dynamic>;
  } catch (_) {
    return;
  }
  if (all.isEmpty) return;
  final newest = (all.first as Map)['id'] as int;
  // Devices that had the app before this sheet existed (signed in, no
  // mark yet) see what came with it: everything after entry 2.
  final seen = prefs.getInt('seen_change') ?? (prefs.getString('user') != null || prefs.getString('token') != null ? 2 : null);
  await prefs.setInt('seen_change', newest);
  if (seen == null || seen >= newest || !context.mounted) return;
  final fresh = [for (final c in all) if (((c as Map<String, dynamic>)['id'] as int) > seen) newsWords(c)];
  await showDialog<void>(context: context, builder: (_) => WhatsNewWindow(fresh));
}

bool _shown = false;

/// The window itself. The button keeps the remote's focus, so OK always
/// closes it, and up and down (remote or keyboard) move the text.
class WhatsNewWindow extends StatefulWidget {
  final List<Map<String, dynamic>> fresh;
  const WhatsNewWindow(this.fresh, {super.key});

  @override
  State<WhatsNewWindow> createState() => _WhatsNewWindowState();
}

class _WhatsNewWindowState extends State<WhatsNewWindow> {
  final _scroll = ScrollController();

  /// Where the last press was going.
  double _to = 0;

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  KeyEventResult _onKey(FocusNode _, KeyEvent e) {
    final up = e.logicalKey == LogicalKeyboardKey.arrowUp;
    if (!up && e.logicalKey != LogicalKeyboardKey.arrowDown) return KeyEventResult.ignored;
    if (e is KeyUpEvent || !_scroll.hasClients) return KeyEventResult.handled;
    final at = _scroll.position;
    double within(double to) => to.clamp(at.minScrollExtent, at.maxScrollExtent);
    if (e is KeyRepeatEvent) {
      // Held: straight there in small steps. A glide begun again at every
      // repeat never gets going on a TV that draws slowly.
      _to = within(at.pixels + (up ? -24 : 24));
      at.jumpTo(_to);
    } else {
      // Under half a page at a time, so the eye keeps its place in the text.
      // Quick presses add up, from where the last one was going.
      final from = at.isScrollingNotifier.value ? _to : at.pixels;
      _to = within(from + (up ? -1 : 1) * at.viewportDimension * 0.4);
      at.animateTo(_to, duration: const Duration(milliseconds: 160), curve: Curves.easeOut);
    }
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) => Dialog(
        backgroundColor: const Color(0xFA12141D),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(28)),
        child: ConstrainedBox(
          constraints: BoxConstraints(maxWidth: 560, maxHeight: MediaQuery.sizeOf(context).height * 0.85),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(28, 26, 28, 18),
            child: Focus(
              canRequestFocus: false,
              skipTraversal: true,
              onKeyEvent: _onKey,
              child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
                Text(tr("What's new"), style: const TextStyle(fontFamily: 'Outfit', fontSize: 26, fontWeight: FontWeight.w600, letterSpacing: -0.4)),
                const SizedBox(height: 14),
                Flexible(
                  // The bar stays on the screen: it shows that there is more.
                  child: RawScrollbar(
                    controller: _scroll,
                    thumbVisibility: true,
                    thickness: 4,
                    radius: const Radius.circular(2),
                    thumbColor: const Color(0x66FFFFFF),
                    child: ScrollConfiguration(
                      behavior: ScrollConfiguration.of(context).copyWith(scrollbars: false),
                      child: SingleChildScrollView(
                        controller: _scroll,
                        padding: const EdgeInsets.only(right: 16),
                        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                          for (final c in widget.fresh) ...[
                            Text(c['title'] as String, style: const TextStyle(fontSize: 17, fontWeight: FontWeight.w600)),
                            const SizedBox(height: 6),
                            for (final i in (c['items'] as List))
                              Padding(
                                padding: const EdgeInsets.only(bottom: 6),
                                child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
                                  const Padding(padding: EdgeInsets.only(top: 7, right: 10), child: Icon(Icons.circle, size: 6, color: Pal.quiet)),
                                  Expanded(child: Text(i as String, style: const TextStyle(color: Color(0xFFCFCFD6), fontSize: 14.5, height: 1.4))),
                                ]),
                              ),
                            const SizedBox(height: 12),
                          ],
                        ]),
                      ),
                    ),
                  ),
                ),
                const SizedBox(height: 12),
                Align(
                  alignment: Alignment.centerRight,
                  child: FilledButton(
                    autofocus: true,
                    onPressed: () => Navigator.of(context).pop(),
                    child: Text(tr('Lovely')),
                  ),
                ),
              ]),
            ),
          ),
        ),
      );
}
