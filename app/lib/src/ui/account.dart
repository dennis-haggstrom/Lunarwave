import 'dart:async' show unawaited;
import 'dart:io' show Platform;

import '../plain.dart';
import 'widgets.dart';
import '../languages.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../rust/api/palantiri.dart';
import '../session.dart';
import '../sub_look.dart';
import '../tv_home.dart';
import '../together.dart';
import 'home_rows_page.dart';
import 'player.dart';
import '../self_update.dart';
import '../updates.dart';
import 'profiles.dart';
import 'avatar.dart';
import 'debugging_page.dart';
import 'remote_page.dart';
import 'safety.dart';
import 'server_page.dart';
import 'year_page.dart';
import '../mine.dart';
import 'sub_look_dialog.dart';
import 'screen_scale.dart';
import 'theme.dart';
import '../device.dart';
import '../words.dart';

/// The groups of the settings page, in the order they are shown.
enum SettingsGroup { you, playback, look, devices, security, server, help }

extension SettingsWords on SettingsGroup {
  IconData get icon => switch (this) {
        SettingsGroup.you => Icons.person_rounded,
        SettingsGroup.playback => Icons.play_circle_rounded,
        SettingsGroup.look => Icons.auto_awesome_rounded,
        SettingsGroup.devices => Icons.connected_tv_rounded,
        SettingsGroup.security => Icons.lock_rounded,
        SettingsGroup.server => Icons.dns_rounded,
        SettingsGroup.help => Icons.help_rounded,
      };

  String get title => switch (this) {
        SettingsGroup.you => tr('Your profile'),
        SettingsGroup.playback => tr('Playback'),
        SettingsGroup.look => tr('Look and feel'),
        SettingsGroup.devices => tr('TV and other devices'),
        SettingsGroup.security => tr('Sign-in and security'),
        SettingsGroup.server => tr('Your server'),
        SettingsGroup.help => tr('Help and updates'),
      };

  String get hint => switch (this) {
        SettingsGroup.you => tr('Picture, language, who’s watching'),
        SettingsGroup.playback => tr('Quality, sound, subtitles, next episode'),
        SettingsGroup.look => tr('Your Home page, posters, small effects'),
        SettingsGroup.devices => tr('Sign in a TV, watch together'),
        SettingsGroup.security => tr('Password, PIN, signed-in devices'),
        SettingsGroup.server => tr('How it is doing, and who can use it'),
        SettingsGroup.help => tr('Report a problem, newest version'),
      };
}

/// Settings. Wide windows and TVs show the groups at the left and what is in
/// the chosen one beside them; phones show the groups first and open one at
/// a time.
class SettingsPage extends StatefulWidget {
  final SettingsGroup at;
  const SettingsPage({this.at = SettingsGroup.you, super.key});

  static Future<void> open(BuildContext context) => Navigator.of(context).push(PageRouteBuilder(
        transitionDuration: const Duration(milliseconds: 280),
        pageBuilder: (_, _, _) => const SettingsPage(),
        transitionsBuilder: (_, a, _, child) => FadeTransition(
          opacity: a,
          child: SlideTransition(
            position: Tween(begin: const Offset(0, 0.03), end: Offset.zero)
                .animate(CurvedAnimation(parent: a, curve: Curves.easeOutCubic)),
            child: child,
          ),
        ),
      ));

  @override
  State<SettingsPage> createState() => _SettingsPageState();
}

class _SettingsPageState extends State<SettingsPage> {
  late var _at = widget.at;
  final _menu = {for (final g in SettingsGroup.values) g: FocusNode(debugLabel: g.name)};
  final _pane = FocusNode(debugLabel: 'settings', canRequestFocus: false, skipTraversal: true);

  @override
  void dispose() {
    for (final n in _menu.values) {
      n.dispose();
    }
    _pane.dispose();
    super.dispose();
  }

  void _into() => _pane.traversalDescendants.firstOrNull?.requestFocus();

  /// The remote's right goes to the top of the group, and left comes back to
  /// the group it belongs to, not to the one that happens to be level with it.
  KeyEventResult _menuKey(FocusNode _, KeyEvent e) {
    if (e is! KeyDownEvent || e.logicalKey != LogicalKeyboardKey.arrowRight) return KeyEventResult.ignored;
    _into();
    return KeyEventResult.handled;
  }

  KeyEventResult _paneKey(FocusNode _, KeyEvent e) {
    if (e is! KeyDownEvent || e.logicalKey != LogicalKeyboardKey.arrowLeft) return KeyEventResult.ignored;
    _menu[_at]!.requestFocus();
    return KeyEventResult.handled;
  }

  Future<void> _signOut() async {
    final s = SessionScope.read(context);
    if (!s.looking) {
      final yes = await showDialog<bool>(
        context: context,
        builder: (ctx) => AlertDialog(
          title: Text(tr('Sign out of this device?')),
          content: Text(tr('Your other devices stay signed in.')),
          actions: [
            TextButton(autofocus: true, onPressed: () => Navigator.pop(ctx, false), child: Text(tr('Cancel'))),
            FilledButton(onPressed: () => Navigator.pop(ctx, true), child: Text(tr('Sign out'))),
          ],
        ),
      );
      if (yes != true || !mounted) return;
    }
    Navigator.of(context).popUntil((r) => r.isFirst);
    await s.signOut();
  }

  @override
  Widget build(BuildContext context) {
    final s = SessionScope.of(context);
    final keeper = s.user?.isAdmin ?? false;
    final groups = [for (final g in SettingsGroup.values) if (g != SettingsGroup.server || keeper) g];
    final width = MediaQuery.sizeOf(context).width;
    final wide = Device.isTv || width >= 760 * context.textGrowth;
    final out = _MenuItem(
      icon: s.looking ? Icons.visibility_off_rounded : Icons.logout_rounded,
      title: s.looking ? tr('Stop the preview') : tr('Sign out'),
      hint: wide ? null : (s.looking ? tr('Back to your own profile.') : tr('Of this device only.')),
      onTap: _signOut,
    );

    if (!wide) {
      return Scaffold(
        backgroundColor: Pal.black,
        body: SafeArea(
          child: ListView(padding: const EdgeInsets.fromLTRB(16, 10, 16, 32), children: [
            _Head(title: tr('Settings')),
            const SizedBox(height: 14),
            const _Who(big: true),
            const SizedBox(height: 22),
            _Box(children: [
              for (final g in groups)
                _MenuItem(
                  icon: g.icon,
                  title: g.title,
                  hint: g.hint,
                  onTap: () => Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => _GroupPage(g))),
                ),
            ]),
            const SizedBox(height: 14),
            _Box(children: [out]),
          ]),
        ),
      );
    }

    final tv = Device.isTv;
    return Scaffold(
      backgroundColor: Pal.black,
      body: SafeArea(
        child: Center(
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 1180),
            child: Row(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
              SizedBox(
                width: tv ? 316 : (width < 1000 ? 290 : 350),
                child: SingleChildScrollView(
                  padding: EdgeInsets.fromLTRB(tv ? 48 : 24, tv ? 22 : 24, 8, 24),
                  child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
                    _Head(title: tr('Settings')),
                    SizedBox(height: tv ? 8 : 18),
                    const _Who(),
                    SizedBox(height: tv ? 8 : 18),
                    for (final g in groups)
                      _MenuItem(
                        icon: g.icon,
                        title: g.title,
                        on: g == _at,
                        node: _menu[g],
                        autofocus: g == _at,
                        onKey: _menuKey,
                        // With a remote the group shows as soon as you are on it.
                        onFocus: tv ? () => setState(() => _at = g) : null,
                        onTap: () {
                          setState(() => _at = g);
                          if (tv) _into();
                        },
                      ),
                    SizedBox(height: tv ? 4 : 14),
                    out,
                  ]),
                ),
              ),
              Expanded(
                child: Focus(
                  focusNode: _pane,
                  canRequestFocus: false,
                  skipTraversal: true,
                  onKeyEvent: _paneKey,
                  child: AnimatedSwitcher(
                    duration: const Duration(milliseconds: 220),
                    // Only the new one is there: the remote must never land
                    // on a group that is fading away.
                    layoutBuilder: (now, _) => now ?? const SizedBox.shrink(),
                    transitionBuilder: (child, a) => FadeTransition(opacity: a, child: child),
                    child: SingleChildScrollView(
                      key: ValueKey(_at),
                      padding: EdgeInsets.fromLTRB(tv ? 20 : 28, tv ? 30 : 34, tv ? 48 : 28, 32),
                      child: Align(
                        alignment: Alignment.topLeft,
                        child: ConstrainedBox(constraints: const BoxConstraints(maxWidth: 760), child: _Group(_at, title: true)),
                      ),
                    ),
                  ),
                ),
              ),
            ]),
          ),
        ),
      ),
    );
  }
}

/// One group on a page of its own (phones).
class _GroupPage extends StatelessWidget {
  final SettingsGroup group;
  const _GroupPage(this.group);

  @override
  Widget build(BuildContext context) => Scaffold(
        backgroundColor: Pal.black,
        body: SafeArea(
          child: ListView(padding: const EdgeInsets.fromLTRB(16, 10, 16, 32), children: [
            _Head(title: group.title),
            const SizedBox(height: 18),
            _Group(group),
          ]),
        ),
      );
}

/// Back, and what this page is.
class _Head extends StatelessWidget {
  final String title;
  const _Head({required this.title});

  @override
  Widget build(BuildContext context) => Row(children: [
        IconButton(tooltip: tr('Back'), onPressed: () => Navigator.of(context).pop(), icon: const Icon(Icons.arrow_back_rounded)),
        const SizedBox(width: 6),
        Expanded(
          child: Text(title,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: const TextStyle(fontFamily: 'Outfit', fontSize: 26, fontWeight: FontWeight.w600, letterSpacing: -0.4)),
        ),
      ]);
}

/// Your picture and name.
class _Who extends StatelessWidget {
  final bool big;
  const _Who({this.big = false});

  @override
  Widget build(BuildContext context) {
    final u = SessionScope.of(context).user;
    final size = big ? 64.0 : 44.0;
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
      child: Row(children: [
        ListenableBuilder(
          listenable: Mine.instance,
          builder: (context, _) => Mine.instance.avatar == null
              ? _Avatar(name: u?.name ?? '?', size: size)
              : Avatar(name: u?.name ?? '?', avatar: Mine.instance.avatar, size: size),
        ),
        SizedBox(width: big ? 18 : 14),
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(u?.name ?? '',
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(fontFamily: 'Outfit', fontSize: big ? 24 : 17, fontWeight: FontWeight.w600, letterSpacing: -0.3)),
            const SizedBox(height: 2),
            Text(u?.isAdmin ?? false ? tr('Admin of this server') : tr('Family'),
                maxLines: 1, overflow: TextOverflow.ellipsis, style: TextStyle(color: Pal.quiet, fontSize: big ? 14.5 : 12.5)),
          ]),
        ),
      ]),
    );
  }
}

class _Avatar extends StatelessWidget {
  final String name;
  final double size;
  const _Avatar({required this.name, this.size = 44});

  @override
  Widget build(BuildContext context) => Container(
        width: size,
        height: size,
        alignment: Alignment.center,
        decoration: const BoxDecoration(
          shape: BoxShape.circle,
          gradient: LinearGradient(
            begin: Alignment.topLeft,
            end: Alignment.bottomRight,
            colors: [Color(0xFF4A4A54), Color(0xFF1B1B21)],
          ),
        ),
        child: Text(
          name.isEmpty ? '?' : name.characters.first.toUpperCase(),
          style: TextStyle(fontSize: size * 0.42, fontWeight: FontWeight.w600, color: Colors.white),
        ),
      );
}

/// Everything in one group. Most of it is about this device only.
class _Group extends StatefulWidget {
  final SettingsGroup group;
  final bool title;
  const _Group(this.group, {this.title = false});

  @override
  State<_Group> createState() => _GroupState();
}

class _GroupState extends State<_Group> {
  Future<void> _joinParty() async {
    final s = SessionScope.of(context);
    final c = TextEditingController();
    final code = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(tr('Join a watch party')),
        content: TvField(
          controller: c,
          autofocus: true,
          keyboardType: TextInputType.number,
          decoration: InputDecoration(labelText: tr('The 4-digit code')),
          onSubmitted: (v) => Navigator.pop(ctx, v),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx), child: Text(tr('Cancel'))),
          FilledButton(onPressed: () => Navigator.pop(ctx, c.text), child: Text(tr('Join'))),
        ],
      ),
    );
    if (code == null || code.trim().isEmpty || !mounted) return;
    try {
      final st = await Party.join(s, code);
      final item = st.mediaKind == MediaKind.episode
          ? Playable.episode((await s.episode(st.id)).episode)
          : Playable.film(await s.film(st.id));
      if (!mounted) return;
      await Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => PlayerPage(item: item, resume: false, startAt: st.pos)));
    } catch (e) {
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(e is PartyGone ? tr('No watch party has that code.') : tr('Couldn’t join. {0}', [plain(e)]))));
    }
  }

  static Map<String, (String, String)> get _qualities => {
    'auto': (tr('Automatic'), tr('The film as it is when this device can play it, otherwise converted to suit it.')),
    'original': (tr('Original'), tr('Always the film as it is (some devices stutter).')),
    '1080': ('1080p', tr('Converted to 1080p (Full HD).')),
    '720': ('720p', tr('Converted to 720p: smoother on slow devices and Wi-Fi.')),
    '480': ('480p', tr('Converted to 480p: for poor connections away from home.')),
  };
  static Map<String, (String, String)> get _langs => {
    'auto': (tr('The film\'s own'), tr('Plays the language the film was made in.')),
    'en': (tr('English'), tr('English audio whenever the file has it.')),
    'sv': (tr('Swedish'), tr('Swedish audio whenever the file has it (mostly children\'s films).')),
  };
  static Map<String, (String, String)> get _sounds => {
    'auto': (tr('Automatic'), tr('Surround when this device has surround speakers, else stereo.')),
    'surround': (tr('Surround'), tr('The 5.1 or 7.1 track whenever there is one.')),
    'stereo': (tr('Stereo'), tr('The stereo track (best for headphones and TV speakers).')),
  };

  void _go(Widget page) => Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => page));

  void _ask(Widget dialog) => showDialog<void>(context: context, builder: (_) => dialog);

  List<Widget> _rows(Session s) {
    final u = s.user;
    final keeper = u?.isAdmin ?? false;
    switch (widget.group) {
      case SettingsGroup.you:
        return [
          _Row(
            icon: Icons.face_rounded,
            title: tr('Your picture'),
            text: tr('Shown on Who’s watching and here.'),
            onTap: () async {
              final v = await pickAvatar(context, u?.name ?? '', Mine.instance.avatar);
              if (v == null || !mounted) return;
              await orSay(context, () => Mine.instance.setAvatar(s, v));
            },
          ),
          _Row(
            icon: Icons.translate_rounded,
            title: tr('Language'),
            text: tr('For you, on all your devices.'),
            value: appLanguages[language.value],
            onTap: () async {
              final l = await _pickOne(context, tr('Language'), {for (final e in appLanguages.entries) e.key: (e.value, '')}, language.value);
              if (l == null || !mounted) return;
              await orSay(context, () => s.setLanguage(l));
            },
          ),
          if (!s.looking)
            _Row(
              icon: Icons.people_alt_rounded,
              title: tr("Who's watching?"),
              text: s.profiles.length > 1
                  ? tr('Switch to another person on this device ({0} here).', [s.profiles.length])
                  : tr('Add the people who use this device and switch between them.'),
              onTap: () => WhoIsWatching.open(context),
            ),
          _Row(
            icon: Icons.auto_graph_rounded,
            title: tr('Your {0} in Lunarwave', [DateTime.now().year]),
            text: tr('Hours watched, your top films and shows, and more.'),
            onTap: () => _go(const YearPage()),
          ),
        ];
      case SettingsGroup.playback:
        final q = _qualities[s.quality] ?? _qualities['auto']!;
        final a = _sounds[s.audioChoice] ?? _sounds['auto']!;
        final l = _langs[s.audioLang] ?? _langs['auto']!;
        return [
          _Row(
            icon: Icons.high_quality_rounded,
            title: tr('Picture quality'),
            text: q.$2,
            value: q.$1,
            onTap: () async {
              final v = await _pickOne(context, tr('Picture quality'), _qualities, s.quality);
              if (v != null) setState(() => s.quality = v);
            },
          ),
          _Row(
            icon: Icons.surround_sound_rounded,
            title: tr('Sound'),
            text: a.$2,
            value: a.$1,
            onTap: () async {
              final v = await _pickOne(context, tr('Sound'), _sounds, s.audioChoice);
              if (v != null) setState(() => s.audioChoice = v);
            },
          ),
          _Row(
            icon: Icons.record_voice_over_rounded,
            title: tr('Audio language'),
            text: l.$2,
            value: l.$1,
            onTap: () async {
              final v = await _pickOne(context, tr('Audio language'), _langs, s.audioLang);
              if (v != null) setState(() => s.audioLang = v);
            },
          ),
          _Row(
            icon: Icons.subtitles_rounded,
            title: tr('Subtitles'),
            text: (u?.subLang ?? '').isEmpty
                ? tr('Off unless you turn them on in the player.')
                : tr('{0} subtitles start on whenever there are some.', [subLangName(u?.subLang)]),
            value: subLangName(u?.subLang),
            onTap: () async {
              final v = await pickSubLang(context, u?.subLang, tr('Your subtitles'));
              if (v == null || !mounted) return;
              await orSay(context, () => s.setMySubLang(v));
            },
          ),
          ValueListenableBuilder(
            valueListenable: subLook,
            builder: (_, look, _) => _Row(
              icon: Icons.format_size_rounded,
              title: tr('How subtitles look'),
              text: tr('Size, colour and what is behind the letters.'),
              value: subLookName(look),
              onTap: () => showSubLook(context, s),
            ),
          ),
          _Row(
            icon: Icons.volume_down_rounded,
            title: tr('Night mode'),
            text: tr('Quieter bangs and clearer voices, for late evenings.'),
            on: s.nightMode,
            onTap: () => setState(() => s.nightMode = !s.nightMode),
          ),
          _Row(
            icon: Icons.skip_next_rounded,
            title: tr('Play the next episode by itself'),
            text: s.autoplayNext ? tr('Starts 15 seconds into the credits unless you stop it.') : tr('The next episode card waits until you press it.'),
            on: s.autoplayNext,
            onTap: () => setState(() => s.autoplayNext = !s.autoplayNext),
          ),
          if (s.autoplayNext)
            _Row(
              icon: Icons.bedtime_rounded,
              title: tr('Ask if you are still watching'),
              text: tr('After three episodes in a row without a touch, so you don’t lose your place if you fall asleep.'),
              on: s.stillWatching,
              onTap: () => setState(() => s.stillWatching = !s.stillWatching),
            ),
        ];
      case SettingsGroup.look:
        return [
          _Row(
            icon: Icons.view_agenda_rounded,
            title: tr('Your Home page'),
            text: tr('Which rows it has, and in what order.'),
            onTap: () => _go(const HomeRowsPage()),
          ),
          if (Device.isTv)
            _Row(
              icon: Icons.tv_rounded,
              title: tr("On the TV's home screen"),
              text: tr('Continue watching and next episodes show there too, before you open Lunarwave. They are those of whoever used the app last.'),
              on: s.tvHome,
              onTap: () {
                setState(() => s.tvHome = !s.tvHome);
                if (s.tvHome) {
                  s.home().then((h) => TvHome.show(s, h)).catchError((_) {});
                } else {
                  TvHome.clear();
                }
              },
            ),
          _Row(
            icon: Icons.ac_unit_rounded,
            title: tr('Seasonal touches'),
            text: tr('Snow in December and other small surprises through the year.'),
            on: s.seasonal,
            onTap: () => setState(() => s.seasonal = !s.seasonal),
          ),
          if (!Device.isTv && context.narrow)
            _Row(
              icon: Icons.photo_size_select_large_rounded,
              title: tr('Big posters'),
              text: tr('Two posters beside each other in Films and Shows, not three.'),
              on: s.bigPosters,
              onTap: () => setState(() => s.bigPosters = !s.bigPosters),
            ),
          if (!Device.isTv)
            _Row(
              icon: Icons.movie_filter_rounded,
              title: tr('Moving picture on Home'),
              text: tr('The big film on Home plays a short silent clip.{0}', [Device.isPhone ? tr(' Uses a few MB per film.') : '']),
              on: s.movingHome,
              onTap: () => setState(() => s.movingHome = !s.movingHome),
            ),
          if (Device.isTv)
            _Row(
              icon: Icons.volume_up_rounded,
              title: tr('Click sound'),
              text: tr('A soft click when you move around with the remote.'),
              on: s.clicks,
              onTap: () => setState(() => s.clicks = !s.clicks),
            )
          else if (Device.isPhone)
            _Row(
              icon: Icons.vibration_rounded,
              title: tr('Vibration'),
              text: tr('A light tap when you press posters and buttons.'),
              on: s.haptics,
              onTap: () => setState(() => s.haptics = !s.haptics),
            ),
        ];
      case SettingsGroup.devices:
        return [
          _Row(
            icon: Icons.tv_rounded,
            title: tr('Sign in a TV'),
            text: tr('Type the code the TV shows, and it signs in as you.'),
            onTap: () => _ask(const _ApproveCodeDialog()),
          ),
          if (!Device.isTv)
            _Row(
              icon: Icons.settings_remote_rounded,
              title: tr('Use as a remote'),
              text: tr('Pause, jump and change subtitles on a TV or computer that is playing.'),
              onTap: () => _go(const RemotePage()),
            ),
          _Row(
            icon: Icons.groups_rounded,
            title: tr('Join a watch party'),
            text: tr('Type the code someone got from Watch together in their player. You watch the same thing, in step.'),
            onTap: _joinParty,
          ),
        ];
      case SettingsGroup.security:
        return [
          _Row(
            icon: Icons.key_rounded,
            title: tr('Change your password'),
            text: tr('Your other devices are signed out afterwards.'),
            onTap: () => _ask(const _PasswordDialog()),
          ),
          if (keeper)
            _Row(
              icon: Icons.verified_user_rounded,
              title: tr('Two-step sign-in'),
              text: tr('A new sign-in also needs a code from your phone.'),
              onTap: () => _go(const TwoStepPage()),
            ),
          _Row(
            icon: Icons.pin_rounded,
            title: tr('PIN'),
            text: tr('Asked before anyone switches to you on a shared device, like the TV.'),
            onTap: () => _ask(const _SetPinDialog()),
          ),
          _Row(
            icon: Icons.devices_rounded,
            title: tr('Signed-in devices'),
            text: tr('See where you are signed in, and sign out what you no longer use.'),
            onTap: () => _go(const DevicesPage()),
          ),
        ];
      case SettingsGroup.server:
        return [
          if (!Device.isTv)
            _Row(
              icon: Icons.monitor_heart_rounded,
              title: tr('Status and upkeep'),
              text: tr('See how it is doing, update it, and look after conversions, subtitles and disk space.'),
              onTap: () => _go(const ServerPage()),
            ),
          _Row(
            icon: Icons.group_rounded,
            title: tr('People'),
            text: tr('Add your family, reset a password, choose who is Admin.'),
            onTap: () => _go(const PeoplePage()),
          ),
        ];
      case SettingsGroup.help:
        return [
          _Row(
            icon: Icons.bug_report_rounded,
            title: tr('Report a problem'),
            text: tr('Something wrong? Describe it, add pictures, and see when it is fixed.'),
            onTap: () => _go(const DebuggingPage()),
          ),
          if (updatesSupported) ...[
            _Row(
              icon: Icons.autorenew_rounded,
              title: tr('Update by itself'),
              text: SelfUpdate.explained,
              on: s.updatesItself,
              onTap: () {
                setState(() => s.updatesItself = !s.updatesItself);
                unawaited(s.updatesItself ? SelfUpdate.lookQuietly(s) : SelfUpdate.cancel());
              },
            ),
            ValueListenableBuilder(
              valueListenable: SelfUpdate.ready,
              builder: (context, ready, _) => _Row(
                icon: Icons.system_update_rounded,
                title: tr('Update the app'),
                text: ready == null
                    ? tr('This is version {0}. Newer versions come from your server.', [appBuild])
                    : Platform.isWindows
                        ? tr('This is version {0}. Version {1} installs when you close the app.', [appBuild, ready.build])
                        : tr('This is version {0}. Version {1} installs a few minutes after you leave the app.', [appBuild, ready.build]),
                onTap: () => checkNow(context, s),
              ),
            ),
          ],
        ];
    }
  }

  @override
  Widget build(BuildContext context) {
    final s = SessionScope.of(context);
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      if (widget.title) ...[
        Padding(
          padding: const EdgeInsets.only(left: 6),
          child: Text(widget.group.title,
              style: const TextStyle(fontFamily: 'Outfit', fontSize: 24, fontWeight: FontWeight.w600, letterSpacing: -0.4)),
        ),
        const SizedBox(height: 14),
      ],
      _Box(children: _rows(s)),
      if (widget.group == SettingsGroup.help) ...[
        const SizedBox(height: 16),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 18),
          child: Text(s.serverUrl, style: const TextStyle(color: Pal.faint, fontSize: 13)),
        ),
      ],
    ]);
  }
}

/// Rows that belong together, on one rounded surface.
class _Box extends StatelessWidget {
  final List<Widget> children;
  const _Box({required this.children});

  @override
  Widget build(BuildContext context) => DecoratedBox(
        decoration: BoxDecoration(color: Pal.panel, borderRadius: BorderRadius.circular(Pal.radius)),
        child: Padding(
          padding: const EdgeInsets.all(6),
          child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: children),
        ),
      );
}

/// Something to press that lights up when the mouse or the remote is on it.
class _Press extends StatefulWidget {
  final Widget child;
  final VoidCallback onTap;
  final bool on;
  final bool autofocus;
  final FocusNode? node;
  final FocusOnKeyEventCallback? onKey;
  final VoidCallback? onFocus;
  const _Press({required this.child, required this.onTap, this.on = false, this.autofocus = false, this.node, this.onKey, this.onFocus});

  @override
  State<_Press> createState() => _PressState();
}

class _PressState extends State<_Press> {
  bool _focused = false;

  @override
  Widget build(BuildContext context) => Focus(
        canRequestFocus: false,
        skipTraversal: true,
        onKeyEvent: widget.onKey,
        child: AnimatedContainer(
          duration: const Duration(milliseconds: 160),
          decoration: BoxDecoration(
            color: widget.on ? const Color(0x1FFFFFFF) : Colors.transparent,
            borderRadius: BorderRadius.circular(Pal.radius - 6),
          ),
          // Over the content, so the ring takes no room.
          foregroundDecoration: BoxDecoration(
            border: Border.all(color: Device.isTv && _focused ? Colors.white : Colors.transparent, width: 2.5),
            borderRadius: BorderRadius.circular(Pal.radius - 6),
          ),
          child: Material(
            type: MaterialType.transparency,
            child: InkWell(
              onTap: widget.onTap,
              autofocus: widget.autofocus,
              focusNode: widget.node,
              focusColor: Pal.glass,
              borderRadius: BorderRadius.circular(Pal.radius - 6),
              onFocusChange: (f) {
                setState(() => _focused = f);
                if (!f) return;
                widget.onFocus?.call();
                if (Device.isTv) Scrollable.ensureVisible(context, alignment: .5, duration: const Duration(milliseconds: 200));
              },
              child: widget.child,
            ),
          ),
        ),
      );
}

/// A group in the menu.
class _MenuItem extends StatelessWidget {
  final IconData icon;
  final String title;
  /// Phones: what is in there.
  final String? hint;
  final bool on;
  final bool autofocus;
  final FocusNode? node;
  final FocusOnKeyEventCallback? onKey;
  final VoidCallback? onFocus;
  final VoidCallback onTap;
  const _MenuItem({required this.icon, required this.title, required this.onTap, this.hint, this.on = false, this.autofocus = false, this.node, this.onKey, this.onFocus});

  @override
  Widget build(BuildContext context) => _Press(
        onTap: onTap,
        on: on,
        autofocus: autofocus,
        node: node,
        onKey: onKey,
        onFocus: onFocus,
        child: Padding(
          padding: EdgeInsets.symmetric(horizontal: hint == null ? 14 : 12, vertical: hint == null ? (Device.isTv ? 10 : 13) : 12),
          child: Row(children: [
            if (hint == null) Icon(icon, size: 22, color: on ? Colors.white : Pal.quiet) else _IconSpot(icon),
            const SizedBox(width: 14),
            Expanded(
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                Text(title,
                    maxLines: hint == null ? 1 : 2,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(fontSize: hint == null ? 15 : 16, fontWeight: FontWeight.w600, color: on || hint != null ? Pal.text : Pal.soft)),
                if (hint != null) ...[
                  const SizedBox(height: 2),
                  Text(hint!, style: const TextStyle(color: Pal.quiet, fontSize: 13.5)),
                ],
              ]),
            ),
            if (hint != null) const Icon(Icons.chevron_right_rounded, color: Pal.quiet),
          ]),
        ),
      );
}

class _IconSpot extends StatelessWidget {
  final IconData icon;
  const _IconSpot(this.icon);

  @override
  Widget build(BuildContext context) => Container(
        width: 40,
        height: 40,
        decoration: BoxDecoration(color: Pal.glassHigh, borderRadius: BorderRadius.circular(13)),
        child: Icon(icon, color: Colors.white, size: 21),
      );
}

/// One setting: what it is, what it does, and at the right what it is set to
/// ([value]), a switch ([on]), or an arrow.
class _Row extends StatelessWidget {
  final IconData icon;
  final String title;
  final String text;
  final String? value;
  final bool? on;
  final VoidCallback onTap;
  const _Row({required this.icon, required this.title, required this.text, required this.onTap, this.value, this.on});

  @override
  Widget build(BuildContext context) {
    // Phones have no room for both: there what it is set to is the text, and
    // the choices explain themselves when you open them.
    final narrow = value != null && MediaQuery.sizeOf(context).width < 600;
    return MergeSemantics(
        child: Semantics(
          toggled: on,
          child: _Press(
            onTap: onTap,
            child: Padding(
              padding: EdgeInsets.symmetric(horizontal: 12, vertical: Device.isTv ? 9 : 12),
              child: Row(children: [
                _IconSpot(icon),
                const SizedBox(width: 14),
                Expanded(
                  child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                    Text(title, style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w600)),
                    const SizedBox(height: 2),
                    Text(narrow ? value! : text, style: const TextStyle(color: Pal.quiet, fontSize: 13.5, height: 1.35)),
                  ]),
                ),
                const SizedBox(width: 12),
                if (on != null)
                  // The whole row is the button.
                  ExcludeSemantics(child: ExcludeFocus(child: IgnorePointer(child: Toggle(on: on!))))
                else ...[
                  if (value != null && !narrow)
                    ConstrainedBox(
                      constraints: const BoxConstraints(maxWidth: 130),
                      child: Text(value!, textAlign: TextAlign.end, style: const TextStyle(color: Pal.soft, fontSize: 14, fontWeight: FontWeight.w600)),
                    ),
                  const Icon(Icons.chevron_right_rounded, color: Pal.quiet),
                ],
              ]),
            ),
          ),
        ),
      );
  }
}

/// A switch in the logo's colours.
class Toggle extends StatelessWidget {
  final bool on;
  const Toggle({required this.on, super.key});

  @override
  Widget build(BuildContext context) => AnimatedContainer(
        duration: const Duration(milliseconds: 220),
        curve: Curves.easeOutCubic,
        width: 50,
        height: 30,
        padding: const EdgeInsets.all(4),
        alignment: on ? Alignment.centerRight : Alignment.centerLeft,
        decoration: BoxDecoration(color: on ? Pal.blue : Pal.glassHigh, borderRadius: BorderRadius.circular(15)),
        child: Container(width: 22, height: 22, decoration: const BoxDecoration(color: Colors.white, shape: BoxShape.circle)),
      );
}

class _DialogShell extends StatelessWidget {
  final String title;
  final String? text;
  final List<Widget> children;
  const _DialogShell({required this.title, this.text, required this.children});

  @override
  Widget build(BuildContext context) => Dialog(
        backgroundColor: const Color(0xFF141418),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(28)),
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 460),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(26, 26, 26, 20),
            child: SingleChildScrollView(
              child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, mainAxisSize: MainAxisSize.min, children: [
                Text(title, style: const TextStyle(fontFamily: 'Outfit', fontSize: 22, fontWeight: FontWeight.w600)),
                if (text != null) ...[
                  const SizedBox(height: 6),
                  Text(text!, style: const TextStyle(color: Pal.quiet, fontSize: 14)),
                ],
                const SizedBox(height: 18),
                ...children,
              ]),
            ),
          ),
        ),
      );
}

/// Turns "k7qm3x" into "K7Q-M3X" while typing.
class _CodeFormatter extends TextInputFormatter {
  @override
  TextEditingValue formatEditUpdate(TextEditingValue oldValue, TextEditingValue newValue) {
    final raw = newValue.text.toUpperCase().replaceAll(RegExp(r'[^A-Z0-9]'), '');
    final cut = raw.length > 6 ? raw.substring(0, 6) : raw;
    final out = cut.length > 3 ? '${cut.substring(0, 3)}-${cut.substring(3)}' : cut;
    return TextEditingValue(text: out, selection: TextSelection.collapsed(offset: out.length));
  }
}

class _ApproveCodeDialog extends StatefulWidget {
  const _ApproveCodeDialog();

  @override
  State<_ApproveCodeDialog> createState() => _ApproveCodeDialogState();
}

class _ApproveCodeDialogState extends State<_ApproveCodeDialog> {
  final _code = TextEditingController();
  bool _busy = false;
  String? _error;
  String? _done;

  @override
  void dispose() {
    _code.dispose();
    super.dispose();
  }

  Future<void> _go() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final device = await SessionScope.read(context).approveSignInCode(_code.text);
      if (mounted) setState(() => _done = device == null ? tr('The TV is signing in.') : tr('{0} is signing in.', [device.replaceFirst(RegExp('^(Palantíri|Lunarwave) for '), '')]));
    } catch (e) {
      if (mounted) setState(() => _error = plain(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) => _DialogShell(
        title: tr('Sign in a TV'),
        text: _done == null ? tr('On the TV choose "Sign in with a code", then type the code it shows.') : null,
        children: _done != null
            ? [
                const Icon(Icons.check_circle_rounded, size: 52, color: Colors.white),
                const SizedBox(height: 12),
                Text(_done!, textAlign: TextAlign.center, style: const TextStyle(fontSize: 16)),
                const SizedBox(height: 18),
                FilledButton(onPressed: () => Navigator.of(context).pop(), child: Text(tr('Done'))),
              ]
            : [
                TvField(
                  controller: _code,
                  autofocus: true,
                  textAlign: TextAlign.center,
                  textCapitalization: TextCapitalization.characters,
                  inputFormatters: [_CodeFormatter()],
                  style: const TextStyle(fontFamily: 'Outfit', fontSize: 30, fontWeight: FontWeight.w600, letterSpacing: 6),
                  decoration: const InputDecoration(hintText: 'ABC-123'),
                  onSubmitted: (_) => _go(),
                ),
                if (_error != null) ...[
                  const SizedBox(height: 12),
                  Text(_error!, style: const TextStyle(color: Color(0xFFFF9E80), fontSize: 14)),
                ],
                const SizedBox(height: 18),
                Row(mainAxisAlignment: MainAxisAlignment.end, children: [
                  TextButton(onPressed: () => Navigator.of(context).pop(), child: Text(tr('Cancel'))),
                  const SizedBox(width: 8),
                  FilledButton(onPressed: _busy ? null : _go, child: Text(_busy ? tr('Checking…') : tr('Sign it in'))),
                ]),
              ],
      );
}

class _PasswordDialog extends StatefulWidget {
  const _PasswordDialog();

  @override
  State<_PasswordDialog> createState() => _PasswordDialogState();
}

class _PasswordDialogState extends State<_PasswordDialog> {
  final _current = TextEditingController();
  final _next = TextEditingController();
  final _again = TextEditingController();
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _current.dispose();
    _next.dispose();
    _again.dispose();
    super.dispose();
  }

  Future<void> _go() async {
    if (_next.text != _again.text) {
      setState(() => _error = tr('The new passwords are not the same.'));
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await SessionScope.read(context).changeMyPassword(_current.text, _next.text);
      if (!mounted) return;
      Navigator.of(context).pop();
      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(tr('Password changed'))));
    } catch (e) {
      if (mounted) setState(() => _error = plain(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) => _DialogShell(
        title: tr('Change your password'),
        children: [
          TvField(controller: _current, obscureText: true, autofocus: true, decoration: InputDecoration(labelText: tr('Current password'))),
          const SizedBox(height: 12),
          TvField(controller: _next, obscureText: true, decoration: InputDecoration(labelText: tr('New password'))),
          const SizedBox(height: 12),
          TvField(
            controller: _again,
            obscureText: true,
            decoration: InputDecoration(labelText: tr('New password again')),
            onSubmitted: (_) => _go(),
          ),
          if (_error != null) ...[
            const SizedBox(height: 12),
            Text(_error!, style: const TextStyle(color: Color(0xFFFF9E80), fontSize: 14)),
          ],
          const SizedBox(height: 18),
          Row(mainAxisAlignment: MainAxisAlignment.end, children: [
            TextButton(onPressed: () => Navigator.of(context).pop(), child: Text(tr('Cancel'))),
            const SizedBox(width: 8),
            FilledButton(onPressed: _busy ? null : _go, child: Text(_busy ? tr('Saving…') : tr('Change'))),
          ]),
        ],
      );
}

// ---------- People (Admin) ----------

class PeoplePage extends StatefulWidget {
  const PeoplePage({super.key});

  @override
  State<PeoplePage> createState() => _PeoplePageState();
}

class _PeoplePageState extends State<PeoplePage> {
  List<PersonInfo>? _people;
  String? _error;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    try {
      final p = await SessionScope.read(context).people();
      if (mounted) setState(() => _people = p);
    } catch (e) {
      if (mounted) setState(() => _error = plain(e));
    }
  }

  Future<void> _run(Future<void> Function() f, String done) async {
    try {
      await f();
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(done)));
      _load();
    } catch (e) {
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(plain(e))));
    }
  }

  Future<void> _add() async {
    final r = await showDialog<_PersonForm>(context: context, builder: (_) => const _PersonDialog());
    if (r == null || !mounted) return;
    final s = SessionScope.read(context);
    await _run(() => s.addPerson(r.name, r.password, r.keeper, films: r.films, shows: r.shows, liveTv: r.liveTv, subLang: r.subLang),
        tr('{0} can sign in now', [r.name]));
  }

  Future<void> _edit(PersonInfo p) async {
    final s = SessionScope.read(context);
    final me = s.user?.id == p.id;
    final pick = await showModalBottomSheet<String>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      backgroundColor: const Color(0xFF141418),
      shape: const RoundedRectangleBorder(borderRadius: BorderRadius.vertical(top: Radius.circular(28))),
      builder: (ctx) => SafeArea(
        child: SingleChildScrollView(child: Column(mainAxisSize: MainAxisSize.min, children: [
          const SizedBox(height: 10),
          Text(p.name, style: const TextStyle(fontSize: 18, fontWeight: FontWeight.w700)),
          const SizedBox(height: 8),
          ListTile(leading: const Icon(Icons.edit_rounded), title: Text(tr('Rename')), onTap: () => Navigator.pop(ctx, 'name')),
          if (!p.isAdmin)
            ListTile(
              leading: const Icon(Icons.lock_open_rounded),
              title: Text(tr('What they can use')),
              subtitle: Text(_accessText(p), style: const TextStyle(color: Pal.quiet)),
              onTap: () => Navigator.pop(ctx, 'access'),
            ),
          if (!p.isAdmin)
            ListTile(
              leading: const Icon(Icons.child_care_rounded),
              title: Text(tr('Age limit')),
              subtitle: Text(_ageText(p.maxAge), style: const TextStyle(color: Pal.quiet)),
              onTap: () => Navigator.pop(ctx, 'age'),
            ),
          if (!p.isAdmin)
            ListTile(
              leading: const Icon(Icons.visibility_rounded),
              title: Text(tr('See it as {0}', [p.name])),
              subtitle: Text(tr('Exactly what they see. Nothing you do is saved.'), style: TextStyle(color: Pal.quiet)),
              onTap: () => Navigator.pop(ctx, 'look'),
            ),
          ListTile(
            leading: const Icon(Icons.subtitles_rounded),
            title: Text(tr('Subtitles')),
            subtitle: Text(subLangName(p.subLang), style: const TextStyle(color: Pal.quiet)),
            onTap: () => Navigator.pop(ctx, 'subs'),
          ),
          if (!me)
            ListTile(leading: const Icon(Icons.key_rounded), title: Text(tr('Set a new password')), onTap: () => Navigator.pop(ctx, 'password')),
          ListTile(
            leading: Icon(p.isAdmin ? Icons.shield_outlined : Icons.shield_rounded),
            title: Text(p.isAdmin ? tr('No longer Admin') : tr('Make Admin')),
            subtitle: Text(p.isAdmin ? tr('Can still watch and ask for things') : tr('Can add people and set up Live TV'),
                style: const TextStyle(color: Pal.quiet)),
            onTap: () => Navigator.pop(ctx, 'keeper'),
          ),
          if (!me)
            ListTile(
              leading: const Icon(Icons.person_remove_rounded, color: Pal.amber),
              title: Text(tr('Remove'), style: TextStyle(color: Pal.amber)),
              onTap: () => Navigator.pop(ctx, 'remove'),
            ),
          const SizedBox(height: 10),
        ])),
      ),
    );
    if (pick == null || !mounted) return;
    switch (pick) {
      case 'look':
        try {
          await s.lookAs(p.id);
        } catch (e) {
          if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(plain(e))));
        }
      case 'name':
        final n = await _ask(tr('Rename {0}', [p.name]), tr('Name'), p.name);
        if (n != null && n.trim().isNotEmpty) await _run(() => s.changePerson(p.id, name: n.trim()), tr('Renamed to {0}', [n.trim()]));
      case 'password':
        final pw = await _ask(tr('New password for {0}', [p.name]), tr('Password'), '', secret: true);
        if (pw != null && pw.isNotEmpty) {
          await _run(() => s.changePerson(p.id, password: pw), tr('{0} has a new password and was signed out everywhere', [p.name]));
        }
      case 'access':
        final a = await showDialog<(bool, bool, bool)>(context: context, builder: (_) => _AccessDialog(p));
        if (a != null) {
          await _run(() => s.changePerson(p.id, films: a.$1, shows: a.$2, liveTv: a.$3), tr('Saved what {0} can use', [p.name]));
        }
      case 'subs':
        final l = await pickSubLang(context, p.subLang, tr('Subtitles for {0}', [p.name]));
        if (l != null) {
          await _run(() async {
            await s.changePerson(p.id, subLang: l);
            if (me) await s.refreshMe();
          }, l.isEmpty ? tr('Subtitles start off for {0}', [p.name]) : tr('{0} subtitles for {1}', [subLangName(l), p.name]));
        }
      case 'age':
        final a = await _pickAge(p);
        if (a != null) {
          final limit = a < 0 ? null : a;
          await _run(() => s.setPersonAge(p.id, limit), limit == null ? tr('{0} sees everything', [p.name]) : tr('{0} sees films and shows up to {1}', [p.name, limit]));
        }
      case 'keeper':
        await _run(() => s.changePerson(p.id, keeper: !p.isAdmin), p.isAdmin ? tr('{0} is no longer Admin', [p.name]) : tr('{0} is Admin now', [p.name]));
      case 'remove':
        final ok = await showDialog<bool>(
          context: context,
          builder: (ctx) => AlertDialog(
            backgroundColor: const Color(0xFF141418),
            shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(28)),
            title: Text(tr('Remove {0}?', [p.name])),
            content: Text(tr('Their progress, favourites and requests go with them.')),
            actions: [
              TextButton(onPressed: () => Navigator.pop(ctx, false), child: Text(tr('Keep'))),
              TextButton(onPressed: () => Navigator.pop(ctx, true), child: Text(tr('Remove'), style: TextStyle(color: Pal.amber))),
            ],
          ),
        );
        if (ok == true) await _run(() => s.removePerson(p.id), tr('{0} was removed', [p.name]));
    }
  }

  /// -1 = no limit.
  Future<int?> _pickAge(PersonInfo p) => showModalBottomSheet<int>(
        context: context,
        isScrollControlled: true,
        useSafeArea: true,
        backgroundColor: const Color(0xFF141418),
        shape: const RoundedRectangleBorder(borderRadius: BorderRadius.vertical(top: Radius.circular(28))),
        builder: (ctx) => SafeArea(
          child: SingleChildScrollView(child: Column(mainAxisSize: MainAxisSize.min, children: [
            const SizedBox(height: 10),
            Text(tr('Age limit for {0}', [p.name]), style: const TextStyle(fontSize: 18, fontWeight: FontWeight.w700)),
            Padding(
              padding: EdgeInsets.fromLTRB(24, 6, 24, 6),
              child: Text(tr('Films and shows rated above it, or with no rating, are hidden.'),
                  textAlign: TextAlign.center, style: TextStyle(color: Pal.quiet)),
            ),
            for (final (v, label) in [(-1, tr('No limit')), (0, tr('For everyone (Btl)')), (7, tr('Up to 7')), (11, tr('Up to 11')), (15, tr('Up to 15'))])
              ListTile(
                leading: Icon((p.maxAge ?? -1) == v ? Icons.radio_button_checked_rounded : Icons.radio_button_off_rounded),
                title: Text(label),
                onTap: () => Navigator.pop(ctx, v),
              ),
            const SizedBox(height: 10),
          ])),
        ),
      );

  Future<String?> _ask(String title, String label, String value, {bool secret = false}) {
    final c = TextEditingController(text: value);
    return showDialog<String>(
      context: context,
      builder: (ctx) => _DialogShell(title: title, children: [
        TvField(
          controller: c,
          autofocus: true,
          obscureText: secret,
          decoration: InputDecoration(labelText: label),
          onSubmitted: (v) => Navigator.pop(ctx, v),
        ),
        const SizedBox(height: 18),
        Row(mainAxisAlignment: MainAxisAlignment.end, children: [
          TextButton(onPressed: () => Navigator.pop(ctx), child: Text(tr('Cancel'))),
          const SizedBox(width: 8),
          FilledButton(onPressed: () => Navigator.pop(ctx, c.text), child: Text(tr('Save'))),
        ]),
      ]),
    );
  }

  @override
  Widget build(BuildContext context) {
    final people = _people;
    final wide = MediaQuery.sizeOf(context).width > 760;
    return Scaffold(
      backgroundColor: Pal.black,
      floatingActionButton: FloatingActionButton.extended(
        onPressed: _add,
        backgroundColor: Colors.white,
        foregroundColor: Colors.black,
        shape: const StadiumBorder(),
        icon: const Icon(Icons.person_add_rounded),
        label: Text(tr('Add someone'), style: TextStyle(fontWeight: FontWeight.w600)),
      ),
      body: SafeArea(
        child: Center(
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 760),
            child: ListView(padding: EdgeInsets.fromLTRB(wide ? 32 : 20, 16, wide ? 32 : 20, 100), children: [
              Row(children: [
                IconButton(autofocus: true, tooltip: tr('Back'), onPressed: () => Navigator.of(context).pop(), icon: const Icon(Icons.arrow_back_rounded)),
              ]),
              const SizedBox(height: 12),
              Text(tr('People'), style: TextStyle(fontFamily: 'Outfit', fontSize: 28, fontWeight: FontWeight.w600, letterSpacing: -0.4)),
              const SizedBox(height: 4),
              Text(tr('Everyone who can sign in to this server.'), style: TextStyle(color: Pal.quiet, fontSize: 15)),
              const SizedBox(height: 22),
              if (_error != null) Text(_error!, style: const TextStyle(color: Pal.amber)),
              if (people == null && _error == null) const Center(child: Padding(padding: EdgeInsets.all(40), child: CircularProgressIndicator())),
              for (final p in people ?? const <PersonInfo>[])
                Padding(
                  padding: const EdgeInsets.only(bottom: 10),
                  child: Material(
                    color: Pal.glass,
                    shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(Pal.radius)),
                    clipBehavior: Clip.antiAlias,
                    child: InkWell(
                      onTap: () => _edit(p),
                      focusColor: Pal.glassHigh,
                      child: Padding(
                        padding: const EdgeInsets.fromLTRB(16, 14, 14, 14),
                        child: Row(children: [
                          _Avatar(name: p.name),
                          const SizedBox(width: 14),
                          Expanded(
                            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                              Row(children: [
                                Flexible(child: Text(p.name, style: const TextStyle(fontSize: 16.5, fontWeight: FontWeight.w600))),
                                if (p.isAdmin) ...[
                                  const SizedBox(width: 8),
                                  Container(
                                    padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
                                    decoration: BoxDecoration(color: Pal.glassHigh, borderRadius: BorderRadius.circular(999)),
                                    child: Text(tr('Admin'), style: TextStyle(fontSize: 11.5, fontWeight: FontWeight.w600)),
                                  ),
                                ],
                              ]),
                              const SizedBox(height: 3),
                              Text(
                                [
                                  if (!p.isAdmin) _accessText(p),
                                  p.devices == 0 ? tr('Not signed in anywhere') : count(p.devices, 'device'),
                                  if (p.lastWatched != null) tr('last watched {0}{1}', [p.lastWatched, _ago(p.lastWatchedAt)]),
                                ].join(' · '),
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: const TextStyle(color: Pal.quiet, fontSize: 13.5),
                              ),
                            ]),
                          ),
                          const Icon(Icons.more_horiz_rounded, color: Pal.quiet),
                        ]),
                      ),
                    ),
                  ),
                ),
            ]),
          ),
        ),
      ),
    );
  }

  static String _accessText(PersonInfo p) {
    if (p.isAdmin) return tr('Everything');
    final on = [if (p.canFilms) tr('Films'), if (p.canShows) tr('Shows'), if (p.canLivetv) tr('Live TV')];
    if (on.isEmpty) return tr('Nothing yet');
    final age = p.maxAge;
    return age == null ? on.join(', ') : tr('{0} · up to {1}', [on.join(', '), age == 0 ? 'Btl' : age]);
  }

  static String _ago(String? at) {
    final t = at == null ? null : DateTime.tryParse(at);
    if (t == null) return '';
    final d = DateTime.now().difference(t);
    if (d.inMinutes < 60) return tr(', just now');
    if (d.inHours < 24) return tr(', {0} h ago', [d.inHours]);
    if (d.inDays == 1) return tr(', yesterday');
    return tr(', {0} days ago', [d.inDays]);
  }
}

class _PersonForm {
  final String name;
  final String password;
  final bool keeper;
  final bool films;
  final bool shows;
  final bool liveTv;
  /// '' = subtitles off.
  final String subLang;
  const _PersonForm(this.name, this.password, this.keeper,
      {this.films = true, this.shows = true, this.liveTv = true, this.subLang = ''});
}

/// Asks for a subtitle language. Gives '' for off, a code like 'sv', or
/// null when cancelled.
Future<String?> pickSubLang(BuildContext context, String? current, String title) => showDialog<String>(
      context: context,
      builder: (ctx) => _DialogShell(
        title: title,
        text: tr('Subtitles in this language turn on by themselves whenever a film or episode has them.'),
        children: [
          for (final (code, name) in [('', tr('Off')), ('sv', tr('Swedish')), ('en', tr('English'))])
            ListTile(
              autofocus: code == (current ?? ''),
              contentPadding: const EdgeInsets.symmetric(horizontal: 8),
              shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
              title: Text(name),
              trailing: code == (current ?? '') ? const Icon(Icons.check_rounded) : null,
              onTap: () => Navigator.of(ctx).pop(code),
            ),
        ],
      ),
    );

/// The subtitle language row in the Add someone dialog.
class _SubLangRow extends StatelessWidget {
  final String value;
  final void Function(String) onChanged;
  const _SubLangRow({required this.value, required this.onChanged});

  @override
  Widget build(BuildContext context) => ListTile(
        contentPadding: EdgeInsets.zero,
        leading: const Icon(Icons.subtitles_rounded, color: Pal.quiet),
        title: Text(tr('Subtitles')),
        subtitle: Text(value.isEmpty ? tr('Off') : tr('{0}, on by default', [subLangName(value)]), style: const TextStyle(color: Pal.quiet)),
        trailing: const Icon(Icons.chevron_right_rounded),
        onTap: () async {
          final l = await pickSubLang(context, value, tr('Subtitles'));
          if (l != null) onChanged(l);
        },
      );
}

/// The three switches for what someone may use.
class _AccessSwitches extends StatelessWidget {
  final bool films;
  final bool shows;
  final bool liveTv;
  final bool keeper;
  final void Function({bool? films, bool? shows, bool? liveTv}) onChanged;
  const _AccessSwitches({required this.films, required this.shows, required this.liveTv, required this.onChanged, this.keeper = false});

  @override
  Widget build(BuildContext context) {
    Widget sw(IconData icon, String label, bool v, void Function(bool) set) => SwitchListTile(
          value: keeper || v,
          onChanged: keeper ? null : set,
          contentPadding: EdgeInsets.zero,
          secondary: Icon(icon, color: Pal.quiet),
          title: Text(label),
        );
    return Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
      Padding(
        padding: EdgeInsets.only(top: 6, bottom: 2),
        child: Text(tr('CAN USE'), style: TextStyle(color: Pal.quiet, fontSize: 12, letterSpacing: 2, fontWeight: FontWeight.w600)),
      ),
      sw(Icons.movie_rounded, tr('Films'), films, (v) => onChanged(films: v)),
      sw(Icons.tv_rounded, tr('Shows'), shows, (v) => onChanged(shows: v)),
      sw(Icons.live_tv_rounded, tr('Live TV'), liveTv, (v) => onChanged(liveTv: v)),
      if (keeper) Text(tr('An Admin can always use everything.'), style: TextStyle(color: Pal.quiet, fontSize: 12.5)),
    ]);
  }
}

class _AccessDialog extends StatefulWidget {
  final PersonInfo person;
  const _AccessDialog(this.person);

  @override
  State<_AccessDialog> createState() => _AccessDialogState();
}

class _AccessDialogState extends State<_AccessDialog> {
  late bool _films = widget.person.canFilms, _shows = widget.person.canShows, _tv = widget.person.canLivetv;

  @override
  Widget build(BuildContext context) => _DialogShell(
        title: tr('What {0} can use', [widget.person.name]),
        children: [
          _AccessSwitches(
            films: _films,
            shows: _shows,
            liveTv: _tv,
            onChanged: ({films, shows, liveTv}) => setState(() {
              _films = films ?? _films;
              _shows = shows ?? _shows;
              _tv = liveTv ?? _tv;
            }),
          ),
          const SizedBox(height: 14),
          Row(mainAxisAlignment: MainAxisAlignment.end, children: [
            TextButton(onPressed: () => Navigator.of(context).pop(), child: Text(tr('Cancel'))),
            const SizedBox(width: 8),
            FilledButton(onPressed: () => Navigator.of(context).pop((_films, _shows, _tv)), child: Text(tr('Save'))),
          ]),
        ],
      );
}

class _PersonDialog extends StatefulWidget {
  const _PersonDialog();

  @override
  State<_PersonDialog> createState() => _PersonDialogState();
}

class _PersonDialogState extends State<_PersonDialog> {
  final _name = TextEditingController();
  final _password = TextEditingController();
  bool _keeper = false;
  bool _films = true, _shows = true, _tv = true;
  String _subLang = 'sv';
  String? _error;

  @override
  void dispose() {
    _name.dispose();
    _password.dispose();
    super.dispose();
  }

  void _go() {
    if (_name.text.trim().isEmpty) {
      setState(() => _error = tr('A name is needed.'));
      return;
    }
    if (_password.text.length < 10) {
      setState(() => _error = tr('The password needs at least 10 characters. A few words in a row are easy to remember.'));
      return;
    }
    Navigator.of(context).pop(_PersonForm(_name.text.trim(), _password.text, _keeper, films: _films, shows: _shows, liveTv: _tv, subLang: _subLang));
  }

  @override
  Widget build(BuildContext context) => _DialogShell(
        title: tr('Add someone'),
        text: tr('They sign in with this name and password, or with a code on a TV.'),
        children: [
          TvField(controller: _name, autofocus: true, decoration: InputDecoration(labelText: tr('Name'))),
          const SizedBox(height: 12),
          TvField(controller: _password, obscureText: true, decoration: InputDecoration(labelText: tr('Password')), onSubmitted: (_) => _go()),
          const SizedBox(height: 8),
          SwitchListTile(
            value: _keeper,
            onChanged: (v) => setState(() => _keeper = v),
            contentPadding: EdgeInsets.zero,
            title: Text(tr('Admin')),
            subtitle: Text(tr('Can add people and set up Live TV'), style: TextStyle(color: Pal.quiet)),
          ),
          _AccessSwitches(
            films: _films,
            shows: _shows,
            liveTv: _tv,
            keeper: _keeper,
            onChanged: ({films, shows, liveTv}) => setState(() {
              _films = films ?? _films;
              _shows = shows ?? _shows;
              _tv = liveTv ?? _tv;
            }),
          ),
          _SubLangRow(value: _subLang, onChanged: (v) => setState(() => _subLang = v)),
          if (_error != null) ...[
            const SizedBox(height: 6),
            Text(_error!, style: const TextStyle(color: Color(0xFFFF9E80), fontSize: 14)),
          ],
          const SizedBox(height: 14),
          Row(mainAxisAlignment: MainAxisAlignment.end, children: [
            TextButton(onPressed: () => Navigator.of(context).pop(), child: Text(tr('Cancel'))),
            const SizedBox(width: 8),
            FilledButton(onPressed: _go, child: Text(tr('Add'))),
          ]),
        ],
      );
}

String _ageText(int? age) => switch (age) {
      null => tr('No limit'),
      0 => tr('Only films and shows for everyone'),
      final a => tr('Films and shows up to {0}', [a]),
    };


/// Set, change or take away your PIN.
class _SetPinDialog extends StatefulWidget {
  const _SetPinDialog();
  @override
  State<_SetPinDialog> createState() => _SetPinDialogState();
}

class _SetPinDialogState extends State<_SetPinDialog> {
  final _pin = TextEditingController();
  final _current = TextEditingController();
  bool? _set;
  String? _error;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_set == null) {
      callServer(SessionScope.of(context), 'GET', '/api/me/pin').then((r) {
        if (mounted) setState(() => _set = (r as Map)['set'] == true);
      }).catchError((_) {
        if (mounted) setState(() => _set = false);
      });
    }
  }

  @override
  void dispose() {
    _pin.dispose();
    _current.dispose();
    super.dispose();
  }

  Future<void> _save(String? pin) async {
    if (pin != null && !RegExp(r'^[0-9]{4}$').hasMatch(pin)) {
      setState(() => _error = tr('Four digits, please.'));
      return;
    }
    if (_set == true && _current.text.trim().isEmpty) {
      setState(() => _error = tr('Type your current PIN too.'));
      return;
    }
    try {
      await callServer(SessionScope.of(context), 'PUT', '/api/me/pin', body: {'pin': pin, if (_set == true) 'current': _current.text.trim()});
      if (mounted) Navigator.pop(context);
    } catch (e) {
      if (mounted) setState(() => _error = plain(e));
    }
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
        title: Text(tr('PIN')),
        content: SizedBox(
          width: 360,
          child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(_set == true
                ? tr('You have a PIN. Changing it or taking it away needs the one you have, or your password.')
                : tr('Four digits. Anyone switching to you on a shared device is asked for it.')),
            const SizedBox(height: 14),
            if (_set == true) ...[
              TvField(
                controller: _current,
                autofocus: true,
                obscureText: true,
                decoration: InputDecoration(labelText: tr('Current PIN (or your password)')),
              ),
              const SizedBox(height: 10),
            ],
            TvField(
              controller: _pin,
              autofocus: _set != true,
              keyboardType: TextInputType.number,
              obscureText: true,
              inputFormatters: [FilteringTextInputFormatter.digitsOnly, LengthLimitingTextInputFormatter(4)],
              decoration: InputDecoration(labelText: tr('New PIN'), errorText: _error),
              onSubmitted: _save,
            ),
          ]),
        ),
        actions: [
          if (_set == true) TextButton(onPressed: () => _save(null), child: Text(tr('Take it away'))),
          TextButton(onPressed: () => Navigator.pop(context), child: Text(tr('Cancel'))),
          FilledButton(onPressed: () => _save(_pin.text), child: Text(tr('Save'))),
        ],
      );
}

/// One of a few choices, each with a line about it.
Future<String?> _pickOne(BuildContext context, String title, Map<String, (String, String)> options, String current) => showDialog<String>(
      context: context,
      builder: (ctx) => SimpleDialog(
        title: Text(title),
        backgroundColor: const Color(0xFA12141D),
        children: [
          for (final e in options.entries)
            SimpleDialogOption(
              onPressed: () => Navigator.pop(ctx, e.key),
              child: Row(children: [
                Icon(e.key == current ? Icons.radio_button_checked_rounded : Icons.radio_button_off_rounded,
                    size: 20, color: e.key == current ? Colors.white : Pal.quiet),
                const SizedBox(width: 14),
                Expanded(
                  child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                    Text(e.value.$1, style: const TextStyle(fontWeight: FontWeight.w600)),
                    if (e.value.$2.isNotEmpty) Text(e.value.$2, style: const TextStyle(color: Pal.quiet, fontSize: 13)),
                  ]),
                ),
              ]),
            ),
        ],
      ),
    );
