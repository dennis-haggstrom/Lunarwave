import 'dart:convert';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:palantiri/main.dart';
import 'package:palantiri/src/ui/whats_new.dart';

/// The What's new window on a TV (960 x 540), moved with the remote.
void main() {
  final all = [for (final c in jsonDecode(File('assets/changes.json').readAsStringSync()) as List) c as Map<String, dynamic>];

  Future<void> open(WidgetTester t, List<Map<String, dynamic>> news) async {
    t.view.physicalSize = const Size(1920, 1080);
    t.view.devicePixelRatio = 2;
    addTearDown(t.view.reset);
    final pace = RemotePace(now: () => t.binding.clock.now().millisecondsSinceEpoch)..listen();
    addTearDown(() => HardwareKeyboard.instance.removeHandler(pace.heard));
    await t.pumpWidget(MaterialApp(
      theme: ThemeData.dark(),
      builder: (context, child) => FocusTraversalGroup(policy: RowTraversalPolicy(requestFocusCallback: smoothFocus, pace: pace), child: child!),
      home: Builder(
        builder: (context) => TextButton(
          autofocus: true,
          onPressed: () => showDialog<void>(context: context, builder: (_) => WhatsNewWindow(news)),
          child: const Text('open'),
        ),
      ),
    ));
    await t.tap(find.text('open'));
    await t.pumpAndSettle();
  }

  ScrollPosition at(WidgetTester t) => t.state<ScrollableState>(find.byType(Scrollable)).position;

  testWidgets('Down reads to the end, up goes back, OK closes', (t) async {
    await open(t, all.take(6).toList());
    expect(at(t).maxScrollExtent, greaterThan(100));
    final last = find.text(((all[5]['items'] as List).last) as String);
    final window = find.byType(SingleChildScrollView);
    expect(t.getRect(last).bottom, greaterThan(t.getRect(window).bottom));

    await t.sendKeyEvent(LogicalKeyboardKey.arrowDown);
    await t.pumpAndSettle();
    final step = at(t).pixels;
    expect(step, greaterThan(0));
    expect(step, lessThan(at(t).viewportDimension));

    for (var i = 0; i < 40; i++) {
      await t.sendKeyEvent(LogicalKeyboardKey.arrowDown);
      await t.pumpAndSettle();
    }
    expect(at(t).pixels, at(t).maxScrollExtent);
    expect(t.getRect(last).bottom, lessThanOrEqualTo(t.getRect(window).bottom));

    for (var i = 0; i < 40; i++) {
      await t.sendKeyEvent(LogicalKeyboardKey.arrowUp);
      await t.pumpAndSettle();
    }
    expect(at(t).pixels, 0);

    await t.sendKeyEvent(LogicalKeyboardKey.select);
    await t.pumpAndSettle();
    expect(find.byType(WhatsNewWindow), findsNothing);
  });

  testWidgets('Holding down gets to the end', (t) async {
    await open(t, all);
    await t.sendKeyDownEvent(LogicalKeyboardKey.arrowDown);
    for (var i = 0; i < 200; i++) {
      await t.sendKeyRepeatEvent(LogicalKeyboardKey.arrowDown);
      await t.pump(const Duration(milliseconds: 50));
    }
    await t.sendKeyUpEvent(LogicalKeyboardKey.arrowDown);
    await t.pumpAndSettle();
    expect(at(t).pixels, at(t).maxScrollExtent);
  });

  testWidgets('Quick presses add up', (t) async {
    await open(t, all);
    await t.sendKeyEvent(LogicalKeyboardKey.arrowDown);
    await t.pumpAndSettle();
    final step = at(t).pixels;
    for (var i = 0; i < 2; i++) {
      await t.sendKeyEvent(LogicalKeyboardKey.arrowDown);
      await t.pump(const Duration(milliseconds: 20));
    }
    await t.pumpAndSettle();
    expect(at(t).pixels, closeTo(step * 3, 1));
  });

  testWidgets('A short list has nothing to scroll and still closes', (t) async {
    await open(t, [all.first..['items'] = ['One thing']]);
    expect(at(t).maxScrollExtent, 0);
    await t.sendKeyEvent(LogicalKeyboardKey.arrowDown);
    await t.pumpAndSettle();
    await t.sendKeyEvent(LogicalKeyboardKey.select);
    await t.pumpAndSettle();
    expect(find.byType(WhatsNewWindow), findsNothing);
  });
}
