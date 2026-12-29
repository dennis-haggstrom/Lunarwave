import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../session.dart';
import '../versions.dart';
import '../words.dart';
import 'film_page.dart';
import 'server_parts.dart';
import 'theme.dart';

Widget _sign(NewVersion v, double size) => switch (v.state) {
      'ready' => Icon(Icons.check_circle_rounded, size: size, color: good),
      'failed' || 'stuck' => Icon(Icons.error_outline_rounded, size: size, color: warm),
      'copying' => Icon(Icons.downloading_rounded, size: size, color: Pal.amber),
      'checking' => Icon(Icons.auto_fix_high_rounded, size: size, color: Pal.soft),
      _ => Icon(Icons.hourglass_top_rounded, size: size, color: Pal.soft),
    };

/// On a film's page: which version Play gives, and where the new one is.
/// Looks again by itself until the new one is ready.
class FilmVersion extends StatefulWidget {
  final int id;

  /// Another file than a moment ago: what the page says about it is old.
  final VoidCallback onChanged;
  const FilmVersion({required this.id, required this.onChanged, super.key});

  @override
  State<FilmVersion> createState() => _FilmVersionState();
}

class _FilmVersionState extends State<FilmVersion> {
  NewVersion? _v;
  Timer? _timer;
  bool _started = false;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_started) return;
    _started = true;
    _look();
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  Future<void> _look() async {
    final s = SessionScope.read(context);
    if (s.token == null) return;
    var away = false;
    if (ModalRoute.of(context)?.isCurrent ?? true) {
      try {
        final v = await NewVersion.film(s, widget.id);
        if (!mounted) return;
        final was = _v;
        // The page asked about the file before: that answer may be of the
        // old one, or of half the new one.
        final lately = v?.readyAt == null ? null : DateTime.tryParse(v!.readyAt!);
        final justReady = lately != null && DateTime.now().difference(lately) < const Duration(minutes: 15);
        if (was == null ? (v != null && (v.partial || v.state == 'checking' || justReady)) : was.state != v?.state) widget.onChanged();
        setState(() => _v = v);
      } catch (_) {
        // The server is away: what was shown stays, and it looks again.
        if (!mounted) return;
        away = true;
      }
    }
    if (away || (_v?.moving ?? false)) _timer = Timer(Duration(seconds: away ? 15 : 5), _look);
  }

  @override
  Widget build(BuildContext context) {
    final v = _v;
    return AnimatedSize(
      duration: const Duration(milliseconds: 220),
      curve: Curves.easeOutCubic,
      alignment: Alignment.topLeft,
      child: v == null ? const SizedBox.shrink() : VersionCard(v),
    );
  }
}

class VersionCard extends StatelessWidget {
  final NewVersion version;
  const VersionCard(this.version, {super.key});

  @override
  Widget build(BuildContext context) {
    final v = version;
    final detail = v.detail;
    return Padding(
      padding: const EdgeInsets.only(top: 14),
      child: Container(
        constraints: const BoxConstraints(maxWidth: 640),
        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
        decoration: BoxDecoration(color: const Color(0xCC1B1E2A), borderRadius: BorderRadius.circular(18)),
        child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Padding(padding: const EdgeInsets.only(top: 1), child: _sign(v, 20)),
          const SizedBox(width: 12),
          Flexible(
            child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
              Text(v.headline, style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w600, height: 1.3)),
              if (detail.isNotEmpty)
                Padding(padding: const EdgeInsets.only(top: 2), child: Text(detail, style: const TextStyle(fontSize: 13.5, height: 1.35, color: Pal.soft))),
              if (v.part != null) Padding(padding: const EdgeInsets.only(top: 9, bottom: 3), child: Bar(v.part!)),
            ]),
          ),
        ]),
      ),
    );
  }
}

/// One of them in a list; a film opens its page.
class VersionRow extends StatelessWidget {
  final NewVersion version;
  const VersionRow(this.version, {super.key});

  Future<void> _open(BuildContext context) async {
    try {
      final f = await SessionScope.read(context).film(version.id!);
      if (context.mounted) await Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => FilmPage(film: f)));
    } catch (e) {
      if (context.mounted) tell(context, why(e));
    }
  }

  @override
  Widget build(BuildContext context) {
    final v = version;
    final film = v.kind == 'movie' && v.id != null;
    return InkWell(
      borderRadius: BorderRadius.circular(12),
      onTap: film ? () => _open(context) : null,
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 9),
        child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Padding(padding: const EdgeInsets.only(top: 1), child: _sign(v, 19)),
          const SizedBox(width: 12),
          Expanded(
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Text(v.title, maxLines: 2, overflow: TextOverflow.ellipsis, style: const TextStyle(fontWeight: FontWeight.w600)),
              const SizedBox(height: 2),
              Quiet(v.line),
              if (v.part != null) Padding(padding: const EdgeInsets.only(top: 8), child: Bar(v.part!)),
            ]),
          ),
          if (film) const Icon(Icons.chevron_right_rounded, color: Pal.quiet),
        ]),
      ),
    );
  }
}

/// All of them: what is on its way first, then what came lately.
class NewVersionsPage extends StatefulWidget {
  const NewVersionsPage({super.key});

  @override
  State<NewVersionsPage> createState() => _NewVersionsPageState();
}

class _NewVersionsPageState extends State<NewVersionsPage> with ServerPolling {
  List<NewVersion>? _all;

  @override
  Future<void> load(Session s) async {
    final all = await NewVersion.all(s);
    if (mounted) setState(() => _all = all);
  }

  @override
  Widget build(BuildContext context) {
    final all = _all ?? const <NewVersion>[];
    Widget part(String title, Iterable<NewVersion> of) => Glass(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [CardTitle(title), for (final v in of) VersionRow(v)]),
        );
    final coming = all.where((v) => v.moving), ready = all.where((v) => v.ready), failed = all.where((v) => v.state == 'failed');
    return ServerShell(
      title: tr('New versions'),
      text: tr('Converted films and episodes, until the new one is in the library and checked.'),
      trouble: trouble,
      loading: _all == null,
      onRefresh: refresh,
      children: [
        if (all.isEmpty) Glass(child: Quiet(tr('Nothing new was converted lately.'))),
        if (coming.isNotEmpty) part(tr('On their way'), coming),
        if (ready.isNotEmpty) part(tr('Ready'), ready),
        if (failed.isNotEmpty) part(tr('Failed'), failed),
      ],
    );
  }
}
