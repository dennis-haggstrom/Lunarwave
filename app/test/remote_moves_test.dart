import 'dart:math';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:palantiri/main.dart';

/// The remote on a page like Films: the bar, then 280 cards, 7 in a row.
/// Only what is near the screen is built, as in the app.
Widget _page(List<FocusNode> cards, FocusNode bar, RemotePace pace) => MaterialApp(
      builder: (context, child) => FocusTraversalGroup(policy: RowTraversalPolicy(requestFocusCallback: smoothFocus, pace: pace), child: child!),
      home: Scaffold(
        body: Column(children: [
          SizedBox(height: 76, child: TextButton(focusNode: bar, onPressed: () {}, child: const Text('Home'))),
          Expanded(
            child: CustomScrollView(slivers: [
              // The heading is always there, however far down the page is.
              SliverToBoxAdapter(child: SizedBox(height: 60, child: Row(children: [for (final s in ['A–Z', 'New', 'Year']) TextButton(onPressed: () {}, child: Text(s))]))),
              SliverGrid(
                gridDelegate: const SliverGridDelegateWithFixedCrossAxisCount(crossAxisCount: 7, mainAxisExtent: 180, mainAxisSpacing: 13),
                delegate: SliverChildBuilderDelegate(
                  (_, i) => Focus(focusNode: cards[i], child: SizedBox.expand(child: Text('$i'))),
                  childCount: cards.length,
                ),
              ),
            ]),
          ),
        ]),
      ),
    );

void main() {
  late List<FocusNode> cards;
  late FocusNode bar;
  int at() => cards.indexWhere((n) => n.hasPrimaryFocus);

  Future<void> open(WidgetTester t) async {
    t.view.physicalSize = const Size(960, 540);
    t.view.devicePixelRatio = 1;
    addTearDown(t.view.reset);
    cards = List.generate(280, (i) => FocusNode(debugLabel: '$i'));
    bar = FocusNode(debugLabel: 'bar');
    final pace = RemotePace(now: () => t.binding.clock.now().millisecondsSinceEpoch)..listen();
    addTearDown(() => HardwareKeyboard.instance.removeHandler(pace.heard));
    await t.pumpWidget(_page(cards, bar, pace));
    cards[3].requestFocus();
    await t.pump();
  }

  /// Holds a key the way Android does, a repeat every [every] ms, on a TV
  /// that takes [frame] ms to draw. Gives the row after every 100 ms.
  Future<List<int>> hold(WidgetTester t, LogicalKeyboardKey key, Duration time, {int every = 30, int frame = 20}) async {
    final rows = <int>[];
    await t.sendKeyDownEvent(key);
    var next = every;
    for (var ms = 0; ms < time.inMilliseconds; ms += 10) {
      if (ms >= next) {
        next += every;
        await t.sendKeyRepeatEvent(key);
      }
      if (ms % frame == 0) await t.pump(Duration(milliseconds: frame));
      if (ms % 100 == 0) rows.add(at() < 0 ? -1 : at() ~/ 7);
    }
    await t.sendKeyUpEvent(key);
    await t.pumpAndSettle();
    return rows;
  }

  int longestStop(List<int> rows, int end) {
    var longest = 0, now = 0;
    for (var i = 1; i < rows.length; i++) {
      now = rows[i] == rows[i - 1] && rows[i] != end && rows[i] != -1 ? now + 1 : 0;
      if (now > longest) longest = now;
    }
    return longest * 100;
  }

  // A TV that is busy for a moment gets the presses made meanwhile all at once.
  testWidgets('Presses that pile up are not all carried out, and never leave the list', (t) async {
    await open(t);
    for (var i = 0; i < 20; i++) {
      await t.sendKeyEvent(LogicalKeyboardKey.arrowDown);
      await t.pumpAndSettle();
    }
    expect(at() ~/ 7, 20);
    for (var i = 0; i < 15; i++) {
      await t.sendKeyEvent(LogicalKeyboardKey.arrowUp);
    }
    await t.pumpAndSettle();
    expect(at() ~/ 7, 16);
  });

  testWidgets('Going up fast stays among the films, however slow the TV', (t) async {
    for (final frame in [16, 50, 120]) {
      await open(t);
      for (var i = 0; i < 25; i++) {
        await t.sendKeyEvent(LogicalKeyboardKey.arrowDown);
        await t.pumpAndSettle();
      }
      expect(at() ~/ 7, 25);
      for (var i = 0; i < 10; i++) {
        await t.sendKeyEvent(LogicalKeyboardKey.arrowUp);
        await t.pump(Duration(milliseconds: frame));
      }
      await t.pumpAndSettle();
      expect(at() ~/ 7, inInclusiveRange(15, 19), reason: 'at $frame ms a frame');
      await t.pumpWidget(const SizedBox());
    }
  });

  testWidgets('Quick presses are all carried out', (t) async {
    await open(t);
    for (var i = 0; i < 12; i++) {
      await t.sendKeyEvent(LogicalKeyboardKey.arrowDown);
      await t.pump(const Duration(milliseconds: 40));
      await t.pump(const Duration(milliseconds: 40));
    }
    await t.pumpAndSettle();
    expect(at() ~/ 7, 12);
  });

  testWidgets('OK is for the card on the screen, not for one still to come', (t) async {
    await open(t);
    await t.sendKeyEvent(LogicalKeyboardKey.arrowRight);
    await t.sendKeyEvent(LogicalKeyboardKey.arrowRight);
    await t.sendKeyEvent(LogicalKeyboardKey.select);
    await t.pumpAndSettle();
    expect(at(), 4);
  });

  for (final frame in [20, 50, 100]) {
    for (final every in [30, 50, 100]) {
      testWidgets('Holding down and up a long list: $frame ms a frame, a press every $every ms', (t) async {
        await open(t);
        final down = await hold(t, LogicalKeyboardKey.arrowDown, const Duration(seconds: 12), every: every, frame: frame);
        cards[max(at(), 0)].requestFocus();
        await t.pumpAndSettle();
        final up = await hold(t, LogicalKeyboardKey.arrowUp, const Duration(seconds: 12), every: every, frame: frame);
        printOnFailure('down $down\nup $up');
        expect(longestStop(down, 39), lessThan(700));
        expect(down.last, 39);
        expect(longestStop(up, 0), lessThan(700));
        final out = up.indexOf(-1);
        expect(out < 1 || up[out - 1] <= 2, isTrue, reason: 'leapt to the bar from row ${out > 0 ? up[out - 1] : '?'}');
      });
    }
  }
}
