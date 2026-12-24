import 'package:flutter/semantics.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:palantiri/src/rust/api/palantiri.dart' hide find;
import 'package:palantiri/src/ui/livetv.dart';
import 'package:palantiri/src/ui/widgets.dart';

/// What a screen reader (TalkBack, Narrator) finds.
void main() {
  Future<void> show(WidgetTester t, Widget w) => t.pumpWidget(MaterialApp(home: Scaffold(body: Center(child: w))));

  testWidgets('A show card is one button that says the show', (t) async {
    final h = t.ensureSemantics();
    var opened = 0;
    await show(
      t,
      ShowCard(
        show: const ShowInfo(id: 1, title: 'Severance', year: 2022, episodeCount: 19, watchedCount: 4, seasonCount: 2),
        onTap: () => opened++,
      ),
    );
    final card = find.bySemanticsLabel('Severance, 2 seasons, 4 of 19 episodes watched');
    expect(card, findsOneWidget);
    expect(find.bySemanticsLabel('Severance'), findsNothing); // not twice
    final node = t.getSemantics(card);
    expect(node.flagsCollection.isButton, isTrue);
    t.binding.performSemanticsAction(SemanticsActionEvent(type: SemanticsAction.tap, nodeId: node.id, viewId: t.view.viewId));
    await t.pump();
    expect(opened, 1);
    await t.pumpAndSettle();
    h.dispose();
  });

  testWidgets('A channel row says the channel, and its star is a button of its own', (t) async {
    final h = t.ensureSemantics();
    const c = ChannelInfo(id: 1, number: 7, name: 'SVT1', favourite: false, country: 'SE', countryName: 'Sweden', ppv: false, archiveDays: 0);
    var fav = 0;
    await show(t, ChannelRow(channel: c, onTap: () {}, onFavourite: () => fav++));
    final row = t.getSemantics(find.bySemanticsLabel(RegExp('SVT1')));
    expect(row.flagsCollection.isButton, isTrue);
    expect(row.getSemanticsData().hasAction(SemanticsAction.longPress), isTrue);
    final star = t.getSemantics(find.byTooltip('Add to favourites'));
    expect(star.id, isNot(row.id));
    t.binding.performSemanticsAction(SemanticsActionEvent(type: SemanticsAction.tap, nodeId: star.id, viewId: t.view.viewId));
    await t.pump();
    expect(fav, 1);
    await t.pumpAndSettle();
    h.dispose();
  });
}
