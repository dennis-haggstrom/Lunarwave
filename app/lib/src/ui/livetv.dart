import 'dart:async';
import 'dart:math' as math;
import 'dart:io' show Platform;

import 'package:cached_network_image/cached_network_image.dart';
import 'package:flutter/gestures.dart' show PointerScrollEvent, PointerSignalEvent;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:media_kit/media_kit.dart';
import 'package:media_kit_video/media_kit_video.dart';

import '../cast.dart';
import '../mine.dart';
import '../plain.dart';
import '../device.dart';
import '../night_sound.dart';
import '../exo_player.dart';
import '../reconnect.dart';
import '../video_config.dart';
import '../rust/api/palantiri.dart';
import '../session.dart';
import '../sub_look.dart';
import 'catchup.dart';
import 'player.dart' show WarmPlayer;
import 'player_controls.dart' show VolumeControl;
import 'screen_scale.dart';
import 'theme.dart';
import 'wave.dart';
import 'tv.dart' show screensaverHold;
import 'widgets.dart';
import '../words.dart';

const _favourites = 'FAV';
const _all = 'ALL';
const _ppv = 'PPV';
/// Tabs for channel packages, such as 'PKG:TV4 Play'.
const _pkg = 'PKG:';

String _when(String iso) {
  final t = DateTime.tryParse(iso)?.toLocal();
  if (t == null) return iso;
  String two(int n) => n.toString().padLeft(2, '0');
  return '${t.year}-${two(t.month)}-${two(t.day)} ${two(t.hour)}:${two(t.minute)}';
}

/// Windows has no flag emoji (it shows two letters), so leave flags out there.
String _flagOf(TvCountryInfo c) => Platform.isWindows ? '' : '${c.flag}  ';

int _nowSecs() => DateTime.now().millisecondsSinceEpoch ~/ 1000;

String _clock(int unix) {
  final t = DateTime.fromMillisecondsSinceEpoch(unix * 1000);
  return '${t.hour.toString().padLeft(2, '0')}:${t.minute.toString().padLeft(2, '0')}';
}

/// Live TV, like TiviMate: channel list with now and next, a guide grid,
/// favourites and groups. Built as slivers for the home scroll view.
class LiveTvSection extends StatefulWidget {
  final double pad;
  const LiveTvSection({required this.pad, super.key});

  @override
  State<LiveTvSection> createState() => _LiveTvSectionState();
}

class _LiveTvSectionState extends State<LiveTvSection> {
  ChannelListView? _list;
  GuideView? _guide;
  String? _error;
  /// The country picked (a code, or _favourites / _all), and a group in it.
  String _country = '';
  String _group = '';
  bool _guideMode = false;
  /// The channel shown big on top (its id), once the mouse has been on one.
  int? _peek;
  Timer? _tick;

  @override
  void initState() {
    super.initState();
    // Keep the "now" bars moving, and roll over to the next programme.
    _tick = Timer.periodic(const Duration(seconds: 60), (_) {
      if (!mounted) return;
      final l = _list;
      if (l != null && l.channels.any((c) => c.now != null && c.now!.stop <= _nowSecs())) {
        _load();
      } else {
        setState(() {});
      }
    });
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_list == null && _error == null) {
      _country = SessionScope.of(context).tvGroup;
      _load();
    }
  }

  @override
  void dispose() {
    _tick?.cancel();
    super.dispose();
  }

  Future<void> _load() async {
    final s = SessionScope.of(context);
    try {
      final l = await s.channels();
      if (!mounted) return;
      setState(() {
        _list = l;
        _error = null;
        if (_country.isEmpty || !_tabs(l).contains(_country)) {
          final tabs = _tabs(l);
          _country = l.channels.any((c) => c.favourite)
              ? _favourites
              : tabs.firstWhere((t) => t != _all && t != _ppv && t != _favourites && !t.startsWith(_pkg),
                  orElse: () => tabs.first);
          _group = '';
        }
        if (_group.isNotEmpty && !_groupsIn(l).contains(_group)) _group = '';
      });
      if (_guideMode) _loadGuide();
    } catch (e) {
      if (mounted) setState(() => _error = tr('Couldn’t load the channels. {0}', [plain(e)]));
    }
  }

  Future<void> _loadGuide() async {
    try {
      // With catch-up, the guide starts three hours back so earlier
      // programmes can be picked; it opens at now.
      final back = _list?.channels.any((c) => c.archiveDays > 0) ?? false;
      final t = _nowSecs();
      final g = await SessionScope.of(context).guide(from: back ? t - t % 1800 - 3 * 3600 : null, hours: back ? 9 : 6);
      if (mounted) setState(() => _guide = g);
    } catch (_) {}
  }

  /// Favourites, All, then each country that has channels here.
  List<String> _tabs(ChannelListView l) {
    final present = {for (final c in l.channels) if (!c.ppv && l.countries.any((x) => x.shown && x.code == c.country)) c.country};
    final regular = {for (final c in l.channels) if (!c.ppv) c.country};
    return [
      if (l.channels.any((c) => c.favourite)) _favourites,
      if (present.length > 1) _all,
      for (final c in l.countries)
        if (c.shown && regular.contains(c.code)) c.code,
      for (final p in {for (final c in l.channels) if (c.package != null) c.package!}) '$_pkg$p',
      if (l.channels.any((c) => c.ppv && c.package == null)) _ppv,
    ];
  }

  String _tabLabel(ChannelListView l, String tab) {
    if (tab == _favourites) return tr('\u2605 Favourites');
    if (tab == _all) return tr('All');
    if (tab == _ppv) return tr('PPV & events');
    if (tab.startsWith(_pkg)) return tab.substring(_pkg.length);
    final c = l.countries.where((c) => c.code == tab).firstOrNull;
    return c == null ? tab : '${_flagOf(c)}${c.name}';
  }

  List<ChannelInfo> _inCountry(ChannelListView l) => switch (_country) {
        _favourites => l.channels.where((c) => c.favourite).toList(),
        _ppv => l.channels.where((c) => c.ppv && c.package == null).toList(),
        final p when p.startsWith(_pkg) => l.channels.where((c) => c.package == p.substring(_pkg.length)).toList(),
        _all || '' => l.channels.where((c) => !c.ppv).toList(),
        final code => l.channels.where((c) => c.country == code && !c.ppv).toList(),
      };

  /// The provider's groups inside the picked country.
  List<String> _groupsIn(ChannelListView l) {
    if (_country == _all || _country == _favourites || _country.isEmpty) return const [];
    // PPV: the provider's groups (one per country or league) still help.
    final out = <String>[];
    for (final c in _inCountry(l)) {
      final g = c.group;
      if (g != null && !out.contains(g)) out.add(g);
    }
    return out.length > 1 ? out : const [];
  }

  List<ChannelInfo> _shown(ChannelListView l) {
    final list = _inCountry(l);
    return _group.isEmpty ? list : list.where((c) => c.group == _group).toList();
  }

  /// The short label, unless two groups would then look the same.
  static String _uniqueLabel(List<String> groups, String g) {
    final short = _groupLabel(g);
    return groups.where((o) => _groupLabel(o) == short).length > 1 ? g : short;
  }

  /// "SE | Sport" → "Sport": the country is already in the tab above.
  static String _groupLabel(String g) {
    final m = RegExp(r'^[\s\[\(|]*[A-Za-z]{2,6}\s*[\]\)|:\-–•●]+\s*').firstMatch(g);
    final rest = m == null ? g : g.substring(m.end);
    return rest.trim().isEmpty ? g : rest.trim();
  }

  Future<void> _chooseCountries() async {
    final l = _list;
    if (l == null) return;
    final saved = await showCountryPicker(context, l.countries);
    if (saved == true) {
      setState(() {
        _country = '';
        _group = '';
      });
      _load();
    }
  }

  Future<void> _toggleFav(ChannelInfo c) async {
    await orSay(context, () => SessionScope.of(context).setFavourite(c.id, !c.favourite));
    if (mounted) await _load();
  }

  void _play(List<ChannelInfo> list, int index) {
    Navigator.of(context).push(PageRouteBuilder(
      transitionDuration: const Duration(milliseconds: 250),
      pageBuilder: (_, _, _) => TvPlayerPage(channels: list, index: index),
      transitionsBuilder: (_, a, _, child) => FadeTransition(opacity: a, child: child),
    ));
  }

  Future<void> _settings() async {
    final changed = await showLiveTvSettings(context);
    if (changed == true) {
      // The server loads the playlist in the background; give it a moment.
      setState(() => _list = null);
      await Future<void>.delayed(const Duration(seconds: 2));
      if (mounted) _load();
    }
  }

  @override
  Widget build(BuildContext context) {
    final pad = widget.pad;
    final l = _list;
    final admin = SessionScope.of(context).user?.isAdmin ?? false;

    // Not enough width for the tabs and these on one line: they go up beside
    // the heading, so nothing lies on top of the tabs.
    final compact = !Device.isTv && MediaQuery.sizeOf(context).width - (context.narrow ? 0 : 84) < 640 * context.textGrowth;
    final tools = <Widget>[
      SegmentedButton<bool>(
        showSelectedIcon: false,
        style: withFocusRing(SegmentedButton.styleFrom(
          backgroundColor: Pal.glass,
          selectedBackgroundColor: Colors.white,
          selectedForegroundColor: Colors.black,
          side: BorderSide.none,
        )),
        // A phone has little room on this line: icons only there.
        segments: [
          ButtonSegment(value: false, label: compact ? null : Text(tr('Channels')), icon: const Icon(Icons.list_rounded), tooltip: tr('Channels')),
          ButtonSegment(value: true, label: compact ? null : Text(tr('Guide')), icon: const Icon(Icons.grid_view_rounded), tooltip: tr('Guide')),
        ],
        selected: {_guideMode},
        onSelectionChanged: (v) {
          setState(() => _guideMode = v.first);
          if (_guideMode && _guide == null) _loadGuide();
        },
      ),
      if (admin) ...[
        const SizedBox(width: 4),
        IconButton(tooltip: tr('Live TV settings'), onPressed: _settings, icon: const Icon(Icons.tune_rounded, color: Pal.quiet)),
      ],
    ];
    final ready = l != null && l.configured && l.channels.isNotEmpty;

    final header = SliverToBoxAdapter(
      child: Padding(
        padding: EdgeInsets.fromLTRB(pad, context.low ? 0 : 22, compact && ready ? pad - 8 : pad, 6),
        child: Row(children: [
          Expanded(
            child: FittedBox(
              fit: BoxFit.scaleDown,
              alignment: Alignment.centerLeft,
              child: Row(children: [
                Text(tr('Live TV'), style: TextStyle(fontFamily: 'Outfit', fontSize: pageTitleSize(context), fontWeight: FontWeight.w600, letterSpacing: -0.3)),
                const SizedBox(width: 12),
                if (l != null && l.configured) Text('${l.channels.length}', style: const TextStyle(color: Pal.quiet, fontSize: 16)),
              ]),
            ),
          ),
          if (compact && ready) ...[const SizedBox(width: 10), ...tools],
          // Not set up yet: the Admin's settings button sits here; once
          // there are channels it moves to the row with the tabs.
          if (admin && (l == null || !l.configured || l.channels.isEmpty))
            IconButton(tooltip: tr('Live TV settings'), onPressed: _settings, icon: const Icon(Icons.tune_rounded, color: Pal.quiet)),
        ]),
      ),
    );

    if (_error != null && l == null) {
      return SliverMainAxisGroup(slivers: [header, _note(pad, _error!)]);
    }
    if (l == null) {
      return SliverMainAxisGroup(slivers: [
        header,
        const SliverToBoxAdapter(child: Padding(padding: EdgeInsets.all(40), child: Center(child: CircularProgressIndicator(color: Colors.white)))),
      ]);
    }
    if (!l.configured || l.channels.isEmpty) {
      return SliverMainAxisGroup(slivers: [
        header,
        SliverToBoxAdapter(
          child: Padding(
            padding: EdgeInsets.fromLTRB(pad, 20, pad, 40),
            child: Container(
              padding: const EdgeInsets.all(28),
              decoration: BoxDecoration(color: Pal.glass, borderRadius: BorderRadius.circular(24)),
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                const Icon(Icons.live_tv_rounded, size: 36, color: Pal.quiet),
                const SizedBox(height: 14),
                Text(
                  !l.configured ? tr('Live TV isn\u2019t set up yet') : tr('No channels yet'),
                  style: const TextStyle(fontSize: 19, fontWeight: FontWeight.w600),
                ),
                const SizedBox(height: 6),
                Text(
                  admin
                      ? (!l.configured
                          ? tr('Add your IPTV provider: an M3U playlist link or an Xtream login. It stays on the server.')
                          : tr('The channels are still loading, or the provider didn\u2019t send any. Open the settings to check.'))
                      : tr('Ask the Admin to add the IPTV provider.'),
                  style: const TextStyle(color: Pal.quiet, fontSize: 14.5),
                ),
                if (admin) ...[
                  const SizedBox(height: 18),
                  FilledButton.icon(
                    onPressed: _settings,
                    icon: const Icon(Icons.add_rounded),
                    label: Text(!l.configured ? tr('Set up live TV') : tr('Open settings')),
                  ),
                  if (l.configured) ...[
                    const SizedBox(height: 8),
                    TextButton(onPressed: _load, child: Text(tr('Check again'))),
                  ],
                ],
              ]),
            ),
          ),
        ),
      ]);
    }

    final tabs = _tabs(l);
    final groupsIn = _groupsIn(l);
    final shown = _shown(l);
    Widget chip(String label, bool on, VoidCallback onTap) => ChoiceChip(
          label: Text(label),
          selected: on,
          showCheckmark: false,
          selectedColor: Colors.white,
          backgroundColor: Pal.glass,
          side: BorderSide.none,
          shape: const StadiumBorder(),
          labelStyle: TextStyle(color: on ? Colors.black : Colors.white, fontWeight: FontWeight.w600),
          onSelected: (_) => onTap(),
        );
    final hint = !l.filtered && l.countries.length > 3;
    final pills = SliverToBoxAdapter(
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        if (hint)
          Padding(
            padding: EdgeInsets.fromLTRB(pad, 6, pad, 4),
            child: Material(
              color: Pal.glassHigh,
              borderRadius: BorderRadius.circular(18),
              child: InkWell(
                borderRadius: BorderRadius.circular(18),
                onTap: _chooseCountries,
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
                  child: Row(children: [
                    const Icon(Icons.public_rounded, color: Pal.quiet),
                    const SizedBox(width: 12),
                    Expanded(
                      child: Text(tr('{0} countries in your channel list. Pick the ones you want to see.', [l.countries.length]),
                          style: const TextStyle(fontSize: 14.5)),
                    ),
                    Text(tr('Choose'), style: TextStyle(fontWeight: FontWeight.w700)),
                  ]),
                ),
              ),
            ),
          ),
        // The tabs, then Channels / Guide and the settings on the same line,
        // so the remote reaches them all with left and right.
        Row(children: [
          Expanded(
            child: SizedBox(
          height: 58,
          child: ListView.separated(
            scrollDirection: Axis.horizontal,
            padding: EdgeInsets.fromLTRB(pad, 10, 12, 8),
            itemCount: tabs.length + 1,
            separatorBuilder: (_, _) => const SizedBox(width: 8),
            itemBuilder: (_, i) {
              if (i == tabs.length) {
                return ActionChip(
                  avatar: const Icon(Icons.public_rounded, size: 18, color: Pal.quiet),
                  label: Text(l.filtered ? tr('Countries') : tr('Choose countries')),
                  backgroundColor: Colors.transparent,
                  side: const BorderSide(color: Pal.line),
                  shape: const StadiumBorder(),
                  onPressed: _chooseCountries,
                );
              }
              final t = tabs[i];
              return chip(_tabLabel(l, t), t == _country, () {
                setState(() {
                  _country = t;
                  _group = '';
                });
                SessionScope.of(context).tvGroup = t;
              });
            },
          ),
            ),
          ),
          if (!compact) ...tools,
          SizedBox(width: pad - 8),
        ]),
        if (groupsIn.isNotEmpty)
          SizedBox(
            height: 50,
            child: ListView.separated(
              scrollDirection: Axis.horizontal,
              padding: EdgeInsets.fromLTRB(pad, 2, pad, 8),
              itemCount: groupsIn.length + 1,
              separatorBuilder: (_, _) => const SizedBox(width: 6),
              itemBuilder: (_, i) {
                final g = i == 0 ? '' : groupsIn[i - 1];
                final on = g == _group;
                return TextButton(
                  style: TextButton.styleFrom(
                    backgroundColor: on ? Pal.glassHigh : Colors.transparent,
                    foregroundColor: on ? Colors.white : Pal.quiet,
                    shape: const StadiumBorder(),
                    padding: const EdgeInsets.symmetric(horizontal: 14),
                  ),
                  onPressed: () => setState(() => _group = g),
                  child: Text(g.isEmpty ? tr('All') : _uniqueLabel(groupsIn, g)),
                );
              },
            ),
          ),
      ]),
    );

    // On top: what the mouse is on, or the first channel that shows something.
    // (Not on a TV or a phone on its side, where the rows need the height.)
    final peek = shown.where((c) => c.id == _peek).firstOrNull ?? shown.where((c) => c.now != null).firstOrNull;
    final now = Device.isTv || context.low || peek == null || peek.now == null
        ? const SliverToBoxAdapter()
        : SliverToBoxAdapter(
            child: Padding(
              padding: EdgeInsets.fromLTRB(pad, 14, pad, 10),
              child: _NowPanel(channel: peek, onWatch: () => _play(shown, shown.indexOf(peek))),
            ),
          );
    void look(int i) {
      if (i < shown.length && shown[i].now != null && _peek != shown[i].id) setState(() => _peek = shown[i].id);
    }

    if (_guideMode) {
      return SliverMainAxisGroup(slivers: [
        header,
        pills,
        now,
        SliverToBoxAdapter(
          child: _guide == null
              ? const Padding(padding: EdgeInsets.all(40), child: Center(child: CircularProgressIndicator(color: Colors.white)))
              : GuideGrid(
                  guide: _guide!,
                  channels: shown.take(200).toList(),
                  pad: pad,
                  onPlay: (i) => _play(shown, i),
                  onHover: look,
                ),
        ),
        const SliverToBoxAdapter(child: SizedBox(height: 48)),
      ]);
    }

    return SliverMainAxisGroup(slivers: [
      header,
      pills,
      now,
      if (shown.isEmpty)
        _note(pad, Device.isTv ? tr('No channels here yet. Hold OK on a channel to add it to your favourites.') : tr('No channels here yet. Tap the star on a channel to add it to your favourites.'))
      else
        SliverPadding(
          padding: EdgeInsets.fromLTRB(pad, 6, pad, 48),
          sliver: sliverRows(
            context,
            count: shown.length,
            gap: 8,
            row: (i) => MouseRegion(
              onEnter: (_) => look(i),
              child: ChannelRow(
                channel: shown[i],
                autofocus: i == 0,
                onTap: () => _play(shown, i),
                onFavourite: () => _toggleFav(shown[i]),
              ),
            ),
          ),
        ),
    ]);
  }

  Widget _note(double pad, String text) => SliverToBoxAdapter(
        child: Padding(
          padding: EdgeInsets.symmetric(horizontal: pad, vertical: 30),
          child: Text(text, style: const TextStyle(color: Pal.quiet, fontSize: 15)),
        ),
      );
}

/// What is on, big, under the moon: the top of the Live TV page.
class _NowPanel extends StatelessWidget {
  final ChannelInfo channel;
  final VoidCallback onWatch;
  const _NowPanel({required this.channel, required this.onWatch});

  @override
  Widget build(BuildContext context) {
    final p = channel.now!;
    final t = _nowSecs();
    final narrow = MediaQuery.sizeOf(context).width < 600;
    return ClipRRect(
      borderRadius: BorderRadius.circular(32),
      child: SizedBox(
        height: (narrow ? 230 : 280) + (context.textGrowth - 1).clamp(0.0, 1.0) * 120,
        child: Stack(fit: StackFit.expand, children: [
          MoonSea(moon: Alignment(narrow ? .72 : .6, -.4), radius: narrow ? 34 : 62, horizon: .72),
          const DecoratedBox(
            decoration: FadeBox(gradient: SoftFade(colors: [Color(0xCC08090D), Color(0x6608090D), Color(0x0008090D)], stops: [0, .5, .8])),
          ),
          Padding(
            padding: EdgeInsets.all(narrow ? 22 : 32),
            child: AnimatedSwitcher(
              duration: const Duration(milliseconds: 250),
              layoutBuilder: (now, old) => Stack(alignment: Alignment.bottomLeft, children: [...old, ?now]),
              child: Align(
                key: ValueKey('${channel.id} ${p.start}'),
                alignment: Alignment.bottomLeft,
                child: ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 620),
                  child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
                    Text(channel.name, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: Pal.soft, fontSize: 15, fontWeight: FontWeight.w500)),
                    const SizedBox(height: 4),
                    Text(p.title,
                        maxLines: narrow ? 2 : 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(fontFamily: 'Outfit', fontSize: narrow ? 28 : 42, fontWeight: FontWeight.w600, letterSpacing: -0.8, height: 1.1)),
                    const SizedBox(height: 10),
                    Row(children: [
                      SeenRing(((t - p.start) / (p.stop - p.start)).clamp(0.0, 1.0), size: 18, check: false),
                      const SizedBox(width: 10),
                      Flexible(
                        child: Text('${_clock(p.start)} \u2013 ${_clock(p.stop)}   ${tr('{0} min left', [((p.stop - t) / 60).ceil().clamp(0, 9999)])}',
                            maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: Pal.soft, fontSize: 14.5, fontWeight: FontWeight.w600)),
                      ),
                    ]),
                    SizedBox(height: narrow ? 14 : 20),
                    FilledButton.icon(onPressed: onWatch, icon: const Icon(Icons.play_arrow_rounded, size: 26), label: Text(tr('Watch'))),
                  ]),
                ),
              ),
            ),
          ),
        ]),
      ),
    );
  }
}

class ChannelLogo extends StatelessWidget {
  final ChannelInfo channel;
  final double size;
  const ChannelLogo(this.channel, {this.size = 56, super.key});

  @override
  Widget build(BuildContext context) {
    final fallback = Center(
      child: Text('${channel.number}', style: TextStyle(fontSize: size * 0.32, fontWeight: FontWeight.w700, color: Pal.quiet)),
    );
    return Container(
      width: size * 1.5,
      height: size,
      decoration: BoxDecoration(color: const Color(0xFF161925), borderRadius: BorderRadius.circular(14)),
      padding: const EdgeInsets.all(8),
      child: channel.logo == null
          ? fallback
          : CachedNetworkImage(
              imageUrl: channel.logo!,
              fit: BoxFit.contain,
              // Providers' logos can be huge; decode them small, so racing
              // down the list doesn't fill the TV's memory.
              memCacheWidth: (size * 3).round(),
              placeholder: (_, _) => fallback,
              errorWidget: (_, _, _) => fallback,
            ),
    );
  }
}

/// One channel: logo, name, what's on now (with a progress line) and next.
///
/// On a TV the whole row is one stop: OK starts the channel, and holding OK
/// opens a small menu (Watch, Add to / Remove from favourites). The star itself never takes
/// the remote's focus, so a press can't land on it by mistake.
class ChannelRow extends StatefulWidget {
  final ChannelInfo channel;
  final VoidCallback onTap;
  final VoidCallback onFavourite;
  final bool autofocus;
  const ChannelRow({required this.channel, required this.onTap, required this.onFavourite, this.autofocus = false, super.key});

  @override
  State<ChannelRow> createState() => _ChannelRowState();
}

class _ChannelRowState extends State<ChannelRow> {
  Timer? _hold;
  bool _held = false;

  static bool _ok(LogicalKeyboardKey k) =>
      k == LogicalKeyboardKey.select || k == LogicalKeyboardKey.enter || k == LogicalKeyboardKey.gameButtonA;

  KeyEventResult _key(FocusNode _, KeyEvent e) {
    if (!Device.isTv || !_ok(e.logicalKey)) return KeyEventResult.ignored;
    if (e is KeyDownEvent) {
      _held = false;
      _hold?.cancel();
      _hold = Timer(const Duration(milliseconds: 600), () {
        _held = true;
        _menu();
      });
    } else if (e is KeyUpEvent) {
      _hold?.cancel();
      if (!_held) widget.onTap();
      _held = false;
    }
    return KeyEventResult.handled;
  }

  @override
  void dispose() {
    _hold?.cancel();
    super.dispose();
  }

  /// The small menu for one channel (hold OK on a TV, long-press or
  /// right-click elsewhere).
  Future<void> _menu() async {
    final c = widget.channel;
    final pick = await showDialog<String>(
      context: context,
      builder: (ctx) => SimpleDialog(
        backgroundColor: Pal.panel,
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(24)),
        title: Text(c.name, maxLines: 1, overflow: TextOverflow.ellipsis),
        children: [
          _option(ctx, 'watch', Icons.play_arrow_rounded, tr('Watch'), autofocus: true),
          if (c.archiveDays > 0 && c.now != null) _option(ctx, 'over', Icons.replay_rounded, tr('Start over: {0}', [c.now!.title])),
          if (c.archiveDays > 0) _option(ctx, 'again', Icons.history_rounded, tr('Watch something from earlier')),
          _option(ctx, 'fav', c.favourite ? Icons.star_outline_rounded : Icons.star_rounded,
              c.favourite ? tr('Remove from favourites') : tr('Add to favourites')),
        ],
      ),
    );
    if (!mounted) return;
    if (pick == 'watch') widget.onTap();
    if (pick == 'fav') widget.onFavourite();
    if (pick == 'over' && c.now != null) {
      await playCatchUp(context, c, c.now!);
    } else if (pick == 'again') {
      await showCatchUp(context, c);
    }
  }

  Widget _option(BuildContext ctx, String value, IconData icon, String label, {bool autofocus = false}) => ListTile(
        autofocus: autofocus,
        focusColor: const Color(0x33FFFFFF),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
        contentPadding: const EdgeInsets.symmetric(horizontal: 24),
        leading: Icon(icon, color: Colors.white),
        title: Text(label),
        onTap: () => Navigator.pop(ctx, value),
      );

  @override
  Widget build(BuildContext context) {
    final channel = widget.channel, onTap = widget.onTap, onFavourite = widget.onFavourite, autofocus = widget.autofocus;
    final c = channel;
    final t = _nowSecs();
    final now = c.now;
    final done = now == null ? null : ((t - now.start) / (now.stop - now.start)).clamp(0.0, 1.0);
    return Focus(
      canRequestFocus: false,
      skipTraversal: true,
      onKeyEvent: _key,
      child: GestureDetector(
      excludeFromSemantics: true, // Lift offers it
      onLongPress: _menu,
      onSecondaryTap: _menu,
      child: Lift(
      onTap: onTap,
      onMore: _menu,
      autofocus: autofocus,
      grow: 1.012,
      radius: 24,
      child: Container(
        color: Pal.panel,
        padding: const EdgeInsets.all(12),
        child: Row(children: [
          ChannelLogo(c),
          const SizedBox(width: 16),
          if (c.logo != null) SizedBox(
            width: 34,
            child: Text('${c.number}', style: const TextStyle(color: Pal.faint, fontSize: 14, fontWeight: FontWeight.w600)),
          ),
          Expanded(
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Text(c.name, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w600)),
              const SizedBox(height: 3),
              if (now != null) ...[
                Text('${_clock(now.start)}  ${now.title}',
                    maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: Pal.text, fontSize: 13.5)),
                const SizedBox(height: 6),
                Row(children: [
                  SeenRing(done!, size: 14, check: false),
                  const SizedBox(width: 8),
                  Text(tr('{0} min left', [((now.stop - t) / 60).ceil()]), style: const TextStyle(color: Pal.quiet, fontSize: 12)),
                ]),
              ] else
                Text(c.group ?? tr('No guide'), style: const TextStyle(color: Pal.quiet, fontSize: 13)),
            ]),
          ),
          if (c.next != null && MediaQuery.sizeOf(context).width > 900 * context.textGrowth)
            SizedBox(
              width: 260,
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                Text(tr('NEXT'), style: TextStyle(color: Pal.faint, fontSize: 11, letterSpacing: 1.4, fontWeight: FontWeight.w600)),
                const SizedBox(height: 3),
                Text('${_clock(c.next!.start)}  ${c.next!.title}',
                    maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: Pal.quiet, fontSize: 13.5)),
              ]),
            ),
          ExcludeFocus(
            excluding: Device.isTv,
            child: IconButton(
              tooltip: c.favourite ? tr('Remove from favourites') : tr('Add to favourites'),
              onPressed: onFavourite,
              icon: Icon(c.favourite ? Icons.star_rounded : Icons.star_outline_rounded, color: c.favourite ? Colors.white : Pal.faint),
            ),
          ),
        ]),
      ),
      ),
      ),
    );
  }
}

/// The guide: channels down the side, time across, programmes as
/// rounded blocks. The current time is a thin line.
class GuideGrid extends StatelessWidget {
  final GuideView guide;
  final List<ChannelInfo> channels;
  final double pad;
  final void Function(int index) onPlay;
  final void Function(int index)? onHover;
  const GuideGrid({required this.guide, required this.channels, required this.pad, required this.onPlay, this.onHover, super.key});

  /// Where the guide opens: half an hour before now.
  double get _startX => (((_nowSecs() - 1800) - guide.from) / 60 * _pxPerMin).clamp(0, double.infinity).toDouble();

  static const _pxPerMin = 5.0;
  /// Room for two lines, also with large text.
  static double _rowOf(BuildContext context) => 72 * math.max(1, (1 + context.textGrowth) / 2);
  static const _side = 210.0;

  @override
  Widget build(BuildContext context) {
    final rows = {for (final r in guide.rows) r.channelId: r.programmes};
    final rowH = _rowOf(context);
    final from = guide.from;
    final width = (guide.to - from) / 60 * _pxPerMin;
    final t = _nowSecs();
    final nowX = (t - from) / 60 * _pxPerMin;
    final ticks = [for (var x = from; x < guide.to; x += 1800) x];

    final timeline = SizedBox(
      width: width,
      child: Stack(children: [
        Column(children: [
          SizedBox(
            height: 34,
            child: Stack(children: [
              for (final x in ticks)
                Positioned(
                  left: (x - from) / 60 * _pxPerMin,
                  top: 8,
                  child: Text(_clock(x), style: const TextStyle(color: Pal.quiet, fontSize: 12.5, fontWeight: FontWeight.w600)),
                ),
            ]),
          ),
          for (final (i, c) in channels.indexed)
            MouseRegion(
              onEnter: (_) => onHover?.call(i),
              child: SizedBox(
              height: rowH,
              child: Stack(children: [
                for (final p in rows[c.id] ?? const <ProgrammeInfo>[])
                  Positioned(
                    left: ((p.start < from ? from : p.start) - from) / 60 * _pxPerMin,
                    width: (((p.stop > guide.to ? guide.to : p.stop) - (p.start < from ? from : p.start)) / 60 * _pxPerMin - 4)
                        .clamp(8.0, double.infinity),
                    top: 4,
                    bottom: 4,
                    child: _ProgBlock(
                      p: p,
                      live: p.start <= t && p.stop > t,
                      again: p.stop <= t && canCatchUp(c, p),
                      // Over, on a channel with catch-up: watch it again.
                      onTap: () => p.stop <= t && canCatchUp(c, p) ? playCatchUp(context, c, p) : onPlay(i),
                    ),
                  ),
                if ((rows[c.id] ?? const []).isEmpty)
                  Positioned.fill(
                    child: Container(
                      margin: const EdgeInsets.fromLTRB(0, 4, 4, 4),
                      decoration: BoxDecoration(color: Pal.panel, borderRadius: BorderRadius.circular(22)),
                      alignment: Alignment.centerLeft,
                      padding: const EdgeInsets.only(left: 14),
                      child: Text(c.name, style: const TextStyle(color: Pal.faint, fontSize: 13)),
                    ),
                  ),
              ]),
            )),
        ]),
        if (nowX > 0 && nowX < width)
          Positioned(
            left: nowX - 1.5,
            top: 28,
            bottom: 0,
            child: Container(
              width: 3,
              decoration: FadeBox(
                borderRadius: BorderRadius.circular(2),
                gradient: const SoftFade(begin: Alignment.topCenter, end: Alignment.bottomCenter, colors: Pal.waveColors),
              ),
            ),
          ),
      ]),
    );

    return Padding(
      padding: EdgeInsets.fromLTRB(pad, 8, 0, 0),
      child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
        SizedBox(
          width: _side,
          child: Column(children: [
            const SizedBox(height: 34),
            for (final (i, c) in channels.indexed)
              SizedBox(
                height: rowH,
                child: Padding(
                  padding: const EdgeInsets.only(right: 10, top: 4, bottom: 4),
                  child: Lift(
                    onTap: () => onPlay(i),
                    radius: 20,
                    child: Container(
                      color: Pal.panel,
                      padding: const EdgeInsets.symmetric(horizontal: 10),
                      child: Row(children: [
                        ChannelLogo(c, size: 36),
                        const SizedBox(width: 10),
                        Expanded(
                          child: Text(c.name, maxLines: 2, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 13.5, fontWeight: FontWeight.w600)),
                        ),
                      ]),
                    ),
                  ),
                ),
              ),
          ]),
        ),
        Expanded(
          child: _StartAt(
            x: _startX,
            builder: (controller) => SingleChildScrollView(
              controller: controller,
              scrollDirection: Axis.horizontal,
              padding: EdgeInsets.only(right: pad),
              child: timeline,
            ),
          ),
        ),
      ]),
    );
  }
}

/// A horizontal scroll that opens at a given place (and keeps where the
/// person scrolled to when the guide refreshes).
class _StartAt extends StatefulWidget {
  final double x;
  final Widget Function(ScrollController) builder;
  const _StartAt({required this.x, required this.builder});

  @override
  State<_StartAt> createState() => _StartAtState();
}

class _StartAtState extends State<_StartAt> {
  late final ScrollController _c = ScrollController(initialScrollOffset: widget.x);

  @override
  void dispose() {
    _c.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.builder(_c);
}

class _ProgBlock extends StatelessWidget {
  final ProgrammeInfo p;
  final bool live;
  /// Over, and can be watched again.
  final bool again;
  final VoidCallback onTap;
  const _ProgBlock({required this.p, required this.live, this.again = false, required this.onTap});

  @override
  Widget build(BuildContext context) => Tooltip(
        message: p.descr ?? p.title,
        waitDuration: const Duration(milliseconds: 600),
        child: Material(
          color: live ? const Color(0xFF252A3C) : Pal.panel,
          borderRadius: BorderRadius.circular(22),
          clipBehavior: Clip.antiAlias,
          child: InkWell(
            onTap: onTap,
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisAlignment: MainAxisAlignment.center, children: [
                Text(p.title,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(fontSize: 13.5, fontWeight: live ? FontWeight.w600 : FontWeight.w500, color: live ? Colors.white : Pal.text)),
                Text('${again ? '\u21BA  ' : ''}${_clock(p.start)} \u2013 ${_clock(p.stop)}',
                    maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: Pal.quiet, fontSize: 11.5)),
              ]),
            ),
          ),
        ),
      );
}

/// Full-screen live TV. Up/down (or channel up/down on a remote) zaps,
/// OK or a tap shows what's on, Back leaves.
class TvPlayerPage extends StatefulWidget {
  final List<ChannelInfo> channels;
  final int index;
  const TvPlayerPage({required this.channels, required this.index, super.key});

  @override
  State<TvPlayerPage> createState() => _TvPlayerPageState();
}

class _TvPlayerPageState extends State<TvPlayerPage> {
  /// Google TV: Android's own player, as for films. It draws the picture
  /// behind the app.
  final bool _exo = Device.useExo;
  late final Player _player = _exo ? Player(platformPlayer: ExoPlatformPlayer(live: true)) : Player();
  late final VideoController _video = VideoController(_player, configuration: videoConfig());
  late int _index = widget.index;
  bool _info = true;
  bool _buffering = true;
  Timer? _hide;
  Timer? _zap;
  final _subs = <StreamSubscription<dynamic>>[];
  /// The mini guide over the picture (OK opens it), and where its cursor is.
  bool _guide = false;
  int _cursor = 0;
  Timer? _guideHide;
  /// Channel number being typed with the number keys.
  String _digits = '';
  String? _digitNote;
  Timer? _digitTimer;

  ChannelInfo get _channel => widget.channels[_index];

  // ---- computers: sound and full screen ----
  static final bool _desktop =
      !Device.isTv && !const bool.fromEnvironment('PALANTIRI_FORCE_PHONE') && (Platform.isWindows || Platform.isLinux || Platform.isMacOS);
  static const _mkChannel = MethodChannel('com.alexmercerind/media_kit_video');
  bool _fullscreen = false;
  late final Session _session = SessionScope.read(context);

  Future<void> _toggleFullscreen() async {
    try {
      await _mkChannel.invokeMethod(_fullscreen ? 'Utils.ExitNativeFullscreen' : 'Utils.EnterNativeFullscreen');
      if (mounted) setState(() => _fullscreen = !_fullscreen);
    } catch (_) {}
    if (mounted) _showInfo();
  }

  void _louder(double by) {
    // While casting the sound is on the TV.
    if (_casting) return;
    _player.setVolume((_player.state.volume + by).clamp(0, 100));
    _showInfo();
  }

  /// Off, or back to how loud it was.
  void _mute() {
    if (_casting) return;
    _player.setVolume(_player.state.volume > 0 ? 0 : _session.tvVolume);
    _showInfo();
  }

  void _wheel(PointerSignalEvent e) {
    if (e is! PointerScrollEvent || e.scrollDelta.dy == 0) return;
    _louder(e.scrollDelta.dy < 0 ? 5 : -5);
  }

  void _openGuide() {
    setState(() {
      _guide = true;
      _cursor = _index;
      _info = false;
    });
    _keepGuide();
  }

  /// The guide closes by itself after a while without a press.
  void _keepGuide() {
    _guideHide?.cancel();
    _guideHide = Timer(const Duration(seconds: 12), () {
      if (mounted) setState(() => _guide = false);
    });
  }

  void _moveCursor(int by) {
    final n = widget.channels.length;
    setState(() => _cursor = ((_cursor + by) % n + n) % n);
    _keepGuide();
  }

  void _jumpTo(int i) {
    _guideHide?.cancel();
    setState(() {
      _guide = false;
      _index = i;
    });
    _zap?.cancel();
    _open();
  }

  /// Number keys: type a channel number; it switches a moment after the
  /// last digit.
  void _digit(int d) {
    _digitTimer?.cancel();
    setState(() {
      _digits = '$_digits$d';
      if (_digits.length > 4) _digits = _digits.substring(_digits.length - 4);
      _digitNote = null;
    });
    _digitTimer = Timer(const Duration(milliseconds: 1500), () {
      if (!mounted) return;
      final n = int.tryParse(_digits) ?? -1;
      final i = widget.channels.indexWhere((c) => c.number == n);
      setState(() {
        _digits = '';
        _digitNote = i < 0 ? tr('No channel {0} here', [n]) : null;
      });
      if (i >= 0) {
        _jumpTo(i);
      } else {
        _digitTimer = Timer(const Duration(seconds: 2), () {
          if (mounted) setState(() => _digitNote = null);
        });
      }
    });
  }

  static int? _digitOf(LogicalKeyboardKey k) {
    const keys = [
      [LogicalKeyboardKey.digit0, LogicalKeyboardKey.numpad0],
      [LogicalKeyboardKey.digit1, LogicalKeyboardKey.numpad1],
      [LogicalKeyboardKey.digit2, LogicalKeyboardKey.numpad2],
      [LogicalKeyboardKey.digit3, LogicalKeyboardKey.numpad3],
      [LogicalKeyboardKey.digit4, LogicalKeyboardKey.numpad4],
      [LogicalKeyboardKey.digit5, LogicalKeyboardKey.numpad5],
      [LogicalKeyboardKey.digit6, LogicalKeyboardKey.numpad6],
      [LogicalKeyboardKey.digit7, LogicalKeyboardKey.numpad7],
      [LogicalKeyboardKey.digit8, LogicalKeyboardKey.numpad8],
      [LogicalKeyboardKey.digit9, LogicalKeyboardKey.numpad9],
    ];
    for (var d = 0; d < 10; d++) {
      if (keys[d].contains(k)) return d;
    }
    return null;
  }

  @override
  void initState() {
    super.initState();
    // A film that was loaded ahead gives its decoder and its share of the
    // network to the channel.
    WarmPlayer.unload();
    final night = SessionScope.read(context).nightMode;
    if (_exo || night) NightSound.apply(_player, night);
    if (_player.platform case final ExoPlatformPlayer p) {
      // The speed of the last film would still be set.
      p.setRate(1);
      p.onNoSound = _noSound;
    }
    if (_desktop) {
      _player.setVolume(_session.tvVolume);
      _subs.add(_player.stream.volume.listen((v) {
        if (v > 0) _session.tvVolume = v;
      }));
    }
    // The TV's screensaver stays away while a channel plays.
    _subs.add(_player.stream.playing.listen((p) => screensaverHold.value = p));
    _subs.add(_player.stream.buffering.listen((b) {
      if (mounted) setState(() => _buffering = b);
    }));
    // mpv reports harmless errors too (a missing hardware decoder, say),
    // so only act when the picture hasn't started a few seconds on.
    _subs.add(_player.stream.error.listen((e) {
      _trouble.add(e);
      if (_exo) {
        // Android's player only reports what it can't get past itself.
        _lost('error');
        return;
      }
      final asked = _asked;
      Future<void>.delayed(const Duration(seconds: 4), () {
        if (mounted && asked == _asked && !_stall.played && _player.state.position == Duration.zero) _lost('did not start');
      });
    }));
    // A channel has no end: the provider or the network let go.
    _subs.add(_player.stream.completed.listen((done) {
      if (done) _lost('the stream stopped');
    }));
    _subs.add(_player.stream.position.listen((_) {
      if (!_stall.played) return;
      _worked = true;
      _reconnect.fine();
    }));
    _casting = Cast.connected;
    Cast.changed.addListener(_castChanged);
    if (Cast.supported) _subs.add(Cast.state.listen(_castState));
    _delayTick;
    _sight = AppLifecycleListener(onHide: Device.isTv ? _outOfSight : null, onShow: _inSight);
    unawaited(_roomToPause());
    _open();
  }

  // ---- on a Chromecast or Google TV ----

  /// The channel plays there; this page only picks channels.
  bool _casting = false;
  bool _castFailed = false;
  Timer? _castGaveUp;

  Future<void> _castIt() async {
    if (!await showCastPicker(context, playing: true) || !mounted) return;
    if (_casting) return;
    _casting = true;
    // Some providers allow one connection: let go of ours first.
    await _player.stop();
    if (mounted) _open();
  }

  /// The TV went away or casting was stopped: the channel plays here again.
  void _castChanged() {
    if (!mounted || !_casting || Cast.connected) return;
    _castGaveUp?.cancel();
    _casting = false;
    _open();
  }

  void _castState(CastPlay s) {
    if (!mounted || !_casting) return;
    _castGaveUp?.cancel();
    if (s != CastPlay.idle && s != CastPlay.finished) {
      if (_castFailed) setState(() => _castFailed = false);
      return;
    }
    // Between two channels it is idle for a moment too.
    _castGaveUp = Timer(const Duration(seconds: 4), () {
      if (mounted && _casting) setState(() => _castFailed = true);
    });
  }

  // ---- a lost connection ----
  late final _reconnect = Reconnect(open: _again, gone: tr("This channel can't be reached. Try another one, or come back later."));
  late final _stall = StallWatch(_player, onStall: () => _lost('stood still'), patience: (played) => Duration(seconds: played ? 12 : 25));
  final _trouble = PlayerTrouble();

  // ---- live, or behind ----
  final _delay = LiveDelay();
  DateTime _ticked = DateTime.now();
  late final Timer _delayTick = Timer.periodic(const Duration(seconds: 1), (_) {
    final t = DateTime.now();
    final passed = t.difference(_ticked);
    _ticked = t;
    if (!_casting && !passed.isNegative) _delay.tick(passed, _player.state.position);
  });
  /// Where the remote stands: the live button, pause, or neither.
  _Spot _spot = _Spot.none;
  bool get _late => !_casting && (_delay.behind.value ?? 0) > 0;

  /// Opening the channel again starts at what is sent now.
  void _goLive() {
    _spot = _Spot.none;
    if (_late || _paused) {
      _open();
    } else {
      _showInfo();
    }
  }

  // ---- pause ----
  /// The person paused it. The channel goes on arriving in memory, as much
  /// as fits; after that it goes on from live.
  bool _paused = false;
  /// The connection went while it was paused.
  bool _gone = false;

  void _pause() {
    if (_casting || _paused || !_stall.played) return;
    setState(() => _paused = true);
    _player.pause();
    _showInfo();
  }

  void _resume() {
    if (!_paused) return;
    if (_gone) return _open();
    setState(() => _paused = false);
    _player.play();
    _showInfo();
  }

  void _playPause() => _paused ? _resume() : _pause();

  /// A TV's own menu came up, or it was turned off: the channel's sound
  /// mustn't go on with nothing to see. Back here it is live again.
  late final AppLifecycleListener _sight;
  bool _left = false;
  void _outOfSight() {
    if (_casting || _paused) return;
    _left = true;
    _pause();
    if (!_paused) _player.pause();
  }

  void _inSight() {
    if (!_left) return;
    _left = false;
    if (mounted && !_casting) _open();
  }

  /// Room for what arrives during a pause, and little for what was seen
  /// (nothing here jumps back).
  Future<void> _roomToPause() async {
    final np = _player.platform;
    if (np is! NativePlayer) return;
    for (final (k, v) in [
      ('cache-on-disk', 'no'),
      ('demuxer-donate-buffer', 'no'),
      ('demuxer-max-back-bytes', '${16 << 20}'),
      ('demuxer-max-bytes', '${(_desktop ? 1024 : Device.lite ? 48 : 128) << 20}'),
    ]) {
      try {
        await np.setProperty(k, v);
      } catch (_) {}
    }
  }

  /// Counts every opening, so a late error isn't blamed on the next channel.
  int _asked = 0;
  /// This channel has shown a picture since it was picked.
  bool _worked = false;

  void _lost(String why) {
    if (!mounted || _casting || (_zap?.isActive ?? false)) return;
    if (_paused) {
      // Nothing starts by itself during a pause.
      _gone = true;
      return;
    }
    _trouble.add('${_channel.name}: $why');
    _reconnect.lost();
    // Not a word about reconnecting to something that never was there.
    if (!_worked && _reconnect.note.value == tr('Reconnecting…')) {
      _reconnect.note.value = _reconnect.tries < 3 ? null : tr('This channel didn\u2019t start. Still trying\u2026');
    }
  }

  /// Channels whose sound this device can't play (old MPEG sound, on some
  /// TVs): the server sends those with AAC sound.
  static final _otherSound = <int>{};
  /// What the player has open.
  String? _opened;

  void _noSound(String url) {
    if (!mounted || _casting || url != _opened) return;
    if (_otherSound.add(_channel.id)) _again();
  }

  void _again() {
    // (Out of sight nothing is opened: [_inSight] does that.)
    if (!mounted || _left) return;
    _asked++;
    _stall.reset();
    _delay.reset();
    _paused = false;
    _gone = false;
    final url = SessionScope.read(context).channelUrl(_channel.id);
    if (_casting) {
      _castGaveUp?.cancel();
      setState(() {
        _buffering = false;
        _castFailed = false;
      });
      final logo = _channel.logo;
      Cast.load(
        url: '$url&format=mp4',
        title: _channel.name,
        image: logo != null && logo.startsWith('http') ? logo : null,
        live: true,
      ).catchError((_) {
        if (mounted) setState(() => _castFailed = true);
      });
      return;
    }
    setState(() => _buffering = true);
    final at = _exo && _otherSound.contains(_channel.id) ? '$url&format=mp4' : url;
    _opened = at;
    _player.open(Media(at));
  }

  void _open() {
    _worked = false;
    _reconnect.fine();
    _again();
    _showInfo();
  }

  void _showInfo() {
    if (!_info) setState(() => _info = true);
    _hide?.cancel();
    // Nothing to see behind them while it plays on the TV.
    if (_casting) return;
    // Paused: they stay until it plays again.
    if (_paused) return;
    // A screen reader needs time to find the buttons, so there they stay.
    if (WidgetsBinding.instance.platformDispatcher.accessibilityFeatures.accessibleNavigation) return;
    _hide = Timer(const Duration(seconds: 5), () {
      if (mounted) {
        setState(() {
          _info = false;
          _spot = _Spot.none;
        });
      }
    });
  }

  /// Zapping: the overlay moves at once, the stream follows after a
  /// short pause so holding the key flicks through channels smoothly.
  void _step(int by) {
    final n = widget.channels.length;
    _spot = _Spot.none;
    setState(() => _index = (_index + by) % n < 0 ? (_index + by) % n + n : (_index + by) % n);
    _showInfo();
    _reconnect.fine();
    _zap?.cancel();
    _zap = Timer(const Duration(milliseconds: 450), _open);
  }

  @override
  void dispose() {
    Cast.changed.removeListener(_castChanged);
    _sight.dispose();
    _castGaveUp?.cancel();
    _hide?.cancel();
    _zap?.cancel();
    _guideHide?.cancel();
    _digitTimer?.cancel();
    for (final s in _subs) {
      s.cancel();
    }
    _delayTick.cancel();
    _delay.dispose();
    _stall.dispose();
    _reconnect.dispose();
    if (_fullscreen) _mkChannel.invokeMethod('Utils.ExitNativeFullscreen').catchError((_) => null);
    _trouble.tell('player: live TV', _channel.name);
    screensaverHold.value = false;
    _player.dispose();
    super.dispose();
  }

  KeyEventResult _onKey(FocusNode _, KeyEvent e) {
    final k = e.logicalKey;
    if (e is KeyUpEvent && k != LogicalKeyboardKey.escape && k != LogicalKeyboardKey.goBack) return KeyEventResult.ignored;
    if (_digitOf(k) case final d? when e is KeyDownEvent) {
      _digit(d);
      return KeyEventResult.handled;
    }
    if (_desktop && e is! KeyUpEvent) {
      if (k == LogicalKeyboardKey.keyF || k == LogicalKeyboardKey.f11) {
        if (e is KeyDownEvent) _toggleFullscreen();
        return KeyEventResult.handled;
      }
      if (k == LogicalKeyboardKey.keyM) {
        if (e is KeyDownEvent) _mute();
        return KeyEventResult.handled;
      }
      // Up and down change channel here, so the sound has + and −.
      if (k == LogicalKeyboardKey.add || k == LogicalKeyboardKey.equal || k == LogicalKeyboardKey.numpadAdd) {
        _louder(5);
        return KeyEventResult.handled;
      }
      if (k == LogicalKeyboardKey.minus || k == LogicalKeyboardKey.numpadSubtract) {
        _louder(-5);
        return KeyEventResult.handled;
      }
    }
    if (_guide) {
      // The mini guide has the remote: up/down move, OK switches, back or
      // left closes it.
      if (k == LogicalKeyboardKey.arrowUp || k == LogicalKeyboardKey.channelUp) {
        _moveCursor(-1);
      } else if (k == LogicalKeyboardKey.arrowDown || k == LogicalKeyboardKey.channelDown) {
        _moveCursor(1);
      } else if (k == LogicalKeyboardKey.select || k == LogicalKeyboardKey.enter || k == LogicalKeyboardKey.arrowRight) {
        if (e is KeyDownEvent) _jumpTo(_cursor);
      } else if (k == LogicalKeyboardKey.escape || k == LogicalKeyboardKey.goBack || k == LogicalKeyboardKey.arrowLeft) {
        // Back closes on release, so Android doesn't see a second back.
        if (e is KeyUpEvent || k == LogicalKeyboardKey.arrowLeft) setState(() => _guide = false);
      }
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.mediaPlayPause || k == LogicalKeyboardKey.mediaPlay || k == LogicalKeyboardKey.mediaPause ||
        (k == LogicalKeyboardKey.space && !Device.isTv)) {
      if (e is KeyDownEvent) {
        if (k == LogicalKeyboardKey.mediaPlay) {
          _resume();
        } else if (k == LogicalKeyboardKey.mediaPause) {
          _pause();
        } else {
          _playPause();
        }
      }
      return KeyEventResult.handled;
    }
    // Right steps onto the live button (when it is behind) and then pause,
    // left steps back, OK presses.
    if (!_casting && (k == LogicalKeyboardKey.arrowRight || k == LogicalKeyboardKey.arrowLeft)) {
      final right = k == LogicalKeyboardKey.arrowRight;
      if (e is KeyDownEvent) {
        setState(() => _spot = switch (_spot) {
              _Spot.none => right ? (_late ? _Spot.live : _Spot.pause) : _Spot.none,
              _Spot.live => right ? _Spot.pause : _Spot.none,
              _Spot.pause => right ? _Spot.pause : (_late ? _Spot.live : _Spot.none),
            });
      }
      _showInfo();
      return KeyEventResult.handled;
    }
    if ((_spot != _Spot.none || (_paused && Device.isTv)) && (k == LogicalKeyboardKey.select || k == LogicalKeyboardKey.enter)) {
      if (e is KeyDownEvent) _spot == _Spot.live ? _goLive() : _playPause();
      return KeyEventResult.handled;
    }
    if ((k == LogicalKeyboardKey.select || k == LogicalKeyboardKey.enter) && e is KeyDownEvent && Device.isTv) {
      _openGuide();
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.arrowUp || k == LogicalKeyboardKey.channelUp || k == LogicalKeyboardKey.pageUp) {
      _step(-1);
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.arrowDown || k == LogicalKeyboardKey.channelDown || k == LogicalKeyboardKey.pageDown) {
      _step(1);
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.select || k == LogicalKeyboardKey.enter || k == LogicalKeyboardKey.space ||
        k == LogicalKeyboardKey.arrowLeft || k == LogicalKeyboardKey.arrowRight) {
      // Left/right only show the info: letting them through moved the focus
      // onto the hidden on-screen buttons, and then up/down stopped zapping.
      _showInfo();
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.escape || k == LogicalKeyboardKey.goBack) {
      // Back goes back to the channel list. Android acts on back when the
      // button is let go, so leave on the release and keep both halves:
      // leaving on the press let the release reach the list as a second
      // back, which closed the app.
      if (e is KeyUpEvent) {
        // Out of full screen first, then back to the channels.
        if (_fullscreen) {
          _toggleFullscreen();
        } else {
          Navigator.of(context).maybePop();
        }
      }
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  /// What each channel shows now, as a picture, until that programme ends.
  final _pictures = <int, (int, String?)>{};

  /// The programme's picture from the guide; the channel's logo without one.
  Widget _picture(ChannelInfo c, ProgrammeInfo? now, double width) {
    final known = _pictures[c.id];
    if (now != null && (known == null || known.$1 != now.stop)) {
      _pictures[c.id] = (now.stop, null);
      callServer(SessionScope.read(context), 'GET', '/api/livetv/channels/${c.id}/picture').then((r) {
        if (mounted) setState(() => _pictures[c.id] = (now.stop, (r as Map<String, dynamic>)['picture'] as String?));
      }, onError: (_) {});
    }
    final url = now == null ? null : _pictures[c.id]?.$2;
    final logo = SizedBox(width: width, height: width * 9 / 16, child: FittedBox(child: ChannelLogo(c, size: 60)));
    if (url == null) return logo;
    return ClipRRect(
      borderRadius: BorderRadius.circular(14),
      child: SizedBox(
        width: width,
        height: width * 9 / 16,
        child: CachedNetworkImage(imageUrl: url, fit: BoxFit.cover, memCacheWidth: 480, placeholder: (_, _) => logo, errorWidget: (_, _, _) => logo),
      ),
    );
  }

  /// Channels starred or not here, since the list was read.
  final _starred = <int, bool>{};

  Future<void> _star(ChannelInfo c) async {
    final on = !(_starred[c.id] ?? c.favourite);
    setState(() => _starred[c.id] = on);
    _showInfo();
    try {
      await SessionScope.read(context).setFavourite(c.id, on);
    } catch (_) {
      if (mounted) setState(() => _starred[c.id] = !on);
    }
  }

  Widget _round(IconData icon, String label, VoidCallback? onTap, {double size = 48, bool white = false}) => IconButton(
        tooltip: label,
        onPressed: onTap,
        iconSize: size * .46,
        style: IconButton.styleFrom(
          fixedSize: Size.square(size),
          padding: EdgeInsets.zero,
          backgroundColor: white ? Colors.white : const Color(0x33FFFFFF),
          foregroundColor: white ? Colors.black : Colors.white,
          disabledBackgroundColor: const Color(0x1FFFFFFF),
          disabledForegroundColor: Pal.quiet,
        ),
        icon: Icon(icon),
      );

  /// Phones and computers: what is on, and one row of buttons under it with
  /// pause in the middle.
  Widget _panel(ChannelInfo c, ProgrammeInfo? now, int t) {
    final narrow = context.narrow;
    // (Not the one that has begun since the list was read.)
    final next = c.next != null && c.next!.start > t ? c.next : null;
    final starred = _starred[c.id] ?? c.favourite;
    const small = TextStyle(color: Pal.soft, fontSize: 13.5);
    return ValueListenableBuilder<int?>(
      valueListenable: _delay.behind,
      builder: (_, secs, _) {
        final live = _casting || secs == null ? null : LiveButton(behind: secs, paused: _paused, onTap: _goLive);
        // How far behind it is needs a line of its own on a phone.
        final above = narrow && (secs ?? 0) > 0;
        return Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          if (above && live != null) Padding(padding: const EdgeInsets.only(bottom: 12), child: Align(alignment: Alignment.centerRight, child: live)),
          Row(children: [
            // The smallest phones need the room for the programme's name.
            if (MediaQuery.sizeOf(context).width >= 350 * context.textGrowth) ...[
              _picture(c, now, narrow ? 104 : 148),
              const SizedBox(width: 16),
            ],
            Expanded(
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisSize: MainAxisSize.min, children: [
                Text('${c.number} · ${c.name}', maxLines: 1, overflow: TextOverflow.ellipsis, style: small.copyWith(fontWeight: FontWeight.w600)),
                const SizedBox(height: 3),
                if (now != null)
                  Text(now.title,
                      maxLines: context.low ? 1 : 2,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(fontFamily: 'Outfit', fontSize: narrow ? 21 : 25, height: 1.15, fontWeight: FontWeight.w600, letterSpacing: -0.3)),
              ]),
            ),
            if (!above && live != null) ...[const SizedBox(width: 12), Flexible(flex: 0, child: live)],
          ]),
          if (now != null) ...[
            const SizedBox(height: 14),
            ClipRRect(
              borderRadius: BorderRadius.circular(3),
              child: LinearProgressIndicator(
                value: ((t - now.start) / (now.stop - now.start)).clamp(0.0, 1.0),
                minHeight: 4,
                color: Colors.white,
                backgroundColor: const Color(0x33FFFFFF),
              ),
            ),
            const SizedBox(height: 8),
          ] else
            const SizedBox(height: 10),
          Row(children: [
            if (now != null) Text('${_clock(now.start)} \u2013 ${_clock(now.stop)}', style: small),
            const SizedBox(width: 20),
            Expanded(
              child: next == null
                  ? const SizedBox.shrink()
                  : Text(tr('Next  {0}  {1}', [_clock(next.start), next.title]),
                      maxLines: 1, overflow: TextOverflow.ellipsis, textAlign: TextAlign.right, style: small.copyWith(color: Pal.quiet)),
            ),
          ]),
          SizedBox(height: context.low ? 8 : 16),
          Row(children: [
            if (_desktop) const Expanded(child: SizedBox.shrink()),
            for (final (i, b) in [
              _round(Icons.format_list_bulleted_rounded, tr('Channels'), _openGuide),
              _round(Icons.keyboard_arrow_down_rounded, tr('Next channel'), () => _step(1), size: 52),
              _round(_paused ? Icons.play_arrow_rounded : Icons.pause_rounded, _paused ? tr('Play') : tr('Pause'), _casting || secs == null ? null : _playPause,
                  size: context.low ? 56 : 66, white: !_casting && secs != null),
              _round(Icons.keyboard_arrow_up_rounded, tr('Previous channel'), () => _step(-1), size: 52),
              _round(starred ? Icons.star_rounded : Icons.star_outline_rounded, starred ? tr('Remove from favourites') : tr('Add to favourites'), () => _star(c)),
            ].indexed) ...[
              if (i > 0) _desktop ? const SizedBox(width: 14) : const Spacer(),
              b,
            ],
            if (_desktop)
              Expanded(
                child: Align(alignment: Alignment.centerRight, child: FittedBox(fit: BoxFit.scaleDown, child: _soundAndScreen())),
              ),
          ]),
        ]);
      },
    );
  }

  /// TVs: the live button and pause, once the picture has started.
  Widget _liveAndPause() => _casting
      ? const SizedBox.shrink()
      : ValueListenableBuilder<int?>(
          valueListenable: _delay.behind,
          builder: (_, secs, _) => secs == null
              ? const SizedBox.shrink()
              : Row(mainAxisSize: MainAxisSize.min, children: [
                  LiveButton(behind: secs, paused: _paused, selected: _spot == _Spot.live && secs > 0, onTap: _goLive),
                  const SizedBox(width: 8),
                  PauseButton(paused: _paused, selected: _spot == _Spot.pause, onTap: _playPause),
                  const SizedBox(width: 8),
                ]),
        );

  /// Computers only.
  Widget _soundAndScreen() => Row(mainAxisSize: MainAxisSize.min, children: [
        // The arrow keys stay with the channels after the slider was used.
        if (!_casting) ExcludeFocus(child: VolumeControl(player: _player, onChange: _showInfo, onMute: _mute)),
        const SizedBox(width: 8),
        IconButton.filledTonal(
          tooltip: _fullscreen ? tr('Leave full screen') : tr('Full screen'),
          onPressed: _toggleFullscreen,
          icon: Icon(_fullscreen ? Icons.fullscreen_exit_rounded : Icons.fullscreen_rounded),
        ),
        const SizedBox(width: 8),
      ]);

  @override
  Widget build(BuildContext context) {
    final c = _channel;
    final t = _nowSecs();
    // The list was read when the page opened; by now the next one may be on.
    final now = [c.now, c.next].where((p) => p != null && p.start <= t && p.stop > t).firstOrNull;
    final phone = context.narrow;
    return Scaffold(
      backgroundColor: _exo ? Colors.transparent : Colors.black,
      body: Focus(
        autofocus: true,
        onKeyEvent: _onKey,
        // On a TV the remote does everything, so the on-screen buttons (for
        // touch and mouse) never take the focus.
        child: ExcludeFocus(
          excluding: Device.isTv,
          // A mouse that moves brings the buttons back, and the pointer goes
          // away together with them.
          child: MouseRegion(
          cursor: _info || _guide ? MouseCursor.defer : SystemMouseCursors.none,
          onHover: (_) => _guide ? _keepGuide() : _showInfo(),
          child: GestureDetector(
          onTap: () => _guide ? setState(() => _guide = false) : _showInfo(),
          onVerticalDragEnd: (d) {
            final v = d.primaryVelocity ?? 0;
            if (v.abs() > 300) _step(v < 0 ? 1 : -1);
          },
          child: Stack(fit: StackFit.expand, children: [
            if (!_exo) LookedVideo(controller: _video),
            // Only the picture listens for a double click, not the buttons:
            // two quick clicks on Next channel are two channels.
            if (_desktop)
              Listener(
                onPointerSignal: _wheel,
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  excludeFromSemantics: true,
                  onTap: () => _guide ? setState(() => _guide = false) : _showInfo(),
                  onDoubleTap: _toggleFullscreen,
                ),
              ),
            if (_casting)
              Center(
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 32),
                  child: Column(mainAxisSize: MainAxisSize.min, children: [
                    Icon(Icons.cast_connected_rounded, size: 44, color: _castFailed ? Pal.quiet : Pal.amber),
                    const SizedBox(height: 14),
                    Text(
                      _castFailed ? tr('This channel can’t be played on {0}.', [Cast.deviceName]) : tr('Playing on {0}', [Cast.deviceName]),
                      textAlign: TextAlign.center,
                      style: const TextStyle(fontSize: 18, fontWeight: FontWeight.w600),
                    ),
                    const SizedBox(height: 18),
                    OutlinedButton(onPressed: Cast.stopCasting, child: Text(tr('Stop casting'))),
                  ]),
                ),
              ),
            if (_guide) Positioned(left: 0, top: 0, bottom: 0, child: _MiniGuide(channels: widget.channels, cursor: _cursor, playing: _index, onPick: _jumpTo)),
            if (_digits.isNotEmpty || _digitNote != null)
              Positioned(
                top: 28,
                right: 36,
                child: Container(
                  padding: const EdgeInsets.symmetric(horizontal: 20, vertical: 10),
                  decoration: BoxDecoration(color: const Color(0xCC000000), borderRadius: BorderRadius.circular(16)),
                  child: Text(_digitNote ?? _digits,
                      style: TextStyle(fontSize: _digitNote == null ? 44 : 18, fontWeight: FontWeight.w700, fontFeatures: const [FontFeature.tabularFigures()])),
                ),
              ),
            if (_buffering && !_paused)
              const Center(child: SizedBox(width: 44, height: 44, child: CircularProgressIndicator(color: Colors.white, strokeWidth: 3))),
            // Under the turning circle.
            Positioned.fill(child: Padding(padding: const EdgeInsets.only(top: 130), child: ReconnectNote(_reconnect))),
            // A remote can't reach these; it has a key for each.
            if (!Device.isTv) Positioned(
              top: 0,
              left: 0,
              child: SafeArea(
                child: AnimatedOpacity(
                  opacity: _info ? 1 : 0,
                  duration: const Duration(milliseconds: 300),
                  child: Padding(
                    padding: const EdgeInsets.all(16),
                    child: IconButton.filledTonal(
                      tooltip: tr('Back'),
                      onPressed: () => Navigator.of(context).maybePop(),
                      icon: const Icon(Icons.arrow_back_rounded),
                    ),
                  ),
                ),
              ),
            ),
            if (!Device.isTv) Positioned(
              top: 0,
              right: 0,
              child: SafeArea(
                child: IgnorePointer(
                  ignoring: !_info,
                  child: AnimatedOpacity(
                    opacity: _info ? 1 : 0,
                    duration: const Duration(milliseconds: 300),
                    child: Padding(padding: const EdgeInsets.all(16), child: CastButton(filled: true, onPressed: _castIt)),
                  ),
                ),
              ),
            ),
            Positioned(
              left: 0,
              right: 0,
              bottom: 0,
              child: IgnorePointer(
                ignoring: !_info,
                child: AnimatedSlide(
                  offset: _info ? Offset.zero : const Offset(0, 0.3),
                  duration: const Duration(milliseconds: 320),
                  curve: Curves.easeOutCubic,
                  child: AnimatedOpacity(
                    opacity: _info ? 1 : 0,
                    duration: const Duration(milliseconds: 320),
                    child: Container(
                      padding: phone ? const EdgeInsets.fromLTRB(16, 60, 16, 20) : const EdgeInsets.fromLTRB(36, 60, 36, 30),
                      decoration: const FadeBox(
                        gradient: SoftFade(
                          begin: Alignment.topCenter,
                          end: Alignment.bottomCenter,
                          colors: [Color(0x00000000), Color(0xE6000000)],
                        ),
                      ),
                      child: SafeArea(
                        top: false,
                        child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.end, children: [
                          if (!Device.isTv) _panel(c, now, t) else
                          Row(crossAxisAlignment: CrossAxisAlignment.end, children: [
                          ChannelLogo(c, size: 64),
                          const SizedBox(width: 20),
                          Expanded(
                            child: Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisSize: MainAxisSize.min, children: [
                              Text('${c.number} · ${c.name}', style: const TextStyle(fontFamily: 'Outfit', fontSize: 22, fontWeight: FontWeight.w600)),
                              const SizedBox(height: 6),
                              if (now != null) ...[
                                Text('${_clock(now.start)} \u2013 ${_clock(now.stop)}  ${now.title}',
                                    maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 16)),
                                const SizedBox(height: 8),
                                SizedBox(
                                  width: 320,
                                  child: ClipRRect(
                                    borderRadius: BorderRadius.circular(3),
                                    child: LinearProgressIndicator(
                                      value: ((t - now.start) / (now.stop - now.start)).clamp(0.0, 1.0),
                                      minHeight: 4,
                                      color: Colors.white,
                                      backgroundColor: const Color(0x33FFFFFF),
                                    ),
                                  ),
                                ),
                              ],
                              if (c.next != null && c.next!.start > t) ...[
                                const SizedBox(height: 8),
                                Text(tr('Next  {0}  {1}', [_clock(c.next!.start), c.next!.title]),
                                    maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: Pal.quiet, fontSize: 14)),
                              ],
                            ]),
                          ),
                          const SizedBox(width: 16),
                          _liveAndPause(),
                        ]),
                        ]),
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ]),
        ),
        ),
        ),
      ),
    );
  }
}

/// Where a TV remote stands over a playing channel.
enum _Spot { none, live, pause }

/// Pause, or play on from there.
class PauseButton extends StatelessWidget {
  final bool paused;
  /// The remote stands on it.
  final bool selected;
  final VoidCallback onTap;
  const PauseButton({required this.paused, required this.onTap, this.selected = false, super.key});

  @override
  Widget build(BuildContext context) => Tooltip(
        message: paused ? tr('Play') : tr('Pause'),
        child: Material(
          color: selected ? Colors.white : const Color(0x99000000),
          shape: const StadiumBorder(),
          child: InkWell(
            customBorder: const StadiumBorder(),
            canRequestFocus: false,
            onTap: onTap,
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 6),
              child: Icon(paused ? Icons.play_arrow_rounded : Icons.pause_rounded, size: 22, color: selected ? Colors.black : Colors.white),
            ),
          ),
        ),
      );
}

/// Red while the picture is live; else how far behind it is, and a press
/// goes to live.
class LiveButton extends StatelessWidget {
  final int behind;
  /// Just paused: not live any more, but not behind enough to count.
  final bool paused;
  /// The remote stands on it.
  final bool selected;
  final VoidCallback onTap;
  const LiveButton({required this.behind, required this.onTap, this.paused = false, this.selected = false, super.key});

  @override
  Widget build(BuildContext context) {
    final live = behind <= 0;
    final ink = selected ? Colors.black : Colors.white;
    return Material(
      color: selected ? Colors.white : const Color(0x99000000),
      shape: const StadiumBorder(),
      child: InkWell(
        customBorder: const StadiumBorder(),
        // The keys stay with the channels.
        canRequestFocus: false,
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
          child: Row(mainAxisSize: MainAxisSize.min, children: [
            Container(
              width: 9,
              height: 9,
              decoration: BoxDecoration(color: live && !paused ? const Color(0xFFFF3B4E) : Pal.quiet, shape: BoxShape.circle),
            ),
            const SizedBox(width: 8),
            Flexible(
              child: Text(live ? (paused ? tr('Paused') : tr('LIVE')) : tr('{0} s behind · Go to live', [behind]),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(color: ink, fontSize: 13.5, fontWeight: FontWeight.w700, letterSpacing: live && !paused ? 0.8 : 0)),
            ),
          ]),
        ),
      ),
    );
  }
}

/// Over the playing channel: the channels around it with what's on, so you
/// can look before switching (OK on a TV, or the list button).
class _MiniGuide extends StatelessWidget {
  final List<ChannelInfo> channels;
  final int cursor;
  final int playing;
  final void Function(int) onPick;
  const _MiniGuide({required this.channels, required this.cursor, required this.playing, required this.onPick});

  @override
  Widget build(BuildContext context) {
    final t = _nowSecs();
    final h = MediaQuery.sizeOf(context).height;
    const rowH = 64.0;
    final shown = ((h - 80) / rowH).floor().clamp(3, 11);
    final n = channels.length;
    final first = (cursor - shown ~/ 2).clamp(0, (n - shown).clamp(0, n));
    return Container(
      width: 420,
      decoration: const FadeBox(
        gradient: SoftFade(colors: [Color(0xF2000000), Color(0xCC000000), Color(0x00000000)], stops: [0, 0.75, 1]),
      ),
      padding: const EdgeInsets.fromLTRB(28, 40, 40, 40),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Text(tr('CHANNELS'), style: TextStyle(color: Pal.quiet, fontSize: 12, letterSpacing: 2, fontWeight: FontWeight.w600)),
        const SizedBox(height: 10),
        for (var i = first; i < (first + shown).clamp(0, n); i++)
          Semantics(container: true, button: true, selected: i == playing, child: GestureDetector(
            onTap: () => onPick(i),
            child: AnimatedContainer(
              duration: const Duration(milliseconds: 120),
              height: rowH - 6,
              margin: const EdgeInsets.only(bottom: 6),
              padding: const EdgeInsets.symmetric(horizontal: 12),
              decoration: BoxDecoration(
                color: i == cursor ? Colors.white : Colors.transparent,
                borderRadius: BorderRadius.circular(14),
              ),
              child: Row(children: [
                SizedBox(
                  width: 34,
                  child: Text('${channels[i].number}',
                      style: TextStyle(color: i == cursor ? Colors.black54 : Pal.quiet, fontWeight: FontWeight.w600)),
                ),
                ChannelLogo(channels[i], size: 36),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisAlignment: MainAxisAlignment.center, children: [
                    Text(channels[i].name + (i == playing ? '  ●' : ''),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(fontWeight: FontWeight.w600, color: i == cursor ? Colors.black : Colors.white)),
                    if (channels[i].now case final now? when now.stop > t)
                      Text(now.title,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(fontSize: 12.5, color: i == cursor ? Colors.black54 : Pal.quiet)),
                  ]),
                ),
              ]),
            ),
          )),
        const Spacer(),
        Text(tr('▲ ▼  move    OK  watch    ◀  close'), style: TextStyle(color: Pal.quiet, fontSize: 12.5)),
      ]),
    );
  }
}

/// Admin only: the IPTV provider. Returns true when saved or removed.
Future<bool?> showLiveTvSettings(BuildContext context) => showDialog<bool>(
      context: context,
      builder: (_) => const _LiveTvSettingsDialog(),
    );

class _LiveTvSettingsDialog extends StatefulWidget {
  const _LiveTvSettingsDialog();

  @override
  State<_LiveTvSettingsDialog> createState() => _LiveTvSettingsDialogState();
}

class _LiveTvSettingsDialogState extends State<_LiveTvSettingsDialog> {
  LiveTvSettingsView? _s;
  String _mode = 'xtream';
  final _m3u = TextEditingController();
  final _xmltv = TextEditingController();
  final _server = TextEditingController();
  final _user = TextEditingController();
  final _pass = TextEditingController();
  bool _busy = false;
  String? _error;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_s == null) _load();
  }

  Future<void> _load() async {
    try {
      final s = await SessionScope.of(context).liveTvSettings();
      if (!mounted) return;
      setState(() {
        _s = s;
        _mode = s.mode ?? 'xtream';
        _m3u.text = s.m3UUrl ?? '';
        _xmltv.text = s.xmltvUrl ?? '';
        _server.text = s.xtreamServer ?? '';
        _user.text = s.xtreamUser ?? '';
      });
    } catch (e) {
      if (mounted) setState(() => _error = tr('Couldn’t load the settings. {0}', [plain(e)]));
    }
  }

  @override
  void dispose() {
    for (final c in [_m3u, _xmltv, _server, _user, _pass]) {
      c.dispose();
    }
    super.dispose();
  }

  Future<void> _save() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await SessionScope.of(context).saveLiveTvSettings(
        mode: _mode,
        m3uUrl: _m3u.text,
        xmltvUrl: _xmltv.text,
        xtreamServer: _server.text,
        xtreamUser: _user.text,
        xtreamPass: _pass.text,
      );
      if (mounted) Navigator.of(context).pop(true);
    } catch (e) {
      if (mounted) {
        setState(() {
          _busy = false;
          _error = plain(e);
        });
      }
    }
  }

  Future<void> _refresh() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final s = await SessionScope.of(context).refreshLiveTv();
      if (mounted) setState(() => _s = s);
    } catch (e) {
      if (mounted) setState(() => _error = plain(e));
    }
    if (mounted) setState(() => _busy = false);
  }

  Future<void> _remove() async {
    try {
      await SessionScope.of(context).removeLiveTv();
      if (mounted) Navigator.of(context).pop(true);
    } catch (e) {
      if (mounted) setState(() => _error = plain(e));
    }
  }

  InputDecoration _dec(String label, {String? hint}) => InputDecoration(
        labelText: label,
        hintText: hint,
        filled: true,
        fillColor: Pal.glass,
        border: OutlineInputBorder(borderRadius: BorderRadius.circular(14), borderSide: BorderSide.none),
      );

  @override
  Widget build(BuildContext context) {
    final s = _s;
    return Dialog(
      backgroundColor: Pal.panel,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(28)),
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 520),
        child: SingleChildScrollView(
          padding: const EdgeInsets.all(28),
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisSize: MainAxisSize.min, children: [
            Text(tr('Live TV provider'), style: TextStyle(fontFamily: 'Outfit', fontSize: 22, fontWeight: FontWeight.w600)),
            const SizedBox(height: 6),
            Text(tr('Saved on your server. The apps never see the login.'), style: TextStyle(color: Pal.quiet, fontSize: 14)),
            const SizedBox(height: 20),
            SegmentedButton<String>(
              showSelectedIcon: false,
              style: withFocusRing(SegmentedButton.styleFrom(
                backgroundColor: Pal.glass,
                selectedBackgroundColor: Colors.white,
                selectedForegroundColor: Colors.black,
                side: BorderSide.none,
              )),
              segments: [
                ButtonSegment(value: 'xtream', label: Text(tr('Xtream login'))),
                ButtonSegment(value: 'm3u', label: Text(tr('M3U link'))),
              ],
              selected: {_mode},
              onSelectionChanged: (v) => setState(() => _mode = v.first),
            ),
            const SizedBox(height: 18),
            if (_mode == 'xtream') ...[
              TvField(controller: _server, decoration: _dec(tr('Server'), hint: 'http://line.provider.com:8080')),
              const SizedBox(height: 12),
              TvField(controller: _user, decoration: _dec(tr('Username')), autocorrect: false),
              const SizedBox(height: 12),
              TvField(
                controller: _pass,
                obscureText: true,
                decoration: _dec(s?.hasPassword == true ? tr('Password (saved, leave empty to keep it)') : tr('Password')),
              ),
            ] else ...[
              TvField(controller: _m3u, decoration: _dec(tr('Playlist link (M3U)'), hint: 'http://\u2026/playlist.m3u')),
              const SizedBox(height: 12),
              TvField(controller: _xmltv, decoration: _dec(tr('Guide link (XMLTV), optional'), hint: 'http://\u2026/epg.xml.gz')),
            ],
            if (s != null && s.configured) ...[
              const SizedBox(height: 16),
              Text(
                tr('{0} channels \u00b7 {1} guide entries'
                '{2}', [s.channelCount, s.programmeCount, s.lastRefresh != null ? tr(' \u00b7 updated {0}', [_when(s.lastRefresh!)]) : '']),
                style: const TextStyle(color: Pal.quiet, fontSize: 13),
              ),
              if (s.lastError != null) ...[
                const SizedBox(height: 6),
                Text(s.lastError!, style: const TextStyle(color: Pal.amber, fontSize: 13)),
              ],
            ],
            if (_error != null) ...[
              const SizedBox(height: 12),
              Text(_error!, style: const TextStyle(color: Pal.amber, fontSize: 13)),
            ],
            const SizedBox(height: 22),
            Wrap(spacing: 10, runSpacing: 10, crossAxisAlignment: WrapCrossAlignment.center, children: [
              FilledButton(onPressed: _busy ? null : _save, child: Text(_busy ? tr('Saving\u2026') : tr('Save and load channels'))),
              if (s != null && s.configured) ...[
                OutlinedButton(onPressed: _busy ? null : _refresh, child: Text(tr('Reload now'))),
                OutlinedButton.icon(
                  onPressed: _busy
                      ? null
                      : () async {
                          final changed = await showTvGroups(context);
                          if (changed == true && context.mounted) Navigator.of(context).pop(true);
                        },
                  icon: const Icon(Icons.folder_open_rounded, size: 18),
                  label: Text(tr('Groups')),
                ),
                TextButton(onPressed: _busy ? null : _remove, child: Text(tr('Remove'), style: TextStyle(color: Pal.amber))),
              ],
              TextButton(onPressed: () => Navigator.of(context).pop(false), child: Text(tr('Cancel'))),
            ]),
          ]),
        ),
      ),
    );
  }
}

/// Pick which countries' channels to show. Favourites always show.
Future<bool?> showCountryPicker(BuildContext context, List<TvCountryInfo> countries) => showDialog<bool>(
      context: context,
      builder: (_) => _CountryPicker(countries: countries),
    );

class _CountryPicker extends StatefulWidget {
  final List<TvCountryInfo> countries;
  const _CountryPicker({required this.countries});

  @override
  State<_CountryPicker> createState() => _CountryPickerState();
}

class _CountryPickerState extends State<_CountryPicker> {
  late final Set<String> _on = {for (final c in widget.countries) if (c.shown) c.code};
  String _filter = '';
  bool _busy = false;

  Future<void> _save() async {
    setState(() => _busy = true);
    final all = _on.length == widget.countries.length;
    try {
      await SessionScope.of(context).setTvCountries(all ? const [] : _on.toList());
      if (mounted) Navigator.of(context).pop(true);
    } catch (e) {
      if (!mounted) return;
      setState(() => _busy = false);
      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(plain(e))));
    }
  }

  @override
  Widget build(BuildContext context) {
    final list = widget.countries.where((c) => _filter.isEmpty || c.name.toLowerCase().contains(_filter.toLowerCase())).toList();
    return Dialog(
      backgroundColor: Pal.panel,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(28)),
      child: ConstrainedBox(
        constraints: BoxConstraints(maxWidth: 480, maxHeight: MediaQuery.sizeOf(context).height * 0.85),
        child: Padding(
          padding: const EdgeInsets.fromLTRB(24, 24, 24, 16),
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(tr('Countries'), style: TextStyle(fontFamily: 'Outfit', fontSize: 22, fontWeight: FontWeight.w600)),
            const SizedBox(height: 4),
            Text(tr('Only channels from these countries show. Your favourites always do.'),
                style: TextStyle(color: Pal.quiet, fontSize: 14)),
            const SizedBox(height: 14),
            if (widget.countries.length > 8)
              Padding(
                padding: const EdgeInsets.only(bottom: 10),
                child: TvField(
                  onChanged: (v) => setState(() => _filter = v),
                  decoration: InputDecoration(
                    hintText: tr('Find a country'),
                    prefixIcon: const Icon(Icons.search_rounded, color: Pal.quiet),
                    filled: true,
                    fillColor: Pal.glass,
                    isDense: true,
                    border: OutlineInputBorder(borderRadius: BorderRadius.circular(999), borderSide: BorderSide.none),
                  ),
                ),
              ),
            Row(children: [
              TextButton(onPressed: () => setState(() => _on.addAll(widget.countries.map((c) => c.code))), child: Text(tr('All'))),
              TextButton(onPressed: () => setState(_on.clear), child: Text(tr('None'))),
              const Spacer(),
              Text(tr('{0} of {1}', [_on.length, widget.countries.length]), style: const TextStyle(color: Pal.quiet, fontSize: 13)),
            ]),
            Flexible(
              child: ListView.builder(
                shrinkWrap: true,
                itemCount: list.length,
                itemBuilder: (_, i) {
                  final c = list[i];
                  final on = _on.contains(c.code);
                  return CheckboxListTile(
                    value: on,
                    onChanged: (v) => setState(() => v == true ? _on.add(c.code) : _on.remove(c.code)),
                    controlAffinity: ListTileControlAffinity.trailing,
                    shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
                    activeColor: Colors.white,
                    checkColor: Colors.black,
                    title: Text('${_flagOf(c)}${c.name}', style: const TextStyle(fontSize: 15.5)),
                    subtitle: Text(tr('{0} channels', [c.count]), style: const TextStyle(color: Pal.quiet, fontSize: 12.5)),
                  );
                },
              ),
            ),
            const SizedBox(height: 12),
            Row(mainAxisAlignment: MainAxisAlignment.end, children: [
              TextButton(onPressed: () => Navigator.of(context).pop(false), child: Text(tr('Cancel'))),
              const SizedBox(width: 8),
              FilledButton(onPressed: _busy || _on.isEmpty ? null : _save, child: Text(tr('Save'))),
            ]),
          ]),
        ),
      ),
    );
  }
}

/// Admin: every provider group, the country and PPV it was sorted as, and
/// a way to correct it or hide it for everyone.
Future<bool?> showTvGroups(BuildContext context) => showDialog<bool>(
      context: context,
      builder: (_) => const _TvGroupsDialog(),
    );

class _TvGroupsDialog extends StatefulWidget {
  const _TvGroupsDialog();

  @override
  State<_TvGroupsDialog> createState() => _TvGroupsDialogState();
}

class _TvGroupsDialogState extends State<_TvGroupsDialog> {
  TvGroupsView? _data;
  String? _error;
  String _filter = '';
  bool _changed = false;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    try {
      final d = await SessionScope.read(context).tvGroups();
      if (mounted) setState(() => _data = d);
    } catch (e) {
      if (mounted) setState(() => _error = tr('Couldn’t load the groups. {0}', [plain(e)]));
    }
  }

  String _countryName(String code) =>
      _data?.countries.where((c) => c.code == code).firstOrNull?.name ?? code;

  Future<void> _set(TvGroupInfo g, {String? country, bool? ppv, bool? hidden, bool autoCountry = false, bool autoPpv = false}) async {
    try {
      await SessionScope.read(context).setTvGroup(
        name: g.name,
        country: autoCountry ? null : (country ?? g.country),
        ppv: autoPpv ? null : (ppv ?? g.ppv),
        hidden: hidden ?? g.hidden,
      );
      _changed = true;
      await _load();
    } catch (_) {
      if (mounted) setState(() => _error = tr('Could not save that change.'));
    }
  }

  Future<void> _pickCountry(TvGroupInfo g) async {
    final d = _data;
    if (d == null) return;
    final picked = await showDialog<String>(
      context: context,
      builder: (ctx) => SimpleDialog(
        backgroundColor: const Color(0xFF1A1A20),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(24)),
        title: Text(g.name),
        children: [
          SimpleDialogOption(
            onPressed: () => Navigator.pop(ctx, ''),
            child: Text(tr('Automatic ({0})', [_countryName(g.detectedCountry)])),
          ),
          for (final c in d.countries)
            SimpleDialogOption(onPressed: () => Navigator.pop(ctx, c.code), child: Text(c.name)),
        ],
      ),
    );
    if (picked == null) return;
    await _set(g, country: picked, autoCountry: picked.isEmpty);
  }

  @override
  Widget build(BuildContext context) {
    final d = _data;
    final groups = d == null
        ? const <TvGroupInfo>[]
        : d.groups
            .where((g) =>
                _filter.isEmpty ||
                g.name.toLowerCase().contains(_filter.toLowerCase()) ||
                _countryName(g.country ?? g.detectedCountry).toLowerCase().contains(_filter.toLowerCase()))
            .toList();
    return Dialog(
      backgroundColor: Pal.panel,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(28)),
      child: ConstrainedBox(
        constraints: BoxConstraints(maxWidth: 640, maxHeight: MediaQuery.sizeOf(context).height * 0.88),
        child: Padding(
          padding: const EdgeInsets.fromLTRB(24, 24, 24, 16),
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(tr('Channel groups'), style: TextStyle(fontFamily: 'Outfit', fontSize: 22, fontWeight: FontWeight.w600)),
            const SizedBox(height: 4),
            Text(tr('Fix a group sorted under the wrong country, mark it as PPV, or hide it for everyone.'),
                style: TextStyle(color: Pal.quiet, fontSize: 14)),
            const SizedBox(height: 12),
            TvField(
              onChanged: (v) => setState(() => _filter = v),
              decoration: InputDecoration(
                hintText: tr('Find a group or country'),
                prefixIcon: const Icon(Icons.search_rounded, color: Pal.quiet),
                filled: true,
                fillColor: Pal.glass,
                isDense: true,
                border: OutlineInputBorder(borderRadius: BorderRadius.circular(999), borderSide: BorderSide.none),
              ),
            ),
            if (_error != null) ...[
              const SizedBox(height: 8),
              Text(_error!, style: const TextStyle(color: Pal.amber, fontSize: 13)),
            ],
            const SizedBox(height: 8),
            Flexible(
              child: d == null
                  ? const Padding(padding: EdgeInsets.all(32), child: Center(child: CircularProgressIndicator()))
                  : ListView.separated(
                      shrinkWrap: true,
                      itemCount: groups.length,
                      separatorBuilder: (_, _) => const SizedBox(height: 6),
                      itemBuilder: (_, i) => _row(groups[i]),
                    ),
            ),
            const SizedBox(height: 10),
            Align(
              alignment: Alignment.centerRight,
              child: FilledButton(onPressed: () => Navigator.of(context).pop(_changed), child: Text(tr('Done'))),
            ),
          ]),
        ),
      ),
    );
  }

  Widget _row(TvGroupInfo g) {
    final country = g.country ?? g.detectedCountry;
    final ppv = g.ppv ?? g.detectedPpv;
    return Opacity(
      opacity: g.hidden ? 0.5 : 1,
      child: Container(
        padding: const EdgeInsets.fromLTRB(14, 10, 8, 10),
        decoration: BoxDecoration(color: Pal.glass, borderRadius: BorderRadius.circular(18)),
        child: Row(children: [
          Expanded(
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Text('${g.name}  \u00b7  ${g.count}', style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 15)),
              const SizedBox(height: 2),
              Text(g.samples.join(', '),
                  maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: Pal.quiet, fontSize: 12.5)),
            ]),
          ),
          const SizedBox(width: 8),
          ActionChip(
            label: Text(_countryName(country) + (g.country == null ? '' : ' \u270e')),
            onPressed: () => _pickCountry(g),
            shape: const StadiumBorder(),
          ),
          const SizedBox(width: 4),
          FilterChip(
            label: const Text('PPV'),
            selected: ppv,
            onSelected: (v) => _set(g, ppv: v, autoPpv: v == g.detectedPpv),
            shape: const StadiumBorder(),
          ),
          IconButton(
            tooltip: g.hidden ? tr('Show for everyone') : tr('Hide for everyone'),
            icon: Icon(g.hidden ? Icons.visibility_off_rounded : Icons.visibility_rounded),
            onPressed: () => _set(g, hidden: !g.hidden),
          ),
        ]),
      ),
    );
  }
}
