import '../plain.dart';
import 'widgets.dart';
import '../languages.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../rust/api/palantiri.dart';
import '../session.dart';
import '../together.dart';
import 'player.dart';
import '../updates.dart';
import 'profiles.dart';
import 'avatar.dart';
import 'debugging_page.dart';
import 'remote_page.dart';
import 'safety.dart';
import 'server_page.dart';
import 'year_page.dart';
import '../mine.dart';
import 'theme.dart';
import '../device.dart';

/// Your account: sign in a TV, change your password, and (for the Keeper)
/// the people who use this server.
class AccountPage extends StatelessWidget {
  const AccountPage({super.key});

  static Future<void> open(BuildContext context) => Navigator.of(context).push(PageRouteBuilder(
        transitionDuration: const Duration(milliseconds: 280),
        pageBuilder: (_, _, _) => const AccountPage(),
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
  Widget build(BuildContext context) {
    final s = SessionScope.of(context);
    final u = s.user;
    final keeper = u?.isAdmin ?? false;
    final wide = MediaQuery.sizeOf(context).width > 760;
    return Scaffold(
      backgroundColor: Pal.black,
      body: SafeArea(
        child: Center(
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 760),
            child: ListView(padding: EdgeInsets.fromLTRB(wide ? 32 : 20, 16, wide ? 32 : 20, 32), children: [
              Row(children: [
                IconButton(
                  autofocus: true,
                  tooltip: 'Back',
                  onPressed: () => Navigator.of(context).pop(),
                  icon: const Icon(Icons.arrow_back_rounded),
                ),
              ]),
              const SizedBox(height: 12),
              Row(children: [
                ListenableBuilder(
                  listenable: Mine.instance,
                  builder: (context, _) => Mine.instance.avatar == null
                      ? _Avatar(name: u?.name ?? '?', size: 64)
                      : Avatar(name: u?.name ?? '?', avatar: Mine.instance.avatar, size: 64),
                ),
                const SizedBox(width: 18),
                Expanded(
                  child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                    Text(u?.name ?? '', style: const TextStyle(fontSize: 28, fontWeight: FontWeight.w700, letterSpacing: -0.4)),
                    const SizedBox(height: 4),
                    Text(keeper ? 'Keeper of this server' : 'Family', style: const TextStyle(color: Pal.quiet, fontSize: 15)),
                  ]),
                ),
              ]),
              const SizedBox(height: 28),
              if (keeper && !Device.isTv)
                _Tile(
                  icon: Icons.dns_rounded,
                  title: 'Your server',
                  text: 'See how it is doing, update it, and look after conversions, subtitles and disk space.',
                  onTap: () => Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => const ServerPage())),
                ),
              _Tile(
                icon: Icons.tv_rounded,
                title: 'Sign in a TV',
                text: 'Type the code the TV shows, and it signs in as you.',
                onTap: () => showDialog<void>(context: context, builder: (_) => const _ApproveCodeDialog()),
              ),
              _Tile(
                icon: Icons.key_rounded,
                title: 'Change your password',
                text: 'Your other devices are signed out afterwards.',
                onTap: () => showDialog<void>(context: context, builder: (_) => const _PasswordDialog()),
              ),
              if (keeper)
                _Tile(
                  icon: Icons.verified_user_rounded,
                  title: 'Two-step sign-in',
                  text: 'A new sign-in also needs a code from your phone.',
                  onTap: () => Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => const TwoStepPage())),
                ),
              _Tile(
                icon: Icons.devices_rounded,
                title: 'Signed-in devices',
                text: 'See where you are signed in, and sign out what you no longer use.',
                onTap: () => Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => const DevicesPage())),
              ),
              _Tile(
                icon: Icons.subtitles_rounded,
                title: 'Subtitles',
                text: (u?.subLang ?? '').isEmpty
                    ? 'Off unless you turn them on in the player.'
                    : '${subLangName(u?.subLang)} subtitles start on whenever there are some.',
                onTap: () async {
                  final l = await pickSubLang(context, u?.subLang, 'Your subtitles');
                  if (l == null || !context.mounted) return;
                  try {
                    await s.setMySubLang(l);
                  } catch (e) {
                    if (context.mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(plain(e))));
                  }
                },
              ),
              _Tile(
                icon: Icons.face_rounded,
                title: 'Your picture',
                text: 'Shown on Who’s watching and here.',
                onTap: () async {
                  final v = await pickAvatar(context, u?.name ?? '', Mine.instance.avatar);
                  if (v == null || !context.mounted) return;
                  try {
                    await Mine.instance.setAvatar(s, v);
                  } catch (e) {
                    if (context.mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(plain(e))));
                  }
                },
              ),
              _Tile(
                icon: Icons.pin_rounded,
                title: 'PIN',
                text: 'Asked before anyone switches to you on a shared device, like the TV.',
                onTap: () => showDialog<void>(context: context, builder: (_) => const _SetPinDialog()),
              ),
              _Tile(
                icon: Icons.auto_graph_rounded,
                title: 'Your ${DateTime.now().year} in Palantíri',
                text: 'Hours watched, your top films and shows, and more.',
                onTap: () => Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => const YearPage())),
              ),
              if (!Device.isTv)
                _Tile(
                  icon: Icons.settings_remote_rounded,
                  title: 'Use as a remote',
                  text: 'Pause, jump and change subtitles on a TV or computer that is playing.',
                  onTap: () => Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => const RemotePage())),
                ),
              const _PlaybackTiles(),
              if (keeper)
                _Tile(
                  icon: Icons.group_rounded,
                  title: 'People',
                  text: 'Add your family, reset a password, choose who is Keeper.',
                  onTap: () => Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => const PeoplePage())),
                ),
              _Tile(
                icon: Icons.bug_report_rounded,
                title: 'Debugging',
                text: 'Something wrong? Describe it, add pictures, and see when it is fixed.',
                onTap: () => Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => const DebuggingPage())),
              ),
              if (updatesSupported)
                _Tile(
                  icon: Icons.system_update_rounded,
                  title: 'Update the app',
                  text: 'This is version $appBuild. Newer versions come from your server.',
                  onTap: () => checkNow(context, s),
                ),
              _Tile(
                icon: s.looking ? Icons.visibility_off_rounded : Icons.logout_rounded,
                title: s.looking ? 'Stop the preview' : 'Sign out',
                text: s.looking ? 'Back to your own profile.' : 'Of this device only.',
                onTap: () async {
                  Navigator.of(context).popUntil((r) => r.isFirst);
                  await s.signOut();
                },
              ),
              const SizedBox(height: 18),
              Text(s.serverUrl, style: const TextStyle(color: Pal.faint, fontSize: 13)),
            ]),
          ),
        ),
      ),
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

/// A rounded row that lifts on hover and rings when reached with a remote.
/// This device's playback choices: picture quality, sound, next episode.
class _PlaybackTiles extends StatefulWidget {
  const _PlaybackTiles();

  @override
  State<_PlaybackTiles> createState() => _PlaybackTilesState();
}

class _PlaybackTilesState extends State<_PlaybackTiles> {
  Future<void> _joinParty() async {
    final s = SessionScope.of(context);
    final c = TextEditingController();
    final code = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Join a watch party'),
        content: TvField(
          controller: c,
          autofocus: true,
          keyboardType: TextInputType.number,
          decoration: const InputDecoration(labelText: 'The 4-digit code'),
          onSubmitted: (v) => Navigator.pop(ctx, v),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx), child: const Text('Cancel')),
          FilledButton(onPressed: () => Navigator.pop(ctx, c.text), child: const Text('Join')),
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
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(e is PartyGone ? 'No watch party has that code.' : 'Couldn’t join. ${plain(e)}')));
    }
  }

  static const _qualities = {
    'auto': ('Automatic', 'The film as it is when this device can play it, otherwise converted to suit it.'),
    'original': ('Original', 'Always the film as it is (some devices stutter).'),
    '1080': ('1080p', 'Converted to 1080p (Full HD).'),
    '720': ('720p', 'Converted to 720p: smoother on slow devices and Wi-Fi.'),
    '480': ('480p', 'Converted to 480p: for poor connections away from home.'),
  };
  static const _langs = {
    'auto': ('The film\'s own', 'Plays the language the film was made in.'),
    'en': ('English', 'English audio whenever the file has it.'),
    'sv': ('Swedish', 'Swedish audio whenever the file has it (mostly children\'s films).'),
  };
  static const _sounds = {
    'auto': ('Automatic', 'Surround when this device has surround speakers, else stereo.'),
    'surround': ('Surround', 'The 5.1 or 7.1 track whenever there is one.'),
    'stereo': ('Stereo', 'The stereo track (best for headphones and TV speakers).'),
  };

  Future<String?> _pick(String title, Map<String, (String, String)> options, String current) => showDialog<String>(
        context: context,
        builder: (ctx) => SimpleDialog(
          title: Text(title),
          backgroundColor: const Color(0xF2141418),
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
                      Text(e.value.$2, style: const TextStyle(color: Pal.quiet, fontSize: 13)),
                    ]),
                  ),
                ]),
              ),
          ],
        ),
      );

  @override
  Widget build(BuildContext context) {
    final s = SessionScope.of(context);
    final q = _qualities[s.quality] ?? _qualities['auto']!;
    final a = _sounds[s.audioChoice] ?? _sounds['auto']!;
    return Column(children: [
      _Tile(
        icon: Icons.high_quality_rounded,
        title: 'Picture on this device: ${q.$1}',
        text: q.$2,
        onTap: () async {
          final v = await _pick('Picture quality', _qualities, s.quality);
          if (v != null) setState(() => s.quality = v);
        },
      ),
      _Tile(
        icon: Icons.surround_sound_rounded,
        title: 'Sound on this device: ${a.$1}',
        text: a.$2,
        onTap: () async {
          final v = await _pick('Sound', _sounds, s.audioChoice);
          if (v != null) setState(() => s.audioChoice = v);
        },
      ),
      _Tile(
        icon: Icons.nightlight_round,
        title: 'Night mode: ${s.nightMode ? 'on' : 'off'}',
        text: 'Quieter bangs and clearer voices on this device, for late evenings. Also in the player, under Audio and subtitles.',
        onTap: () => setState(() => s.nightMode = !s.nightMode),
      ),
      _Tile(
        icon: Icons.translate_rounded,
        title: 'Your audio language: ${(_langs[s.audioLang] ?? _langs['auto']!).$1}',
        text: (_langs[s.audioLang] ?? _langs['auto']!).$2,
        onTap: () async {
          final v = await _pick('Audio language', _langs, s.audioLang);
          if (v != null) setState(() => s.audioLang = v);
        },
      ),
      _Tile(
        icon: Icons.groups_rounded,
        title: 'Join a watch party',
        text: 'Type the code someone got from Watch together in their player. You watch the same thing, in step.',
        onTap: _joinParty,
      ),
      _Tile(
        icon: Icons.skip_next_rounded,
        title: 'Next episode: ${s.autoplayNext ? 'plays by itself' : 'waits for you'}',
        text: s.autoplayNext ? 'Starts 15 seconds into the credits unless you stop it.' : 'The next episode card waits until you press it.',
        onTap: () => setState(() => s.autoplayNext = !s.autoplayNext),
      ),
      if (!s.looking) _Tile(
        icon: Icons.people_alt_rounded,
        title: "Who's watching?",
        text: s.profiles.length > 1
            ? 'Switch to another person on this device (${s.profiles.length} here).'
            : 'Add the people who use this device and switch between them.',
        onTap: () => WhoIsWatching.open(context),
      ),
      _Tile(
        icon: Icons.ac_unit_rounded,
        title: 'Seasonal touches: ${s.seasonal ? 'on' : 'off'}',
        text: 'Snow in December and other small surprises through the year.',
        onTap: () => setState(() => s.seasonal = !s.seasonal),
      ),
      if (!Device.isTv)
        _Tile(
          icon: Icons.movie_filter_rounded,
          title: 'Moving picture on Home: ${s.movingHome ? 'on' : 'off'}',
          text: 'The big film on Home plays a short silent clip.${Device.isPhone ? ' Uses a few MB per film.' : ''}',
          onTap: () => setState(() => s.movingHome = !s.movingHome),
        ),
      if (Device.isTv)
        _Tile(
          icon: Icons.volume_up_rounded,
          title: 'Click sound: ${s.clicks ? 'on' : 'off'}',
          text: 'A soft click when you move around with the remote.',
          onTap: () => setState(() => s.clicks = !s.clicks),
        )
      else if (Device.isPhone)
        _Tile(
          icon: Icons.vibration_rounded,
          title: 'Vibration: ${s.haptics ? 'on' : 'off'}',
          text: 'A light tap when you press posters and buttons.',
          onTap: () => setState(() => s.haptics = !s.haptics),
        ),
    ]);
  }
}

class _Tile extends StatelessWidget {
  final IconData icon;
  final String title;
  final String text;
  final VoidCallback onTap;
  const _Tile({required this.icon, required this.title, required this.text, required this.onTap});

  @override
  Widget build(BuildContext context) => Padding(
        padding: const EdgeInsets.only(bottom: 10),
        child: Material(
          color: Pal.glass,
          shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(Pal.radius)),
          clipBehavior: Clip.antiAlias,
          child: InkWell(
            onTap: onTap,
            focusColor: Pal.glassHigh,
            child: Padding(
              padding: const EdgeInsets.fromLTRB(18, 16, 14, 16),
              child: Row(children: [
                Container(
                  width: 44,
                  height: 44,
                  decoration: BoxDecoration(color: Pal.glassHigh, borderRadius: BorderRadius.circular(14)),
                  child: Icon(icon, color: Colors.white, size: 22),
                ),
                const SizedBox(width: 16),
                Expanded(
                  child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                    Text(title, style: const TextStyle(fontSize: 16.5, fontWeight: FontWeight.w600)),
                    const SizedBox(height: 3),
                    Text(text, style: const TextStyle(color: Pal.quiet, fontSize: 13.5)),
                  ]),
                ),
                const Icon(Icons.chevron_right_rounded, color: Pal.quiet),
              ]),
            ),
          ),
        ),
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
                Text(title, style: const TextStyle(fontSize: 22, fontWeight: FontWeight.w700)),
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
      if (mounted) setState(() => _done = device == null ? 'The TV is signing in.' : '${device.replaceFirst('Palantíri for ', '')} is signing in.');
    } catch (e) {
      if (mounted) setState(() => _error = plain(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) => _DialogShell(
        title: 'Sign in a TV',
        text: _done == null ? 'On the TV choose "Sign in with a code", then type the code it shows.' : null,
        children: _done != null
            ? [
                const Icon(Icons.check_circle_rounded, size: 52, color: Colors.white),
                const SizedBox(height: 12),
                Text(_done!, textAlign: TextAlign.center, style: const TextStyle(fontSize: 16)),
                const SizedBox(height: 18),
                FilledButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Done')),
              ]
            : [
                TvField(
                  controller: _code,
                  autofocus: true,
                  textAlign: TextAlign.center,
                  textCapitalization: TextCapitalization.characters,
                  inputFormatters: [_CodeFormatter()],
                  style: const TextStyle(fontSize: 30, fontWeight: FontWeight.w700, letterSpacing: 6),
                  decoration: const InputDecoration(hintText: 'ABC-123'),
                  onSubmitted: (_) => _go(),
                ),
                if (_error != null) ...[
                  const SizedBox(height: 12),
                  Text(_error!, style: const TextStyle(color: Color(0xFFFF9E80), fontSize: 14)),
                ],
                const SizedBox(height: 18),
                Row(mainAxisAlignment: MainAxisAlignment.end, children: [
                  TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
                  const SizedBox(width: 8),
                  FilledButton(onPressed: _busy ? null : _go, child: Text(_busy ? 'Checking…' : 'Sign it in')),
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
      setState(() => _error = 'The new passwords are not the same.');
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
      ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Password changed')));
    } catch (e) {
      if (mounted) setState(() => _error = plain(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) => _DialogShell(
        title: 'Change your password',
        children: [
          TvField(controller: _current, obscureText: true, autofocus: true, decoration: const InputDecoration(labelText: 'Current password')),
          const SizedBox(height: 12),
          TvField(controller: _next, obscureText: true, decoration: const InputDecoration(labelText: 'New password')),
          const SizedBox(height: 12),
          TvField(
            controller: _again,
            obscureText: true,
            decoration: const InputDecoration(labelText: 'New password again'),
            onSubmitted: (_) => _go(),
          ),
          if (_error != null) ...[
            const SizedBox(height: 12),
            Text(_error!, style: const TextStyle(color: Color(0xFFFF9E80), fontSize: 14)),
          ],
          const SizedBox(height: 18),
          Row(mainAxisAlignment: MainAxisAlignment.end, children: [
            TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
            const SizedBox(width: 8),
            FilledButton(onPressed: _busy ? null : _go, child: Text(_busy ? 'Saving…' : 'Change')),
          ]),
        ],
      );
}

// ---------- People (Keeper) ----------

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
        '${r.name} can sign in now');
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
          ListTile(leading: const Icon(Icons.edit_rounded), title: const Text('Rename'), onTap: () => Navigator.pop(ctx, 'name')),
          if (!p.isAdmin)
            ListTile(
              leading: const Icon(Icons.lock_open_rounded),
              title: const Text('What they can use'),
              subtitle: Text(_accessText(p), style: const TextStyle(color: Pal.quiet)),
              onTap: () => Navigator.pop(ctx, 'access'),
            ),
          if (!p.isAdmin)
            ListTile(
              leading: const Icon(Icons.child_care_rounded),
              title: const Text('Age limit'),
              subtitle: Text(_ageText(p.maxAge), style: const TextStyle(color: Pal.quiet)),
              onTap: () => Navigator.pop(ctx, 'age'),
            ),
          if (!p.isAdmin)
            ListTile(
              leading: const Icon(Icons.visibility_rounded),
              title: Text('See it as ${p.name}'),
              subtitle: const Text('Exactly what they see. Nothing you do is saved.', style: TextStyle(color: Pal.quiet)),
              onTap: () => Navigator.pop(ctx, 'look'),
            ),
          ListTile(
            leading: const Icon(Icons.subtitles_rounded),
            title: const Text('Subtitles'),
            subtitle: Text(subLangName(p.subLang), style: const TextStyle(color: Pal.quiet)),
            onTap: () => Navigator.pop(ctx, 'subs'),
          ),
          if (!me)
            ListTile(leading: const Icon(Icons.key_rounded), title: const Text('Set a new password'), onTap: () => Navigator.pop(ctx, 'password')),
          ListTile(
            leading: Icon(p.isAdmin ? Icons.shield_outlined : Icons.shield_rounded),
            title: Text(p.isAdmin ? 'No longer Keeper' : 'Make Keeper'),
            subtitle: Text(p.isAdmin ? 'Can still watch and ask for things' : 'Can add people and set up Live TV',
                style: const TextStyle(color: Pal.quiet)),
            onTap: () => Navigator.pop(ctx, 'keeper'),
          ),
          if (!me)
            ListTile(
              leading: const Icon(Icons.person_remove_rounded, color: Pal.ember),
              title: const Text('Remove', style: TextStyle(color: Pal.ember)),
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
        final n = await _ask('Rename ${p.name}', 'Name', p.name);
        if (n != null && n.trim().isNotEmpty) await _run(() => s.changePerson(p.id, name: n.trim()), 'Renamed to ${n.trim()}');
      case 'password':
        final pw = await _ask('New password for ${p.name}', 'Password', '', secret: true);
        if (pw != null && pw.isNotEmpty) {
          await _run(() => s.changePerson(p.id, password: pw), '${p.name} has a new password and was signed out everywhere');
        }
      case 'access':
        final a = await showDialog<(bool, bool, bool)>(context: context, builder: (_) => _AccessDialog(p));
        if (a != null) {
          await _run(() => s.changePerson(p.id, films: a.$1, shows: a.$2, liveTv: a.$3), 'Saved what ${p.name} can use');
        }
      case 'subs':
        final l = await pickSubLang(context, p.subLang, 'Subtitles for ${p.name}');
        if (l != null) {
          await _run(() async {
            await s.changePerson(p.id, subLang: l);
            if (me) await s.refreshMe();
          }, l.isEmpty ? 'Subtitles start off for ${p.name}' : '${subLangName(l)} subtitles for ${p.name}');
        }
      case 'age':
        final a = await _pickAge(p);
        if (a != null) {
          final limit = a < 0 ? null : a;
          await _run(() => s.setPersonAge(p.id, limit), limit == null ? '${p.name} sees everything' : '${p.name} sees films and shows up to $limit');
        }
      case 'keeper':
        await _run(() => s.changePerson(p.id, keeper: !p.isAdmin), p.isAdmin ? '${p.name} is no longer Keeper' : '${p.name} is Keeper now');
      case 'remove':
        final ok = await showDialog<bool>(
          context: context,
          builder: (ctx) => AlertDialog(
            backgroundColor: const Color(0xFF141418),
            shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(28)),
            title: Text('Remove ${p.name}?'),
            content: const Text('Their progress, favourites and requests go with them.'),
            actions: [
              TextButton(onPressed: () => Navigator.pop(ctx, false), child: const Text('Keep')),
              TextButton(onPressed: () => Navigator.pop(ctx, true), child: const Text('Remove', style: TextStyle(color: Pal.ember))),
            ],
          ),
        );
        if (ok == true) await _run(() => s.removePerson(p.id), '${p.name} was removed');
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
            Text('Age limit for ${p.name}', style: const TextStyle(fontSize: 18, fontWeight: FontWeight.w700)),
            const Padding(
              padding: EdgeInsets.fromLTRB(24, 6, 24, 6),
              child: Text('Films and shows rated above it, or with no rating, are hidden.',
                  textAlign: TextAlign.center, style: TextStyle(color: Pal.quiet)),
            ),
            for (final (v, label) in [(-1, 'No limit'), (0, 'For everyone (Btl)'), (7, 'Up to 7'), (11, 'Up to 11'), (15, 'Up to 15')])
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
          TextButton(onPressed: () => Navigator.pop(ctx), child: const Text('Cancel')),
          const SizedBox(width: 8),
          FilledButton(onPressed: () => Navigator.pop(ctx, c.text), child: const Text('Save')),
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
        label: const Text('Add someone', style: TextStyle(fontWeight: FontWeight.w600)),
      ),
      body: SafeArea(
        child: Center(
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 760),
            child: ListView(padding: EdgeInsets.fromLTRB(wide ? 32 : 20, 16, wide ? 32 : 20, 100), children: [
              Row(children: [
                IconButton(autofocus: true, tooltip: 'Back', onPressed: () => Navigator.of(context).pop(), icon: const Icon(Icons.arrow_back_rounded)),
              ]),
              const SizedBox(height: 12),
              const Text('People', style: TextStyle(fontSize: 28, fontWeight: FontWeight.w700, letterSpacing: -0.4)),
              const SizedBox(height: 4),
              const Text('Everyone who can sign in to this server.', style: TextStyle(color: Pal.quiet, fontSize: 15)),
              const SizedBox(height: 22),
              if (_error != null) Text(_error!, style: const TextStyle(color: Pal.ember)),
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
                                    child: const Text('Keeper', style: TextStyle(fontSize: 11.5, fontWeight: FontWeight.w600)),
                                  ),
                                ],
                              ]),
                              const SizedBox(height: 3),
                              Text(
                                [
                                  if (!p.isAdmin) _accessText(p),
                                  p.devices == 0 ? 'Not signed in anywhere' : '${p.devices} device${p.devices == 1 ? '' : 's'}',
                                  if (p.lastWatched != null) 'last watched ${p.lastWatched}${_ago(p.lastWatchedAt)}',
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
    if (p.isAdmin) return 'Everything';
    final on = [if (p.canFilms) 'Films', if (p.canShows) 'Shows', if (p.canLivetv) 'Live TV'];
    if (on.isEmpty) return 'Nothing yet';
    final age = p.maxAge;
    return age == null ? on.join(', ') : '${on.join(', ')} · up to ${age == 0 ? 'Btl' : age}';
  }

  static String _ago(String? at) {
    final t = at == null ? null : DateTime.tryParse(at);
    if (t == null) return '';
    final d = DateTime.now().difference(t);
    if (d.inMinutes < 60) return ', just now';
    if (d.inHours < 24) return ', ${d.inHours} h ago';
    if (d.inDays == 1) return ', yesterday';
    return ', ${d.inDays} days ago';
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
        text: 'Subtitles in this language turn on by themselves whenever a film or episode has them.',
        children: [
          for (final (code, name) in [('', 'Off'), ('sv', 'Swedish'), ('en', 'English')])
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
        title: const Text('Subtitles'),
        subtitle: Text(value.isEmpty ? 'Off' : '${subLangName(value)}, on by default', style: const TextStyle(color: Pal.quiet)),
        trailing: const Icon(Icons.chevron_right_rounded),
        onTap: () async {
          final l = await pickSubLang(context, value, 'Subtitles');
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
      const Padding(
        padding: EdgeInsets.only(top: 6, bottom: 2),
        child: Text('CAN USE', style: TextStyle(color: Pal.quiet, fontSize: 12, letterSpacing: 2, fontWeight: FontWeight.w600)),
      ),
      sw(Icons.movie_rounded, 'Films', films, (v) => onChanged(films: v)),
      sw(Icons.tv_rounded, 'Shows', shows, (v) => onChanged(shows: v)),
      sw(Icons.live_tv_rounded, 'Live TV', liveTv, (v) => onChanged(liveTv: v)),
      if (keeper) const Text('A Keeper can always use everything.', style: TextStyle(color: Pal.quiet, fontSize: 12.5)),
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
        title: 'What ${widget.person.name} can use',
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
            TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
            const SizedBox(width: 8),
            FilledButton(onPressed: () => Navigator.of(context).pop((_films, _shows, _tv)), child: const Text('Save')),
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
      setState(() => _error = 'A name is needed.');
      return;
    }
    if (_password.text.length < 10) {
      setState(() => _error = 'The password needs at least 10 characters. A few words in a row are easy to remember.');
      return;
    }
    Navigator.of(context).pop(_PersonForm(_name.text.trim(), _password.text, _keeper, films: _films, shows: _shows, liveTv: _tv, subLang: _subLang));
  }

  @override
  Widget build(BuildContext context) => _DialogShell(
        title: 'Add someone',
        text: 'They sign in with this name and password, or with a code on a TV.',
        children: [
          TvField(controller: _name, autofocus: true, decoration: const InputDecoration(labelText: 'Name')),
          const SizedBox(height: 12),
          TvField(controller: _password, obscureText: true, decoration: const InputDecoration(labelText: 'Password'), onSubmitted: (_) => _go()),
          const SizedBox(height: 8),
          SwitchListTile(
            value: _keeper,
            onChanged: (v) => setState(() => _keeper = v),
            contentPadding: EdgeInsets.zero,
            title: const Text('Keeper'),
            subtitle: const Text('Can add people and set up Live TV', style: TextStyle(color: Pal.quiet)),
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
            TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
            const SizedBox(width: 8),
            FilledButton(onPressed: _go, child: const Text('Add')),
          ]),
        ],
      );
}

String _ageText(int? age) => switch (age) {
      null => 'No limit',
      0 => 'Only films and shows for everyone',
      final a => 'Films and shows up to $a',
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
      setState(() => _error = 'Four digits, please.');
      return;
    }
    if (_set == true && _current.text.trim().isEmpty) {
      setState(() => _error = 'Type your current PIN too.');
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
        title: const Text('PIN'),
        content: SizedBox(
          width: 360,
          child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(_set == true
                ? 'You have a PIN. Changing it or taking it away needs the one you have, or your password.'
                : 'Four digits. Anyone switching to you on a shared device is asked for it.'),
            const SizedBox(height: 14),
            if (_set == true) ...[
              TvField(
                controller: _current,
                autofocus: true,
                obscureText: true,
                decoration: const InputDecoration(labelText: 'Current PIN (or your password)'),
              ),
              const SizedBox(height: 10),
            ],
            TvField(
              controller: _pin,
              autofocus: _set != true,
              keyboardType: TextInputType.number,
              obscureText: true,
              inputFormatters: [FilteringTextInputFormatter.digitsOnly, LengthLimitingTextInputFormatter(4)],
              decoration: InputDecoration(labelText: 'New PIN', errorText: _error),
              onSubmitted: _save,
            ),
          ]),
        ),
        actions: [
          if (_set == true) TextButton(onPressed: () => _save(null), child: const Text('Take it away')),
          TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
          FilledButton(onPressed: () => _save(_pin.text), child: const Text('Save')),
        ],
      );
}
