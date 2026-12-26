import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../plain.dart';
import '../device.dart';
import '../mine.dart';
import '../pin_finger.dart';
import '../session.dart';
import 'theme.dart';
import '../words.dart';

/// Profile pictures: an emblem on its own colours. The name is what the
/// server keeps (users.avatar).
const avatars = <String, (IconData, Color, Color)>{
  'ember': (Icons.local_fire_department_rounded, Color(0xFFFF8A3D), Color(0xFF8C1C0B)),
  'tree': (Icons.park_rounded, Color(0xFF63C27A), Color(0xFF14462A)),
  'peak': (Icons.landscape_rounded, Color(0xFF9DB4D6), Color(0xFF2A3A5C)),
  'ship': (Icons.sailing_rounded, Color(0xFF4FB3D9), Color(0xFF0D3B5C)),
  'tower': (Icons.castle_rounded, Color(0xFFB6A6D9), Color(0xFF3A2A5C)),
  'moon': (Icons.bedtime_rounded, Color(0xFFE8CF95), Color(0xFF3B3320)),
  'sun': (Icons.wb_sunny_rounded, Color(0xFFFFD34D), Color(0xFFB0560B)),
  'stars': (Icons.auto_awesome_rounded, Color(0xFFFF6F91), Color(0xFF5C1A3B)),
  'shield': (Icons.shield_rounded, Color(0xFFC9A35A), Color(0xFF4A3410)),
  'gem': (Icons.diamond_rounded, Color(0xFF6FD6FF), Color(0xFF1B4E6B)),
  'leaf': (Icons.eco_rounded, Color(0xFFA6D96A), Color(0xFF2E4A10)),
  'paw': (Icons.pets_rounded, Color(0xFFD9A26A), Color(0xFF4A2A10)),
  'wave': (Icons.water_rounded, Color(0xFF3FA3A3), Color(0xFF0B3333)),
  'bolt': (Icons.bolt_rounded, Color(0xFFFFE066), Color(0xFF5C4A0B)),
  'music': (Icons.music_note_rounded, Color(0xFFD94E7B), Color(0xFF4A0B24)),
  'rocket': (Icons.rocket_launch_rounded, Color(0xFF9B59D0), Color(0xFF2A0B4A)),
};

/// A round face: the picture when one is chosen, else the first letter.
class Avatar extends StatelessWidget {
  final String name;
  final String? avatar;
  final double size;
  final List<Color> fallback;
  const Avatar({required this.name, this.avatar, this.size = 48, this.fallback = const [Color(0xFF4E7BD9)], super.key});

  @override
  Widget build(BuildContext context) {
    final a = avatars[avatar];
    final colors = a != null
        ? [a.$2, a.$3]
        : fallback.length > 1
            ? fallback
            : [fallback.first, Color.lerp(fallback.first, Colors.black, 0.45)!];
    return Container(
      width: size,
      height: size,
      decoration: BoxDecoration(
        shape: BoxShape.circle,
        gradient: LinearGradient(begin: Alignment.topLeft, end: Alignment.bottomRight, colors: colors),
      ),
      alignment: Alignment.center,
      child: a != null
          ? Icon(a.$1, size: size * 0.5, color: Colors.white)
          : Text(name.isEmpty ? '?' : name[0].toUpperCase(),
              style: TextStyle(fontSize: size * 0.42, fontWeight: FontWeight.w700, color: Colors.white)),
    );
  }
}

/// Everyone's picture, {user id: name}.
Future<Map<int, String>> loadAvatars(Session s) async {
  try {
    final m = await callServer(s, 'GET', '/api/avatars') as Map<String, dynamic>;
    return {for (final e in m.entries) int.parse(e.key): e.value as String};
  } catch (_) {
    return {};
  }
}

/// Settings: pick your picture. Returns the new name ('' = the letter).
Future<String?> pickAvatar(BuildContext context, String name, String? current) => showDialog<String>(
      context: context,
      builder: (context) => AlertDialog(
        scrollable: true,
        title: Text(tr('Your picture')),
        content: SizedBox(
          width: 420,
          child: Wrap(alignment: WrapAlignment.center, spacing: 10, runSpacing: 12, children: [
            _Pick(label: tr('Your first letter'), onTap: () => Navigator.pop(context, ''), selected: current == null, child: Avatar(name: name, size: 64)),
            for (final k in avatars.keys)
              _Pick(label: k, onTap: () => Navigator.pop(context, k), selected: current == k, child: Avatar(name: name, avatar: k, size: 64)),
          ]),
        ),
      ),
    );

class _Pick extends StatefulWidget {
  final Widget child;
  final bool selected;
  final String label;
  final VoidCallback onTap;
  const _Pick({required this.label, required this.child, required this.selected, required this.onTap});
  @override
  State<_Pick> createState() => _PickState();
}

class _PickState extends State<_Pick> {
  bool _on = false;
  @override
  Widget build(BuildContext context) => Semantics(container: true, button: true, selected: widget.selected, label: widget.label, child: FocusableActionDetector(
        autofocus: widget.selected && Device.isTv,
        onShowFocusHighlight: (v) => setState(() => _on = v),
        onShowHoverHighlight: (v) => setState(() => _on = v),
        mouseCursor: SystemMouseCursors.click,
        actions: {ActivateIntent: CallbackAction<ActivateIntent>(onInvoke: (_) => widget.onTap())},
        child: GestureDetector(
          onTap: widget.onTap,
          child: AnimatedScale(
            scale: _on ? 1.1 : 1,
            duration: const Duration(milliseconds: 150),
            child: Container(
              padding: const EdgeInsets.all(3),
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                border: Border.all(color: _on || widget.selected ? Colors.white : Colors.transparent, width: 2.5),
              ),
              child: ExcludeSemantics(child: widget.child),
            ),
          ),
        ),
      ));
}

/// Four digits, asked before switching to someone who set a PIN. True when
/// the server says it's right.
Future<bool> askPin(BuildContext context, Session s, String name, String token, {int? who}) async {
  final ok = await showDialog<bool>(context: context, builder: (_) => _PinDialog(session: s, name: name, token: token, who: who));
  return ok == true;
}

class _PinDialog extends StatefulWidget {
  final Session session;
  final String name;
  final String token;
  /// The person's id; with it a finger can do instead of the PIN.
  final int? who;
  const _PinDialog({required this.session, required this.name, required this.token, this.who});
  @override
  State<_PinDialog> createState() => _PinDialogState();
}

class _PinDialogState extends State<_PinDialog> {
  String _pin = '';
  String? _error;
  bool _busy = false;
  /// This phone can read fingers, and this person wants to use theirs.
  bool _canFinger = false, _finger = false;

  @override
  void initState() {
    super.initState();
    _useFinger();
  }

  Future<void> _useFinger() async {
    final who = widget.who;
    if (who == null) return;
    final (can, has) = await PinFinger.state(who);
    if (!mounted || !can) return;
    setState(() {
      _canFinger = true;
      _finger = has;
    });
    if (!has) return;
    final pin = await PinFinger.read(who, widget.name);
    if (pin == null || !mounted) {
      // Android may have thrown it away (a new finger on the phone).
      final still = (await PinFinger.state(who)).$2;
      if (mounted) setState(() => _finger = still);
      return;
    }
    setState(() => _busy = true);
    try {
      await callServer(widget.session, 'POST', '/api/me/pin/check', body: {'pin': pin}, token: widget.token);
      if (mounted) Navigator.pop(context, true);
    } catch (e) {
      // The PIN was changed: this one is no use any more.
      if (e is ServerError && e.status < 500 && e.status != 429) await PinFinger.forget(who);
      if (mounted) {
        setState(() {
          _busy = false;
          _finger = false;
          _error = plain(e);
        });
      }
    }
  }

  Future<void> _right() async {
    final who = widget.who;
    if (who != null && _canFinger) {
      final had = (await PinFinger.state(who)).$2;
      if (_finger && !had) await PinFinger.save(who, widget.name, _pin);
      if (!_finger && had) await PinFinger.forget(who);
    }
    if (mounted) Navigator.pop(context, true);
  }

  Future<void> _add(String d) async {
    if (_busy || _pin.length >= 4) return;
    setState(() {
      _pin += d;
      _error = null;
    });
    if (_pin.length < 4) return;
    setState(() => _busy = true);
    try {
      await callServer(widget.session, 'POST', '/api/me/pin/check', body: {'pin': _pin}, token: widget.token);
      await _right();
    } catch (e) {
      if (mounted) {
        setState(() {
          _busy = false;
          _pin = '';
          // Also "too many tries, wait 15 minutes".
          _error = plain(e);
        });
      }
    }
  }

  void _back() {
    if (_pin.isNotEmpty) setState(() => _pin = _pin.substring(0, _pin.length - 1));
  }

  @override
  Widget build(BuildContext context) {
    Widget key(String d) => Padding(
          padding: const EdgeInsets.all(5),
          child: SizedBox(
            width: 64,
            height: 54,
            child: OutlinedButton(
              autofocus: d == '1',
              onPressed: () => _add(d),
              child: Text(d, style: const TextStyle(fontFamily: 'Outfit', fontSize: 20, fontWeight: FontWeight.w600)),
            ),
          ),
        );
    return Focus(
      // Keyboards and the remote's number keys type the digits too.
      onKeyEvent: (_, e) {
        if (e is! KeyDownEvent) return KeyEventResult.ignored;
        final c = e.character;
        if (c != null && RegExp(r'^[0-9]$').hasMatch(c)) {
          _add(c);
          return KeyEventResult.handled;
        }
        if (e.logicalKey == LogicalKeyboardKey.backspace) {
          _back();
          return KeyEventResult.handled;
        }
        return KeyEventResult.ignored;
      },
      child: AlertDialog(
        scrollable: true,
        title: Text(tr('PIN for {0}', [widget.name])),
        content: Column(mainAxisSize: MainAxisSize.min, children: [
          Semantics(container: true, liveRegion: true, label: tr('{0} of 4 digits', [_pin.length]), child: Row(mainAxisSize: MainAxisSize.min, children: [
            for (var i = 0; i < 4; i++)
              Container(
                margin: const EdgeInsets.all(7),
                width: 16,
                height: 16,
                decoration: BoxDecoration(shape: BoxShape.circle, color: i < _pin.length ? Colors.white : const Color(0x33FFFFFF)),
              ),
          ])),
          ConstrainedBox(
              constraints: const BoxConstraints(minHeight: 22, maxWidth: 260),
              child: Semantics(liveRegion: true, child: Text(_error ?? '', textAlign: TextAlign.center, style: const TextStyle(color: Pal.amber)))),
          for (final row in const [
            ['1', '2', '3'],
            ['4', '5', '6'],
            ['7', '8', '9'],
          ])
            Row(mainAxisSize: MainAxisSize.min, children: [for (final d in row) key(d)]),
          Row(mainAxisSize: MainAxisSize.min, children: [
            const SizedBox(width: 74),
            key('0'),
            Padding(
              padding: const EdgeInsets.all(5),
              child: SizedBox(width: 64, height: 54, child: IconButton(tooltip: tr('Erase'), onPressed: _back, icon: const Icon(Icons.backspace_outlined))),
            ),
          ]),
          if (_canFinger)
            ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 280),
              child: CheckboxListTile(
                value: _finger,
                onChanged: _busy ? null : (v) => setState(() => _finger = v ?? false),
                contentPadding: EdgeInsets.zero,
                controlAffinity: ListTileControlAffinity.leading,
                title: Text(tr('Use my finger next time')),
                subtitle: Text(tr('Everyone whose finger opens this phone can then open {0} too.', [widget.name]), style: const TextStyle(color: Pal.quiet, fontSize: 12.5)),
              ),
            ),
        ]),
        actions: [TextButton(onPressed: () => Navigator.pop(context, false), child: Text(tr('Cancel')))],
      ),
    );
  }
}
