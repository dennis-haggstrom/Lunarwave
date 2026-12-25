import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../device.dart';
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
  await showDialog<void>(
    context: context,
    builder: (ctx) => Dialog(
      backgroundColor: const Color(0xFA12141D),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(28)),
      child: ConstrainedBox(
        constraints: BoxConstraints(maxWidth: 560, maxHeight: MediaQuery.sizeOf(ctx).height * 0.85),
        child: Padding(
          padding: const EdgeInsets.fromLTRB(28, 26, 28, 18),
          child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(tr("What's new"), style: TextStyle(fontFamily: 'Outfit', fontSize: 26, fontWeight: FontWeight.w600, letterSpacing: -0.4)),
            const SizedBox(height: 14),
            Flexible(
              child: SingleChildScrollView(
                child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                  for (final c in fresh) ...[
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
            Align(
              alignment: Alignment.centerRight,
              child: FilledButton(
                autofocus: Device.isTv,
                onPressed: () => Navigator.of(ctx).pop(),
                child: Text(tr('Lovely')),
              ),
            ),
          ]),
        ),
      ),
    ),
  );
}

bool _shown = false;
