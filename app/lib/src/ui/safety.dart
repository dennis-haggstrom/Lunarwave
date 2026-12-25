import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:url_launcher/url_launcher.dart';

import '../plain.dart';
import '../device.dart';
import '../mine.dart';
import '../session.dart';
import 'theme.dart';
import 'widgets.dart';
import '../words.dart';

String _why(Object e) => plain(e);

/// A page like Settings: back arrow, title, a line of text, content.
class _Page extends StatelessWidget {
  final String title;
  final String text;
  final List<Widget> children;
  /// Back within the page (null: leaves it). These steps have a field that
  /// takes the focus, so the arrow doesn't.
  final VoidCallback? back;
  const _Page({required this.title, required this.text, required this.children, this.back, super.key});

  @override
  Widget build(BuildContext context) {
    final wide = MediaQuery.sizeOf(context).width > 760;
    return Scaffold(
      backgroundColor: Pal.black,
      body: SafeArea(
        child: Center(
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 760),
            child: ListView(padding: EdgeInsets.fromLTRB(wide ? 32 : 20, 16, wide ? 32 : 20, 32), children: [
              Row(children: [
                IconButton(autofocus: back == null, tooltip: tr('Back'), onPressed: back ?? () => Navigator.of(context).pop(), icon: const Icon(Icons.arrow_back_rounded)),
              ]),
              const SizedBox(height: 12),
              Text(title, style: const TextStyle(fontFamily: 'Outfit', fontSize: 28, fontWeight: FontWeight.w600, letterSpacing: -0.4)),
              const SizedBox(height: 6),
              Text(text, style: const TextStyle(color: Pal.quiet, fontSize: 15, height: 1.4)),
              const SizedBox(height: 22),
              ...children,
            ]),
          ),
        ),
      ),
    );
  }
}

Widget _errorText(String? e) => e == null
    ? const SizedBox.shrink()
    : Padding(padding: const EdgeInsets.only(top: 12), child: Text(e, style: const TextStyle(color: Color(0xFFFF9E80), fontSize: 14)));

// ---------- two-step sign-in ----------

enum _Step { status, password, scan, codes, newCodes, off }

/// Turn two-step sign-in on (password, QR code, first code, recovery
/// codes) or off, and make new recovery codes.
class TwoStepPage extends StatefulWidget {
  const TwoStepPage({super.key});
  @override
  State<TwoStepPage> createState() => _TwoStepPageState();
}

class _TwoStepPageState extends State<TwoStepPage> {
  _Step _step = _Step.status;
  bool? _on;
  int _left = 0;
  Map<String, dynamic>? _setup;
  List<String> _codes = const [];
  bool _busy = false;
  String? _error;
  final _password = TextEditingController();
  final _code = TextEditingController();

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) => _load());
  }

  @override
  void dispose() {
    _password.dispose();
    _code.dispose();
    super.dispose();
  }

  Future<dynamic> _call(String method, String path, [Object? body]) =>
      callServer(SessionScope.read(context), method, '/api/me/two-step$path', body: body);

  Future<void> _load() async {
    try {
      final r = await _call('GET', '') as Map<String, dynamic>;
      if (!mounted) return;
      setState(() {
        _on = r['on'] as bool;
        _left = r['codes_left'] as int;
        _error = null;
      });
    } catch (e) {
      if (mounted) setState(() => _error = _why(e));
    }
  }

  void _go(_Step s) => setState(() {
        _step = s;
        _error = null;
        _password.clear();
        _code.clear();
        if (s == _Step.status) {
          _codes = const [];
          _setup = null;
          _load();
        }
      });

  Future<void> _run(Future<void> Function() f) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await f();
    } catch (e) {
      if (mounted) setState(() => _error = _why(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _start() => _run(() async {
        final r = await _call('POST', '/start', {'password': _password.text}) as Map<String, dynamic>;
        if (!mounted) return;
        _setup = r;
        _go(_Step.scan);
      });

  void _showCodes(dynamic r) {
    if (!mounted) return;
    _codes = ((r as Map)['recovery_codes'] as List).cast<String>();
    _go(_Step.codes);
  }

  Future<void> _confirm() => _run(() async => _showCodes(await _call('POST', '/confirm', {'code': _code.text})));
  Future<void> _newCodes() => _run(() async => _showCodes(await _call('POST', '/codes', {'code': _code.text})));
  Future<void> _off() => _run(() async {
        await _call('POST', '/off', {'password': _password.text, 'code': _code.text});
        if (mounted) _go(_Step.status);
      });

  Widget _passwordField(VoidCallback done, {bool last = true}) => TvField(
        key: const ValueKey('password'),
        controller: _password,
        autofocus: true,
        obscureText: true,
        textInputAction: last ? TextInputAction.done : TextInputAction.next,
        decoration: InputDecoration(labelText: tr('Your password'), prefixIcon: Icon(Icons.lock_rounded, color: Pal.quiet)),
        onSubmitted: last ? (_) => done() : null,
      );

  Widget _codeField(String label, VoidCallback done, {bool focus = true}) => TvField(
        key: const ValueKey('code'),
        controller: _code,
        autofocus: focus,
        autocorrect: false,
        textCapitalization: TextCapitalization.characters,
        autofillHints: const [AutofillHints.oneTimeCode],
        decoration: InputDecoration(labelText: label, prefixIcon: const Icon(Icons.pin_rounded, color: Pal.quiet)),
        onSubmitted: (_) => done(),
      );

  Widget _buttons(String label, VoidCallback go) => Padding(
        padding: const EdgeInsets.only(top: 18),
        child: Row(mainAxisAlignment: MainAxisAlignment.end, children: [
          TextButton(onPressed: _busy ? null : () => _go(_Step.status), child: Text(tr('Cancel'))),
          const SizedBox(width: 8),
          FilledButton(onPressed: _busy ? null : go, child: Text(_busy ? tr('One moment…') : label)),
        ]),
      );

  Future<void> _copy(String text) async {
    await Clipboard.setData(ClipboardData(text: text));
    if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(tr('Copied'))));
  }

  @override
  Widget build(BuildContext context) => switch (_step) {
        _Step.status => _Page(
            key: ValueKey(_step),
            title: tr('Two-step sign-in'),
            text: tr('Signing in with your password also asks for a code from an authenticator app on your phone, so a stolen password isn’t enough. '
                'Devices that are signed in stay signed in.'),
            children: [
              if (_on == null && _error == null) const Center(child: Padding(padding: EdgeInsets.all(30), child: CircularProgressIndicator())),
              if (_on == false) FilledButton(onPressed: () => _go(_Step.password), child: Text(tr('Turn on'))),
              if (_on == true) ...[
                Row(children: [
                  const Icon(Icons.verified_user_rounded, color: Color(0xFF7BD88F)),
                  const SizedBox(width: 12),
                  Expanded(
                    child: Text(tr('On. {0} left.', [count(_left, 'recovery code')]),
                        style: TextStyle(fontSize: 16.5, fontWeight: FontWeight.w600, color: _left < 4 ? Pal.amber : null)),
                  ),
                ]),
                const SizedBox(height: 20),
                Wrap(spacing: 12, runSpacing: 12, children: [
                  OutlinedButton(onPressed: () => _go(_Step.newCodes), child: Text(tr('New recovery codes'))),
                  OutlinedButton(onPressed: () => _go(_Step.off), child: Text(tr('Turn off'))),
                ]),
              ],
              _errorText(_error),
            ],
          ),
        _Step.password => _Page(
            key: ValueKey(_step),
            back: () => _go(_Step.status),
            title: tr('Turn on two-step sign-in'),
            text: tr('You need an authenticator app on your phone, like Google Authenticator, Aegis or 1Password. First your Lunarwave password.'),
            children: [_passwordField(_start), _errorText(_error), _buttons(tr('Next'), _start)],
          ),
        _Step.scan => _Page(
            key: ValueKey(_step),
            back: () => _go(_Step.status),
            title: tr('Scan this with the app'),
            text: tr('In the authenticator app, add an account and scan the code. Then type the 6 digits it shows.'),
            children: [
              Center(child: _Qr((_setup!['qr'] as List).cast<String>())),
              const SizedBox(height: 16),
              Text(tr('Can’t scan it? Type this key in the app:'), textAlign: TextAlign.center, style: TextStyle(color: Pal.quiet, fontSize: 13.5)),
              const SizedBox(height: 4),
              SelectableText(_setup!['key'] as String, textAlign: TextAlign.center, style: const TextStyle(fontWeight: FontWeight.w600, letterSpacing: 0.6)),
              if (!Device.isTv)
                Wrap(alignment: WrapAlignment.center, children: [
                  TextButton(onPressed: () => _copy((_setup!['key'] as String).replaceAll(' ', '')), child: Text(tr('Copy the key'))),
                  if (Device.isPhone)
                    TextButton(
                      onPressed: () async {
                        var ok = false;
                        try {
                          ok = await launchUrl(Uri.parse(_setup!['uri'] as String), mode: LaunchMode.externalApplication);
                        } catch (_) {}
                        if (!ok && context.mounted) {
                          ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(tr('No authenticator app found on this phone.'))));
                        }
                      },
                      child: Text(tr('Open it on this phone')),
                    ),
                ]),
              const SizedBox(height: 16),
              _codeField(tr('The 6-digit code'), _confirm),
              _errorText(_error),
              _buttons(tr('Turn on'), _confirm),
            ],
          ),
        _Step.codes => _Page(
            key: ValueKey(_step),
            back: () => _go(_Step.status),
            title: tr('Your recovery codes'),
            text: tr('If you lose your phone, each of these signs you in once. Save them somewhere other than that phone. They are not shown again.'),
            children: [
              Container(
                padding: const EdgeInsets.symmetric(vertical: 20, horizontal: 12),
                decoration: BoxDecoration(color: Pal.glass, borderRadius: BorderRadius.circular(Pal.radius)),
                alignment: Alignment.center,
                // Two columns.
                constraints: const BoxConstraints(minWidth: double.infinity),
                child: SizedBox(width: 320, child: Wrap(alignment: WrapAlignment.center, spacing: 28, runSpacing: 12, children: [
                  for (final c in _codes)
                    SelectableText(c, style: const TextStyle(fontSize: 18, fontWeight: FontWeight.w600, letterSpacing: 1.2, fontFeatures: [FontFeature.tabularFigures()])),
                ])),
              ),
              const SizedBox(height: 18),
              Row(mainAxisAlignment: MainAxisAlignment.end, children: [
                if (!Device.isTv) ...[
                  OutlinedButton.icon(
                    onPressed: () => _copy(tr('Lunarwave recovery codes, each works once:\n{0}', [_codes.join('\n')])),
                    icon: const Icon(Icons.copy_rounded, size: 19),
                    label: Text(tr('Copy')),
                  ),
                  const SizedBox(width: 10),
                ],
                Flexible(child: FilledButton(autofocus: Device.isTv, onPressed: () => _go(_Step.status), child: Text(tr('I saved them')))),
              ]),
            ],
          ),
        _Step.newCodes => _Page(
            key: ValueKey(_step),
            back: () => _go(_Step.status),
            title: tr('New recovery codes'),
            text: tr('The old ones stop working.'),
            children: [_codeField(tr('Code from the app, or a recovery code'), _newCodes), _errorText(_error), _buttons(tr('Make new ones'), _newCodes)],
          ),
        _Step.off => _Page(
            key: ValueKey(_step),
            back: () => _go(_Step.status),
            title: tr('Turn off two-step sign-in'),
            text: tr('Your password alone signs in after this. To move to a new phone, turn it off here and on again.'),
            children: [
              _passwordField(_off, last: false),
              const SizedBox(height: 12),
              _codeField(tr('Code from the app, or a recovery code'), _off, focus: false),
              _errorText(_error),
              _buttons(tr('Turn off'), _off),
            ],
          ),
      };
}

/// A QR code from rows of '0' and '1', black on white so phones read it.
class _Qr extends StatelessWidget {
  final List<String> rows;
  const _Qr(this.rows);
  @override
  Widget build(BuildContext context) => Container(
        width: 232,
        height: 232,
        padding: const EdgeInsets.all(18),
        decoration: BoxDecoration(color: Colors.white, borderRadius: BorderRadius.circular(18)),
        child: CustomPaint(painter: _QrPainter(rows)),
      );
}

class _QrPainter extends CustomPainter {
  final List<String> rows;
  const _QrPainter(this.rows);

  @override
  void paint(Canvas canvas, Size size) {
    final n = rows.length, c = size.width / n;
    // One path without smoothing: no hairlines between the squares.
    final p = Path();
    for (var y = 0; y < n; y++) {
      for (var x = 0; x < n; x++) {
        if (rows[y][x] == '1') p.addRect(Rect.fromLTWH(x * c, y * c, c, c));
      }
    }
    canvas.drawPath(p, Paint()..isAntiAlias = false);
  }

  @override
  bool shouldRepaint(_QrPainter old) => old.rows != rows;
}

// ---------- signed-in devices ----------

class DevicesPage extends StatefulWidget {
  const DevicesPage({super.key});
  @override
  State<DevicesPage> createState() => _DevicesPageState();
}

class _DevicesPageState extends State<DevicesPage> {
  List<Map<String, dynamic>>? _list;
  bool _everyone = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) => _load());
  }

  Future<void> _load() async {
    final all = _everyone;
    try {
      final r = await callServer(SessionScope.read(context), 'GET', '/api/devices${all ? '?everyone=true' : ''}') as List;
      if (mounted && all == _everyone) {
        setState(() {
          _list = r.cast<Map<String, dynamic>>();
          _error = null;
        });
      }
    } catch (e) {
      if (mounted) setState(() => _error = _why(e));
    }
  }

  void _say(String t) {
    if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(t)));
  }

  Future<void> _signOut(Map<String, dynamic> d) async {
    try {
      await callServer(SessionScope.read(context), 'DELETE', '/api/devices/${d['id']}');
      _say(tr('{0} is signed out', [_name(d)]));
    } catch (e) {
      _say(_why(e));
    }
    if (mounted) await _load();
  }

  Future<void> _rename(Map<String, dynamic> d) async {
    final c = TextEditingController(text: _name(d));
    final n = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(tr('Name this device')),
        content: TvField(
          controller: c,
          autofocus: true,
          inputFormatters: [LengthLimitingTextInputFormatter(60)],
          decoration: InputDecoration(labelText: tr('Name'), hintText: tr('Kitchen TV')),
          onSubmitted: Device.isTv ? null : (v) => Navigator.pop(ctx, v),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx), child: Text(tr('Cancel'))),
          FilledButton(onPressed: () => Navigator.pop(ctx, c.text), child: Text(tr('Save'))),
        ],
      ),
    );
    if (n == null || n.trim().isEmpty || n.trim() == _name(d) || !mounted) return;
    try {
      await callServer(SessionScope.read(context), 'PUT', '/api/devices/${d['id']}', body: {'name': n.trim()});
    } catch (e) {
      _say(_why(e));
    }
    if (mounted) await _load();
  }

  Future<void> _others() async {
    final yes = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(tr('Sign out all your other devices?')),
        content: Text(tr('Only this one stays signed in. TVs and phones have to sign in again.')),
        actions: [
          TextButton(autofocus: true, onPressed: () => Navigator.pop(ctx, false), child: Text(tr('Cancel'))),
          FilledButton(onPressed: () => Navigator.pop(ctx, true), child: Text(tr('Sign them out'))),
        ],
      ),
    );
    if (yes != true || !mounted) return;
    try {
      final r = await callServer(SessionScope.read(context), 'POST', '/api/devices/sign-out-others') as Map;
      _say(tr('{0} signed out', [r['count']]));
    } catch (e) {
      _say(_why(e));
    }
    if (mounted) await _load();
  }

  static String _name(Map<String, dynamic> d) {
    final n = ((d['device'] as String?) ?? tr('A device')).replaceFirst(RegExp('^(Palantíri|Lunarwave) for '), '');
    return switch (n) { 'android' => 'Android', 'windows' => 'Windows PC', 'linux' => 'Linux computer', _ => n };
  }

  static IconData _icon(String n) {
    final l = n.toLowerCase();
    if (l.contains('tv') || l.contains('chromecast')) return Icons.tv_rounded;
    if (l.contains(' on ') || l.contains('browser')) return Icons.language_rounded;
    if (l.contains('pc') || l.contains('computer') || l == 'mac') return Icons.computer_rounded;
    return Icons.smartphone_rounded;
  }

  static String _ago(String? at) {
    final t = at == null ? null : DateTime.tryParse(at);
    if (t == null) return tr('some time ago');
    final d = DateTime.now().difference(t);
    if (d.inMinutes < 1) return tr('just now');
    if (d.inMinutes < 60) return tr('{0} min ago', [d.inMinutes]);
    if (d.inHours < 24) return tr('{0} h ago', [d.inHours]);
    return d.inDays == 1 ? 'yesterday' : tr('{0} days ago', [d.inDays]);
  }

  static String _facts(Map<String, dynamic> d) {
    final seen = d['last_seen'] as String?;
    final t = seen == null ? null : DateTime.tryParse(seen);
    return [
      if (t == null)
        tr('Not used since this list began')
      else if (DateTime.now().difference(t).inMinutes < 10)
        tr('Active now')
      else
        tr('Last used {0}', [_ago(seen)]),
      if (t != null && d['last_ip'] != null) d['home'] == true ? tr('at home') : tr('from {0}', [d['last_ip']]),
      tr('signed in {0}', [_ago(d['created_at'] as String?)]),
    ].join(' · ');
  }

  @override
  Widget build(BuildContext context) {
    final s = SessionScope.of(context);
    final list = _list;
    final others = list?.where((d) => d['current'] != true && d['user_id'] == s.user?.id).length ?? 0;
    return _Page(
      title: tr('Signed-in devices'),
      text: tr('Sign out anything you don’t recognise or no longer use. It has to sign in again after that.'),
      children: [
        if (s.user?.isAdmin ?? false)
          Padding(
            padding: const EdgeInsets.only(bottom: 16),
            child: Wrap(spacing: 10, children: [
              for (final (label, all) in [(tr('Yours'), false), (tr('Everyone’s'), true)])
                ChoiceChip(
                  label: Text(label),
                  selected: _everyone == all,
                  onSelected: (_) {
                    setState(() => _everyone = all);
                    _load();
                  },
                ),
            ]),
          ),
        if (list == null && _error == null) const Center(child: Padding(padding: EdgeInsets.all(30), child: CircularProgressIndicator())),
        _errorText(_error),
        for (final d in list ?? const <Map<String, dynamic>>[])
          Padding(
            padding: const EdgeInsets.only(bottom: 10),
            child: Container(
              padding: const EdgeInsets.fromLTRB(16, 14, 12, 14),
              decoration: BoxDecoration(color: Pal.glass, borderRadius: BorderRadius.circular(Pal.radius)),
              child: Row(children: [
                Icon(_icon(_name(d)), size: 24),
                const SizedBox(width: 16),
                Expanded(
                  child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                    Text(_everyone ? '${_name(d)} · ${d['person']}' : _name(d), style: const TextStyle(fontSize: 16.5, fontWeight: FontWeight.w600)),
                    const SizedBox(height: 3),
                    Text(_facts(d), style: const TextStyle(color: Pal.quiet, fontSize: 13.5)),
                  ]),
                ),
                const SizedBox(width: 10),
                IconButton(tooltip: tr('Rename {0}', [_name(d)]), onPressed: () => _rename(d), icon: const Icon(Icons.edit_rounded, size: 20, color: Pal.quiet)),
                if (d['current'] == true)
                  Padding(padding: EdgeInsets.only(right: 8), child: Text(tr('This one'), style: TextStyle(color: Pal.quiet, fontWeight: FontWeight.w600)))
                else
                  TextButton(onPressed: () => _signOut(d), child: Text(tr('Sign out'))),
              ]),
            ),
          ),
        if (others > 1)
          Padding(
            padding: const EdgeInsets.only(top: 8),
            child: OutlinedButton(onPressed: _others, child: Text(tr('Sign out all my other devices'))),
          ),
      ],
    );
  }
}
