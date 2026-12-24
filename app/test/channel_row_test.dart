import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:palantiri/src/device.dart';
import 'package:palantiri/src/rust/api/palantiri.dart' hide find;
import 'package:palantiri/src/ui/livetv.dart';

// Run with --dart-define=PALANTIRI_FORCE_TV=true: on a TV, a short OK plays
// the channel and a held OK opens the menu instead.
void main() {
  const c = ChannelInfo(id: 1, number: 1, name: 'SVT1', favourite: false, country: 'SE', countryName: 'Sweden', ppv: false, archiveDays: 0);

  Future<(List<String>, WidgetTester)> pump(WidgetTester t) async {
    final calls = <String>[];
    await Device.get();
    await t.pumpWidget(MaterialApp(
      home: Scaffold(
        body: ChannelRow(channel: c, autofocus: true, onTap: () => calls.add('play'), onFavourite: () => calls.add('fav')),
      ),
    ));
    await t.pumpAndSettle();
    return (calls, t);
  }

  testWidgets('short OK plays', (t) async {
    if (!Device.isTv) return;
    final (calls, _) = await pump(t);
    await t.sendKeyDownEvent(LogicalKeyboardKey.select);
    await t.pump(const Duration(milliseconds: 100));
    await t.sendKeyUpEvent(LogicalKeyboardKey.select);
    await t.pumpAndSettle();
    expect(calls, ['play']);
  });

  testWidgets('held OK opens the menu, and Add to favourites works', (t) async {
    if (!Device.isTv) return;
    final (calls, _) = await pump(t);
    await t.sendKeyDownEvent(LogicalKeyboardKey.select);
    for (var i = 0; i < 20; i++) {
      await t.pump(const Duration(milliseconds: 50));
      await t.sendKeyRepeatEvent(LogicalKeyboardKey.select);
    }
    await t.sendKeyUpEvent(LogicalKeyboardKey.select);
    await t.pumpAndSettle();
    expect(calls, isEmpty);
    expect(find.text('Add to favourites'), findsOneWidget);
    await t.tap(find.text('Add to favourites'));
    await t.pumpAndSettle();
    expect(calls, ['fav']);
  });
}
