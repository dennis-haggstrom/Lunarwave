import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../plain.dart';
import '../mine.dart';
import '../rust/api/palantiri.dart';
import '../session.dart';
import 'screen_scale.dart';
import 'theme.dart';
import 'widgets.dart';
import '../words.dart';

// What the Admin's server pages share: words for sizes and times, cards,
// and a page that keeps itself fresh.

const good = Color(0xFF7FD99A);
const warm = Color(0xFFFF9E80);

String sizeText(num b) {
  const units = ['B', 'KB', 'MB', 'GB', 'TB', 'PB'];
  var v = b.toDouble();
  var i = 0;
  while (v.abs() >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return '${i > 2 ? decimal(v) : v.round()} ${units[i]}';
}

String spanText(num secs) {
  final s = secs.round();
  final d = s ~/ 86400, h = s % 86400 ~/ 3600, m = s % 3600 ~/ 60;
  if (d > 0) return '${count(d, 'day')} $h h';
  if (h > 0) return '$h h $m min';
  return m > 0 ? '$m min' : '$s s';
}

String agoText(String? at, [DateTime? now]) {
  final t = at == null ? null : DateTime.tryParse(at);
  if (t == null) return '';
  final d = (now ?? DateTime.now()).difference(t);
  if (d.inMinutes < 1) return tr('just now');
  if (d.inHours < 1) return tr('{0} min ago', [d.inMinutes]);
  if (d.inDays < 1) return tr('{0} h ago', [d.inHours]);
  return d.inDays == 1 ? tr('yesterday') : tr('{0} days ago', [d.inDays]);
}

String dayText(String at) {
  final t = DateTime.tryParse(at)?.toLocal();
  if (t == null) return '';
  final months = [tr('Jan'), tr('Feb'), tr('Mar'), tr('Apr'), tr('May'), tr('Jun'), tr('Jul'), tr('Aug'), tr('Sep'), tr('Oct'), tr('Nov'), tr('Dec')];
  return '${t.day} ${months[t.month - 1]} ${t.year}';
}

String fileName(String path) => path.split('/').last;

String why(Object e) => plain(e);

void tell(BuildContext context, String m) => ScaffoldMessenger.of(context)
  ..clearSnackBars()
  ..showSnackBar(SnackBar(content: Text(m)));

Future<bool> confirm(BuildContext context, {required String title, required String text, String? warning, required String yes, String? no}) async =>
    await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        backgroundColor: const Color(0xFF141418),
        title: Text(title),
        content: SingleChildScrollView(
          child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(text, style: const TextStyle(height: 1.4)),
            if (warning != null) ...[
              const SizedBox(height: 14),
              Text(warning, style: const TextStyle(color: warm, height: 1.4)),
            ],
          ]),
        ),
        actions: [
          TextButton(autofocus: true, onPressed: () => Navigator.pop(ctx, false), child: Text(no ?? tr('Cancel'))),
          FilledButton(onPressed: () => Navigator.pop(ctx, true), child: Text(yes)),
        ],
      ),
    ) ??
    false;

Future<void> showLog(BuildContext context, String title, String text) => showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      backgroundColor: const Color(0xFF141418),
      shape: const RoundedRectangleBorder(borderRadius: BorderRadius.vertical(top: Radius.circular(28))),
      builder: (ctx) => DraggableScrollableSheet(
        expand: false,
        initialChildSize: 0.7,
        maxChildSize: 0.95,
        builder: (ctx, scroll) => ListView(controller: scroll, padding: const EdgeInsets.fromLTRB(22, 24, 22, 32), children: [
          Text(title, style: const TextStyle(fontSize: 18, fontWeight: FontWeight.w700)),
          const SizedBox(height: 14),
          SelectableText(text.trim().isEmpty ? tr('No log yet.') : text, style: const TextStyle(color: Pal.quiet, fontSize: 12.5, height: 1.5)),
        ]),
      ),
    );

/// A page that asks the server again and again while it is on screen, and
/// rests while another page covers it or the phone is put away.
mixin ServerPolling<T extends StatefulWidget> on State<T> {
  Timer? _timer;
  bool _asking = false;
  bool _again = false;
  bool _started = false;

  /// The last call didn't get through (what was shown stays).
  String? trouble;

  Duration get every => const Duration(seconds: 5);

  /// Asks the server, and calls setState with the answer.
  Future<void> load(Session s);

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_started) return;
    _started = true;
    refresh();
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  bool get _seen {
    final life = WidgetsBinding.instance.lifecycleState;
    return (ModalRoute.of(context)?.isCurrent ?? true) && (life == null || life == AppLifecycleState.resumed || life == AppLifecycleState.inactive);
  }

  Future<void> refresh() async {
    if (_asking) {
      // Something changed while an answer was on its way: ask once more.
      _again = true;
      return;
    }
    _timer?.cancel();
    _asking = true;
    try {
      await load(SessionScope.read(context));
      if (mounted && trouble != null) setState(() => trouble = null);
    } catch (e) {
      if (mounted) setState(() => trouble = why(e));
    }
    _asking = false;
    if (!mounted) return;
    if (_again) {
      _again = false;
      return refresh();
    }
    _next();
  }

  void _next() => _timer = Timer(every, () {
        if (!mounted) return;
        _seen ? refresh() : _next();
      });

  /// Sends one order to the server, says how it went, and looks again.
  Future<bool> order(String method, String path, {Object? body, String? done, Duration timeout = const Duration(seconds: 30)}) async {
    try {
      await callServer(SessionScope.read(context), method, path, body: body, timeout: timeout);
      if (!mounted) return true;
      if (done != null) tell(context, done);
      await refresh();
      return true;
    } catch (e) {
      if (mounted) tell(context, why(e));
      return false;
    }
  }
}

/// Back arrow, title, and a list that can be pulled down to look again.
class ServerShell extends StatelessWidget {
  final String title;
  final String text;
  final String? trouble;
  final bool loading;
  final Future<void> Function() onRefresh;
  final List<Widget> children;
  final Widget? bottom;
  const ServerShell({
    required this.title,
    required this.text,
    required this.trouble,
    required this.loading,
    required this.onRefresh,
    required this.children,
    this.bottom,
    super.key,
  });

  @override
  Widget build(BuildContext context) {
    final side = MediaQuery.sizeOf(context).width > 760 ? 32.0 : 20.0;
    return Scaffold(
      backgroundColor: Pal.black,
      bottomNavigationBar: bottom,
      body: SafeArea(
        child: Center(
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 760),
            child: RefreshIndicator(
              onRefresh: onRefresh,
              color: Colors.black,
              backgroundColor: Colors.white,
              child: ListView(
                physics: const AlwaysScrollableScrollPhysics(),
                padding: EdgeInsets.fromLTRB(side, 16, side, 32),
                children: [
                  Align(
                    alignment: Alignment.centerLeft,
                    child: IconButton(tooltip: tr('Back'), onPressed: () => Navigator.of(context).pop(), icon: const Icon(Icons.arrow_back_rounded)),
                  ),
                  const SizedBox(height: 12),
                  Text(title, style: const TextStyle(fontFamily: 'Outfit', fontSize: 28, fontWeight: FontWeight.w600, letterSpacing: -0.4)),
                  const SizedBox(height: 4),
                  Text(text, style: const TextStyle(color: Pal.quiet, fontSize: 15, height: 1.4)),
                  const SizedBox(height: 20),
                  if (trouble != null)
                    Glass(child: Row(children: [
                      const Icon(Icons.cloud_off_rounded, color: warm, size: 20),
                      const SizedBox(width: 12),
                      Expanded(child: Text(tr('{0} Trying again…', [trouble]), style: const TextStyle(color: warm))),
                    ])),
                  if (loading && trouble == null)
                    const Padding(padding: EdgeInsets.all(48), child: Center(child: CircularProgressIndicator()))
                  else if (!loading)
                    ...children,
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class Glass extends StatelessWidget {
  final Widget child;
  final VoidCallback? onTap;
  final EdgeInsets padding;
  const Glass({required this.child, this.onTap, this.padding = const EdgeInsets.all(18), super.key});

  @override
  Widget build(BuildContext context) => Padding(
        padding: const EdgeInsets.only(bottom: 10),
        child: Material(
          color: Pal.panel,
          borderRadius: BorderRadius.circular(Pal.radius),
          clipBehavior: Clip.antiAlias,
          child: InkWell(onTap: onTap, focusColor: Pal.glassHigh, child: Padding(padding: padding, child: child)),
        ),
      );
}

class CardTitle extends StatelessWidget {
  final String text;
  final Widget? end;
  const CardTitle(this.text, {this.end, super.key});

  @override
  Widget build(BuildContext context) => Padding(
        padding: const EdgeInsets.only(bottom: 12),
        child: Row(children: [
          Expanded(child: Text(text, style: const TextStyle(fontSize: 16.5, fontWeight: FontWeight.w600))),
          ?end,
        ]),
      );
}

class Heading extends StatelessWidget {
  final String text;
  const Heading(this.text, {super.key});

  @override
  Widget build(BuildContext context) => Padding(
        padding: const EdgeInsets.fromLTRB(2, 18, 0, 12),
        child: Text(text, style: const TextStyle(fontFamily: 'Outfit', fontSize: 20, fontWeight: FontWeight.w600)),
      );
}

class Quiet extends StatelessWidget {
  final String text;
  const Quiet(this.text, {super.key});

  @override
  Widget build(BuildContext context) => Text(text, style: const TextStyle(color: Pal.quiet, fontSize: 13.5, height: 1.4));
}

/// A rounded bar, 0 to 1, that glides to its new length.
class Bar extends StatelessWidget {
  final double value;
  final Color? color;
  const Bar(this.value, {this.color, super.key});

  @override
  Widget build(BuildContext context) => ClipRRect(
        borderRadius: BorderRadius.circular(4),
        child: TweenAnimationBuilder<double>(
          tween: Tween(begin: 0, end: value.isFinite ? value.clamp(0, 1) : 0),
          duration: const Duration(milliseconds: 600),
          curve: Curves.easeOutCubic,
          builder: (_, v, _) => Container(
            height: 8,
            color: const Color(0xFF2A2E3D),
            alignment: Alignment.centerLeft,
            // The logo's colours; another colour when it has something to say.
            child: FractionallySizedBox(
              widthFactor: v,
              heightFactor: 1,
              child: DecoratedBox(
                decoration: FadeBox(
                  color: color,
                  gradient: color == null ? Pal.wave : null,
                  borderRadius: BorderRadius.circular(4),
                ),
              ),
            ),
          ),
        ),
      );
}

class ServerTile extends StatelessWidget {
  final IconData icon;
  final String title;
  final String text;
  final VoidCallback onTap;
  const ServerTile({required this.icon, required this.title, required this.text, required this.onTap, super.key});

  @override
  Widget build(BuildContext context) => Glass(
        onTap: onTap,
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
      );
}

class SmallPoster extends StatelessWidget {
  final String? url;
  const SmallPoster(this.url, {super.key});

  @override
  Widget build(BuildContext context) {
    const empty = ColoredBox(color: Pal.glassHigh);
    return ClipRRect(
      borderRadius: BorderRadius.circular(10),
      child: SizedBox(
        width: 46,
        height: 69,
        child: url == null ? empty : netImage('${serverBase(baseUrl: SessionScope.of(context).serverUrl)}$url', width: 120, fallback: empty),
      ),
    );
  }
}

/// Chips to choose one of a few, on one line that scrolls sideways.
class Choices<K> extends StatelessWidget {
  final Map<K, String> options;
  final K value;
  final ValueChanged<K> onPick;
  const Choices({required this.options, required this.value, required this.onPick, super.key});

  @override
  Widget build(BuildContext context) => Padding(
        padding: const EdgeInsets.only(bottom: 14),
        child: SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          child: Row(children: [
            for (final e in options.entries)
              Padding(
                padding: const EdgeInsets.only(right: 8),
                child: ChoiceChip(label: Text(e.value), selected: e.key == value, onSelected: (_) => onPick(e.key)),
              ),
          ]),
        ),
      );
}
