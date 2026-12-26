import 'dart:async';
import 'dart:io' show IOException;

import 'package:material_ui/material_ui.dart';

import '../plain.dart';
import '../device.dart';
import '../session.dart';
import 'avatar.dart';
import '../mine.dart' show ServerError;
import 'theme.dart';
import '../words.dart';

/// "Who's watching?": big round faces for everyone on this device. Kids
/// profiles are bright; the Admin's device can pick anyone in the family.
class WhoIsWatching extends StatefulWidget {
  /// Shown as the app starts: someone has to be picked (with their PIN),
  /// also when it's the person who was here last.
  final bool start;
  const WhoIsWatching({this.start = false, super.key});

  static Future<void> open(BuildContext context, {bool start = false}) => Navigator.of(context).push(PageRouteBuilder(
        transitionDuration: const Duration(milliseconds: 350),
        pageBuilder: (_, _, _) => WhoIsWatching(start: start),
        transitionsBuilder: (_, a, _, child) => FadeTransition(
          opacity: a,
          child: ScaleTransition(scale: Tween(begin: 1.04, end: 1.0).animate(CurvedAnimation(parent: a, curve: Curves.easeOutCubic)), child: child),
        ),
      ));

  @override
  State<WhoIsWatching> createState() => _WhoIsWatchingState();
}

class _WhoIsWatchingState extends State<WhoIsWatching> {
  List<Map<String, dynamic>>? _people;
  Map<int, String> _avatars = const {};
  String? _error;
  int? _busy;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_people == null) {
      final s = SessionScope.of(context);
      // At the start nobody has been picked yet, so whoever was here last
      // needs their PIN again, on the server too.
      final t = s.token;
      (widget.start && t != null ? s.lockSignIn(t) : Future<void>.value()).then((_) => s.whoCanWatch()).then((p) {
        if (mounted) setState(() => _people = p);
      });
      loadAvatars(s).then((a) {
        if (mounted) setState(() => _avatars = a);
      });
    }
  }

  static const _colors = [Color(0xFF4E7BD9), Color(0xFFD9774E), Color(0xFF3FA36B), Color(0xFF9B59D0), Color(0xFFD94E7B), Color(0xFF2FA4B5)];
  static const _kid = [Color(0xFFFFC93C), Color(0xFFFF6F91), Color(0xFF6FD6FF)];

  Future<void> _pick(Map<String, dynamic> p) async {
    final s = SessionScope.of(context);
    setState(() {
      _busy = p['id'] as int;
      _error = null;
    });
    try {
      // Someone with a PIN (usually the Admin): ask it first.
      final same = p['id'] == s.user?.id;
      if (!same || widget.start) {
        String? t;
        try {
          t = await s.signInFor(p);
          if (await s.pinNeeded(t)) {
            if (!mounted) return;
            final ok = await askPin(context, s, p['name'] as String, t, who: p['id'] as int);
            if (!ok) {
              if (mounted) setState(() => _busy = null);
              return;
            }
          }
        } on ServerError catch (e) {
          throw Exception(e.reason);
        } on IOException {
          // Away from the server: whoever was here last keeps their
          // downloads; nobody else gets in unasked.
          if (!same) throw Exception(tr('Can’t reach the server to check the PIN. Try again when you are connected.'));
          t = null;
        } on TimeoutException {
          if (!same) throw Exception(tr('Can’t reach the server to check the PIN. Try again when you are connected.'));
          t = null;
        }
        if (t != null && (!same || t != s.token)) await s.becomeProfile(p, t);
      }
      if (mounted) Navigator.of(context).popUntil((r) => r.isFirst);
    } catch (e) {
      if (mounted) {
        setState(() {
          _busy = null;
          _error = plain(e);
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final s = SessionScope.of(context);
    final people = _people;
    final size = Device.isTv ? 120.0 : 104.0;
    final me = people?.where((p) => p['id'] == s.user?.id).firstOrNull;
    return PopScope(
      canPop: !widget.start,
      // Back at the start means "still me".
      onPopInvokedWithResult: (popped, _) {
        if (!popped && me != null && _busy == null) _pick(me);
      },
      child: Scaffold(
      backgroundColor: const Color(0xFF08090D),
      body: SafeArea(
        child: Center(
          child: SingleChildScrollView(
            padding: const EdgeInsets.all(28),
            child: Column(mainAxisSize: MainAxisSize.min, children: [
              Text(tr("Who's watching?"), style: TextStyle(fontFamily: 'Outfit', fontSize: 34, fontWeight: FontWeight.w600, letterSpacing: -0.8)),
              const SizedBox(height: 36),
              if (people == null)
                const SizedBox(height: size2, child: Center(child: CircularProgressIndicator()))
              else
                Wrap(spacing: 28, runSpacing: 28, alignment: WrapAlignment.center, children: [
                  for (final (i, p) in people.indexed)
                    _Face(
                      name: p['name'] as String,
                      avatar: _avatars[p['id']],
                      size: size,
                      kid: p['kid'] == true,
                      colors: p['kid'] == true ? _kid : [_colors[(p['id'] as int) % _colors.length]],
                      current: p['id'] == s.user?.id,
                      busy: _busy == p['id'],
                      autofocus: i == 0 || p['id'] == s.user?.id,
                      onTap: () => _pick(p),
                    ),
                ]),
              if (people != null && people.any((p) => p['keeper'] == true && p['pin'] == false) && people.length > 1) ...[
                const SizedBox(height: 24),
                Text(tr('An Admin here has no PIN, so anyone on this device can open their profile. Set one under Settings.'),
                    textAlign: TextAlign.center, style: TextStyle(color: Pal.quiet)),
              ],
              if (_error != null) ...[
                const SizedBox(height: 24),
                Text(_error!, style: const TextStyle(color: Pal.amber)),
              ],
              const SizedBox(height: 36),
              Row(mainAxisSize: MainAxisSize.min, children: [
                Switch(value: s.askWho, onChanged: (v) => setState(() => s.askWho = v)),
                const SizedBox(width: 10),
                Text(tr('Ask when the app starts'), style: TextStyle(color: Pal.quiet)),
              ]),
            ]),
          ),
        ),
      ),
    ));
  }

  static const size2 = 140.0;
}

class _Face extends StatefulWidget {
  final String name;
  final String? avatar;
  final double size;
  final bool kid;
  final bool current;
  final bool busy;
  final bool autofocus;
  final List<Color> colors;
  final VoidCallback onTap;
  const _Face({
    required this.name,
    this.avatar,
    required this.size,
    required this.kid,
    required this.current,
    required this.busy,
    required this.autofocus,
    required this.colors,
    required this.onTap,
  });

  @override
  State<_Face> createState() => _FaceState();
}

class _FaceState extends State<_Face> {
  bool _on = false;

  @override
  Widget build(BuildContext context) {
    final a = avatars[widget.avatar];
    final c = a != null ? [a.$2, a.$3] : widget.colors;
    return Semantics(container: true, button: true, selected: widget.current, label: [widget.name, if (widget.kid) tr('kids')].join(', '), child: FocusableActionDetector(
      autofocus: widget.autofocus && Device.isTv,
      onShowFocusHighlight: (v) => setState(() => _on = v),
      onShowHoverHighlight: (v) => setState(() => _on = v),
      actions: {ActivateIntent: CallbackAction<ActivateIntent>(onInvoke: (_) => widget.onTap())},
      mouseCursor: SystemMouseCursors.click,
      child: GestureDetector(
        onTap: widget.onTap,
        child: AnimatedScale(
          scale: _on ? 1.08 : 1,
          duration: const Duration(milliseconds: 180),
          curve: Curves.easeOutBack,
          child: ExcludeSemantics(child: SizedBox(
            width: widget.size + 20,
            child: Column(children: [
              Container(
                width: widget.size,
                height: widget.size,
                decoration: BoxDecoration(
                  shape: BoxShape.circle,
                  gradient: LinearGradient(
                    begin: Alignment.topLeft,
                    end: Alignment.bottomRight,
                    colors: c.length > 1 ? c : [c.first, Color.lerp(c.first, Colors.black, 0.45)!],
                  ),
                  border: Border.all(color: _on || widget.current ? Colors.white : Colors.transparent, width: 3),
                  boxShadow: [if (_on) BoxShadow(color: c.first.withValues(alpha: 0.5), blurRadius: 30)],
                ),
                alignment: Alignment.center,
                child: widget.busy
                    ? const SizedBox(width: 28, height: 28, child: CircularProgressIndicator(color: Colors.white, strokeWidth: 3))
                    : avatars[widget.avatar] != null
                        ? Icon(avatars[widget.avatar]!.$1, size: widget.size * 0.48, color: Colors.white)
                    : widget.kid
                        ? const Icon(Icons.auto_awesome_rounded, size: 46, color: Colors.white)
                        : Text(widget.name.isEmpty ? '?' : widget.name[0].toUpperCase(),
                            style: TextStyle(fontSize: widget.size * 0.42, fontWeight: FontWeight.w700, color: Colors.white)),
              ),
              const SizedBox(height: 12),
              Text(widget.name, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w600)),
              if (widget.kid) Text(tr('Kids'), style: TextStyle(color: Pal.quiet, fontSize: 12.5)),
            ]),
          )),
        ),
      ),
    ));
  }
}
