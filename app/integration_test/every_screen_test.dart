// Opens the pages at every kind of screen and fails when something doesn't
// fit: text or buttons past the edge of their place, a button off the screen,
// or the side menu over the page. Started by ci/every-screen.sh, which has a
// server with a made-up library running.
//
// It runs as the Linux app, told to be a phone, a computer or a TV.
import 'dart:async';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:media_kit/media_kit.dart' hide Playable;
import 'package:palantiri/main.dart';
import 'package:palantiri/src/device.dart';
import 'package:palantiri/src/rust/api/palantiri.dart' hide find;
import 'package:palantiri/src/rust/frb_generated.dart';
import 'package:palantiri/src/session.dart';
import 'package:palantiri/src/ui/account.dart';
import 'package:palantiri/src/ui/collection_page.dart';
import 'package:palantiri/src/ui/debugging_page.dart';
import 'package:palantiri/src/ui/film_page.dart';
import 'package:palantiri/src/ui/home.dart';
import 'package:palantiri/src/ui/home_rows_page.dart';
import 'package:palantiri/src/ui/letters.dart';
import 'package:palantiri/src/ui/library_filter.dart';
import 'package:palantiri/src/ui/livetv.dart';
import 'package:palantiri/src/ui/new_version.dart';
import 'package:palantiri/src/ui/player.dart';
import 'package:palantiri/src/ui/safety.dart';
import 'package:palantiri/src/ui/search.dart';
import 'package:palantiri/src/ui/server_page.dart';
import 'package:palantiri/src/ui/server_work.dart';
import 'package:palantiri/src/ui/show_page.dart';
import 'package:palantiri/src/ui/sign_in.dart';
import 'package:palantiri/src/ui/widgets.dart' show PosterCard, TvField;
import 'package:palantiri/src/ui/year_page.dart';
import 'package:palantiri/src/words.dart';

/// One screen: its size, how much bigger text is, and the language.
typedef Screen = ({String name, Size size, double text, String lang});

/// Phones and tablets, with their own player and live TV buttons.
const _phoneScreens = <Screen>[
  (name: 'phone', size: Size(390, 844), text: 1, lang: 'en'),
  (name: 'phone-large-sv', size: Size(390, 844), text: 1.5, lang: 'sv'),
  (name: 'phone-small-sv', size: Size(320, 568), text: 1, lang: 'sv'),
  (name: 'phone-side', size: Size(844, 390), text: 1, lang: 'en'),
  (name: 'phone-side-large-sv', size: Size(740, 360), text: 1.3, lang: 'sv'),
  (name: 'foldable', size: Size(700, 780), text: 1, lang: 'en'),
  (name: 'tablet-sv', size: Size(800, 1280), text: 1.3, lang: 'sv'),
];

const _computerScreens = <Screen>[
  (name: 'window-narrow-sv', size: Size(420, 700), text: 1, lang: 'sv'),
  (name: 'window-small-sv', size: Size(640, 1000), text: 1, lang: 'sv'),
  (name: 'window-low', size: Size(900, 420), text: 1, lang: 'en'),
  (name: 'laptop', size: Size(1366, 768), text: 1, lang: 'en'),
  (name: 'full-hd-sv', size: Size(1920, 1080), text: 1, lang: 'sv'),
  (name: 'ultrawide', size: Size(3440, 1440), text: 1, lang: 'en'),
  (name: '4k', size: Size(3840, 2160), text: 1, lang: 'en'),
];

const _tvScreens = <Screen>[
  (name: 'tv', size: Size(960, 540), text: 1, lang: 'en'),
  (name: 'tv-large-sv', size: Size(960, 540), text: 1.3, lang: 'sv'),
  (name: 'tv-box-sv', size: Size(1280, 720), text: 1, lang: 'sv'),
];

final _screens = Device.isTv ? _tvScreens : (const bool.fromEnvironment('PALANTIRI_FORCE_PHONE') ? _phoneScreens : _computerScreens);

/// Which screens and pages to look at (part of the names, comma between), and
/// where pictures go. All can be empty.
final _only = (Platform.environment['ONLY'] ?? '').split(',').where((s) => s.isNotEmpty).toList();
final _pages = (Platform.environment['PAGES'] ?? '').split(',').where((s) => s.isNotEmpty).toList();
final _pictures = Platform.environment['PICTURES'] ?? '';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  final wrong = <String>[];

  testWidgets('every page fits every screen', timeout: const Timeout(Duration(minutes: 25)), (tester) async {
    MediaKit.ensureInitialized();
    await RustLib.init();
    await Device.get();
    final session = await Session.restore();
    expect(session.signedIn, isTrue, reason: 'ci/every-screen.sh signs in first');

    // The first things in the library, to open pages with.
    final films = await session.films();
    final shows = await session.shows();
    await session.saveProgressFor(MediaKind.movie, films[1].id, 40, 90);
    final show = await session.show(shows.first.id);
    final episodes = show.seasons.first.episodes;
    await session.saveProgressFor(MediaKind.episode, episodes[1].id, 40, 90);
    final film = await session.film(films.firstWhere((f) => f.title.startsWith('The Extra')).id);
    final channels = (await session.channels()).channels;
    final collections = await session.collections();

    var at = '';
    final before = FlutterError.onError;
    FlutterError.onError = (d) {
      final what = d.exceptionAsString();
      if (what.contains('overflowed')) {
        final where = RegExp(r'[\w/]+\.dart:\d+').allMatches(d.toString()).map((m) => m[0]!).where((s) => s.contains('ui/') || s.contains('src/')).firstOrNull;
        wrong.add('$at: ${what.split('\n').first} ${where ?? ''}');
      } else if (what.contains('NetworkImage') || what.contains('HttpException') || d.library == 'image resource service') {
        // A picture that didn't come has its own look.
      } else {
        wrong.add('$at: ${what.split('\n').first}');
      }
    };
    addTearDown(() => FlutterError.onError = before);

    // Says what the app waits for when no picture has been drawn for a while.
    var frames = 0, seen = 0;
    tester.binding.addPersistentFrameCallback((_) => frames++);
    final watch = Timer.periodic(const Duration(seconds: 15), (_) {
      final b = tester.binding;
      if (frames == seen) debugPrint('NO FRAMES  $at: asked for one: ${b.hasScheduledFrame}, allowed: ${b.framesEnabled}, app is ${b.lifecycleState}, ${b.schedulerPhase}');
      seen = frames;
    });
    addTearDown(watch.cancel);

    final view = tester.view;
    addTearDown(view.reset);
    addTearDown(tester.platformDispatcher.clearAllTestValues);
    Future<void> wait(int ms) async {
      for (var i = 0; i < ms ~/ 100; i++) {
        await tester.pump(const Duration(milliseconds: 100));
      }
    }

    /// Nothing half outside: every button that can be seen is on the screen.
    /// (In rows that scroll sideways the last one may be cut, of course.)
    void look() {
      final width = view.physicalSize.width;
      for (final e in find.byWidgetPredicate((w) => w is ButtonStyleButton || w is IconButton || w is FloatingActionButton).evaluate()) {
        var scrolls = false;
        e.visitAncestorElements((a) {
          final w = a.widget;
          if (w is Scrollable && axisDirectionToAxis(w.axisDirection) == Axis.horizontal) scrolls = true;
          return !scrolls;
        });
        final box = e.renderObject;
        if (scrolls || box is! RenderBox || !box.attached || !box.hasSize || box.size.isEmpty) continue;
        final d = MatrixUtils.transformRect(box.getTransformTo(tester.binding.renderViews.first), Offset.zero & box.size);
        if (d.left < -1 || d.right > width + 1) {
          final text = [for (final t in find.descendant(of: find.byElementPredicate((x) => x == e), matching: find.byType(Text)).evaluate()) (t.widget as Text).data].join(' ');
          wrong.add('$at: the button "${text.isEmpty ? (e.widget is IconButton ? (e.widget as IconButton).tooltip : e.widget.runtimeType) : text}" is outside the screen');
        }
      }
    }

    Future<void> picture() async {
      if (_pictures.isEmpty) return;
      final layer = tester.binding.renderViews.first.debugLayer! as OffsetLayer;
      final image = await layer.toImage(Offset.zero & view.physicalSize);
      final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
      File('$_pictures/${at.replaceAll(' ', '-')}.png')
        ..createSync(recursive: true)
        ..writeAsBytesSync(bytes!.buffer.asUint8List());
    }

    /// Goes on with the next page when one can't be opened, and says so.
    Future<void> visit(String name, Future<void> Function() page) async {
      at = name;
      debugPrint('LOOKING AT  $name');
      try {
        await page();
      } catch (e, where) {
        final line = RegExp(r'every_screen_test\.dart:\d+').firstMatch('$where')?[0];
        wrong.add('$at: could not be looked at: ${'$e'.split('\n').first} ($line)');
      }
    }

    /// Scrolls it into sight and taps it.
    Future<void> tap(Finder f) async {
      await tester.ensureVisible(f);
      await wait(200);
      await tester.tap(f, warnIfMissed: false);
    }

    final pages = <(String, Widget Function())>[
      ('film', () => FilmPage(film: film)),
      ('show', () => ShowPage(show: shows.first)),
      if (collections.isNotEmpty) ('collection', () => CollectionPage(id: collections.first.id, name: collections.first.name)),
      ('player', () => PlayerPage(item: Playable.film(films[1]), resume: true)),
      ('live-player', () => TvPlayerPage(channels: channels, index: 3)),
      for (final g in SettingsGroup.values) ('settings-${g.name}', () => SettingsPage(at: g)),
      ('people', () => const PeoplePage()),
      ('devices', () => const DevicesPage()),
      ('two-step', () => const TwoStepPage()),
      ('year', () => const YearPage()),
      ('home-rows', () => const HomeRowsPage()),
      ('still-watching', () => Scaffold(body: StillWatching(next: episodes[1], onDone: Device.isTv ? false : null, onAnswer: (_) {}))),
      if (!Device.isTv) ...[
        ('server', () => const ServerPage()),
        ('server-new-versions', () => const NewVersionsPage()),
        ('server-converting', () => const ConvertingPage()),
        ('server-subtitles', () => const ServerSubtitlesPage()),
        ('server-clean-up', () => const CleanUpPage()),
        ('server-activity', () => const ActivityPage()),
        ('debugging', () => const DebuggingPage()),
      ],
      ('sign-in', () => const SignInPage()),
    ];

    for (final s in _screens) {
      if (_only.isNotEmpty && !_only.any(s.name.contains)) continue;
      view.devicePixelRatio = 1;
      view.physicalSize = s.size;
      tester.platformDispatcher.textScaleFactorTestValue = s.text;
      await session.setLanguage(s.lang);
      at = '${s.name} home';
      await tester.pumpWidget(PalantiriApp(session: session, key: ValueKey(s.name)));
      await wait(3500);
      look();
      await picture();
      final nav = tester.state<NavigatorState>(find.byType(Navigator).first);

      // Down Home, then the other tabs by their names.
      final page = find.descendant(of: find.byType(HomePage), matching: find.byType(CustomScrollView));
      Future<void> down(int times) async {
        for (var i = 0; i < times; i++) {
          final p = tester.state<ScrollableState>(find.descendant(of: page, matching: find.byType(Scrollable)).first).position;
          p.jumpTo((p.pixels + p.viewportDimension * .8).clamp(0, p.maxScrollExtent));
          await wait(300);
        }
      }

      await visit('${s.name} home', () => down(4));
      // In the menu, not a heading with the same word.
      Finder menu(String label) => find.descendant(of: find.byWidgetPredicate((w) => w is GestureDetector || w is InkWell), matching: find.text(tr(label))).first;
      for (final (name, label) in [('films', 'Films'), ('shows', 'Shows'), ('live-tv', 'Live TV'), ('discover', 'Discover')]) {
        await visit('${s.name} $name', () async {
          await tap(menu(label));
          await wait(1500);
          look();
          await picture();
          await down(2);
        });
        if (name == 'films') {
          await visit('${s.name} letters', () async {
            // The last letter: its films come into sight, and on a TV the remote is there.
            final strip = find.byType(Device.isTv ? LetterRow : LetterStrip);
            final last = find.descendant(of: strip, matching: find.byType(Text));
            // (A window too low for letters has none.)
            if (last.evaluate().isEmpty) return;
            final letter = (last.evaluate().last.widget as Text).data;
            await tester.tap(last.last, warnIfMissed: false);
            await wait(700);
            await picture();
            final cards = find.byType(PosterCard).hitTestable().evaluate().map((e) => e.widget as PosterCard);
            if (!cards.any((c) => letterOf(c.film.title) == letter)) wrong.add('$at: $letter does not go to its films');
            if (Device.isTv && FocusManager.instance.primaryFocus?.context?.findAncestorWidgetOfExactType<PosterCard>() == null) wrong.add('$at: the remote is not on a film');
          });
          await visit('${s.name} filter', () async {
            tester.state<ScrollableState>(find.descendant(of: page, matching: find.byType(Scrollable)).first).position.jumpTo(0);
            await wait(200);
            await tap(find.byType(FilterButton));
            await wait(700);
            look();
            await picture();
            nav.pop();
            await wait(400);
          });
        }
        if (name != 'live-tv') continue;
        await visit('${s.name} guide', () async {
          tester.state<ScrollableState>(find.descendant(of: page, matching: find.byType(Scrollable)).first).position.jumpTo(0);
          await wait(200);
          await tap(find.byIcon(Icons.grid_view_rounded).first);
          await wait(1200);
          look();
          await picture();
        });
      }

      await visit('${s.name} search', () async {
        nav.push(MaterialPageRoute<void>(builder: (_) => SearchPage(films: films, shows: shows, onFilm: (_, {hero}) {}, onShow: (_) {}, onEpisode: (_) {})));
        await wait(800);
        // On a TV the field opens a keyboard of its own.
        final field = tester.widget<TvField>(find.byType(TvField).last);
        field.controller!.text = 'light';
        field.onChanged!('light');
        await wait(1500);
        look();
        await picture();
      });
      nav.popUntil((r) => r.isFirst);
      await wait(400);

      for (final (name, build) in pages) {
        if (_pages.isNotEmpty && !_pages.any(name.contains)) continue;
        await visit('${s.name} $name', () async {
          nav.push(MaterialPageRoute<void>(builder: (_) => build()));
          await wait(name.contains('player') ? 3000 : 1000);
          if (name == 'player') await tester.sendKeyEvent(Device.isTv ? LogicalKeyboardKey.enter : LogicalKeyboardKey.space);
          // Shows what is on, also when opening took a while.
          if (name == 'live-player') await tester.sendKeyEvent(LogicalKeyboardKey.arrowRight);
          if (name.contains('player')) await wait(700);
          // Small screens show the list of settings first.
          for (final g in SettingsGroup.values) {
            if (name == 'settings-${g.name}' && !Device.isTv && s.size.width < 760 * s.text) {
              look();
              await tap(find.text(g.title).last);
              await wait(800);
            }
          }
          look();
          await picture();
          // Phones: the rest of a film's choices are behind More.
          final more = find.byIcon(Icons.more_horiz_rounded);
          if ((name == 'film' || name == 'show') && more.evaluate().isNotEmpty) {
            at = '${s.name} $name-more';
            await tap(more.first);
            await wait(700);
            look();
            await picture();
            nav.pop();
            await wait(400);
          }
          if (name == 'player') {
            at = '${s.name} player-sound';
            if (Device.isTv) {
              // The remote: one step to the right, and OK.
              await tester.sendKeyEvent(LogicalKeyboardKey.arrowRight);
              await wait(300);
              await tester.sendKeyEvent(LogicalKeyboardKey.enter);
            } else {
              Finder open() => [find.byTooltip(tr('Audio and subtitles')), find.text(tr('Audio & subtitles'))].firstWhere((f) => f.hitTestable().evaluate().isNotEmpty, orElse: () => find.byKey(const ValueKey('none')));
              // A phone shows its buttons after a tap.
              if (open().evaluate().isEmpty) {
                await tester.tapAt(view.physicalSize.center(Offset.zero));
                await wait(500);
                look();
              }
              await tester.tap(open().hitTestable().first);
            }
            await wait(900);
            look();
            await picture();
          }
          for (final l in find.byType(Scrollable).hitTestable().evaluate().toList()) {
            if (!l.mounted) continue;
            final p = ((l as StatefulElement).state as ScrollableState).position;
            if (p.axis == Axis.vertical && p.maxScrollExtent > 0) {
              p.jumpTo(p.maxScrollExtent);
              await wait(300);
              look();
            }
          }
        });
        nav.popUntil((r) => r.isFirst);
        await wait(500);
      }
      await tester.pumpWidget(const SizedBox());
      await wait(300);
    }
    await session.setLanguage('en');
    FlutterError.onError = before;
    final all = wrong.toSet().toList()..sort();
    for (final w in all) {
      debugPrint('DOES NOT FIT  $w');
    }
    expect(all, isEmpty);
  });
}
