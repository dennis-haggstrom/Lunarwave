import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:cached_network_image/cached_network_image.dart';
import 'package:image_picker/image_picker.dart';
import 'package:material_ui/material_ui.dart';

import '../device.dart';
import '../mine.dart';
import '../rust/api/palantiri.dart';
import '../session.dart';
import '../updates.dart';
import 'theme.dart';
import 'widgets.dart';

const _areas = {
  'playback': 'Playing',
  'subtitles': 'Subtitles',
  'livetv': 'Live TV',
  'requests': 'Requests',
  'look': 'How it looks',
  'signin': 'Signing in',
  'other': 'Something else',
};

const _good = Color(0xFF7FD99A);
const _gold = Color(0xFFE8CF95);
const _warm = Color(0xFFFF9E80);

(String, Color) _stateName(String s) => switch (s) {
      'looking' => ('Being looked at', _gold),
      'fixed' => ('Fixed', _good),
      'question' => ('Needs an answer', _warm),
      'reopened' => ('Still broken', _warm),
      'wontfix' => ('Not a bug', Pal.quiet),
      'closed' => ('Closed', Pal.quiet),
      _ => ('Sent', Pal.quiet),
    };

bool _isOpen(Map<String, dynamic> b) => !const {'closed', 'fixed', 'wontfix'}.contains(b['state']);

const _maxPictures = 6;
const _maxBytes = 15 * 1024 * 1024;

/// The server's own words ({"error": "…"}) out of a failed call.
String _why(Object e) {
  if (e is HttpException) {
    try {
      final m = (jsonDecode(e.message) as Map<String, dynamic>)['error'] as String;
      if (m == 'not found') return 'The server doesn’t know bug reports yet: update it first.';
      return '${m[0].toUpperCase()}${m.substring(1)}.';
    } catch (_) {
      if (e.message.contains('404')) return 'The server doesn’t know bug reports yet: update it first.';
    }
  }
  return 'Can’t reach the server.';
}

/// Debugging: describe something that went wrong, add pictures, and see
/// what became of earlier reports (the Keeper sees everyone's).
class DebuggingPage extends StatefulWidget {
  const DebuggingPage({super.key});

  @override
  State<DebuggingPage> createState() => _DebuggingPageState();
}

class _DebuggingPageState extends State<DebuggingPage> {
  final _title = TextEditingController();
  final _details = TextEditingController();
  final List<Uint8List> _pictures = [];
  String _area = 'playback';
  bool _busy = false;
  String? _error;
  List<Map<String, dynamic>>? _reports;
  String? _listError;
  bool _showDone = false;

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void dispose() {
    _title.dispose();
    _details.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final l = (await callServer(SessionScope.read(context), 'GET', '/api/bugs') as List).cast<Map<String, dynamic>>();
      if (mounted) {
        setState(() {
          _reports = l;
          _listError = null;
        });
      }
    } catch (e) {
      if (mounted) setState(() => _listError = _why(e));
    }
  }

  void _tell(String m) => ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(m)));

  Future<void> _pick() async {
    try {
      // Smaller copies are plenty to see what is wrong, and go up fast.
      final files = await ImagePicker().pickMultiImage(
        maxWidth: Device.isPhone ? 2400 : null,
        maxHeight: Device.isPhone ? 2400 : null,
        imageQuality: Device.isPhone ? 88 : null,
      );
      for (final f in files) {
        if (_pictures.length >= _maxPictures) {
          if (mounted) _tell('A report can have $_maxPictures pictures.');
          break;
        }
        final b = await f.readAsBytes();
        if (!mounted) return;
        if (b.length > _maxBytes) {
          _tell('A picture can be up to 15 MB.');
          continue;
        }
        setState(() => _pictures.add(b));
      }
    } catch (_) {
      if (mounted) _tell('Couldn’t open that picture.');
    }
  }

  Future<void> _send() async {
    if (_title.text.trim().isEmpty) {
      setState(() => _error = 'Write what went wrong first.');
      return;
    }
    final s = SessionScope.read(context);
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final d = await Device.get();
      final r = await callServer(s, 'POST', '/api/bugs', body: {
        'title': _title.text,
        'details': _details.text,
        'area': _area,
        'device': '${d.model}${Device.isTv ? ' (TV)' : ''}',
        'app_build': 'app $appBuild${Device.lite ? ' lite' : ''}',
      }) as Map<String, dynamic>;
      var failed = 0;
      for (final p in _pictures) {
        if (!await _upload(s, r['id'] as int, p)) failed++;
      }
      if (!mounted) return;
      setState(() {
        _title.clear();
        _details.clear();
        _pictures.clear();
      });
      _tell(failed == 0 ? 'Report sent. Thank you!' : 'Report sent, but $failed of the pictures didn’t come through.');
      _load();
    } catch (e) {
      if (mounted) setState(() => _error = _why(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<bool> _upload(Session s, int id, Uint8List bytes) async {
    final c = HttpClient()..connectionTimeout = const Duration(seconds: 6);
    try {
      final req = await c.openUrl('POST', Uri.parse('${serverBase(baseUrl: s.serverUrl)}/api/bugs/$id/pictures'));
      req.headers.set(HttpHeaders.authorizationHeader, 'Bearer ${s.token}');
      req.headers.contentType = ContentType.binary;
      req.contentLength = bytes.length;
      req.add(bytes);
      final res = await req.close().timeout(const Duration(minutes: 2));
      await res.drain<void>();
      return res.statusCode < 300;
    } catch (_) {
      return false;
    } finally {
      c.close();
    }
  }

  Future<void> _act(Map<String, dynamic> b, String what) async {
    final s = SessionScope.read(context);
    final id = b['id'];
    Object? body;
    if (what == 'remove') {
      final ok = await showDialog<bool>(
        context: context,
        builder: (ctx) => AlertDialog(
          backgroundColor: const Color(0xFF141418),
          title: const Text('Delete this report?'),
          content: const Text('Its pictures go too.'),
          actions: [
            TextButton(autofocus: true, onPressed: () => Navigator.pop(ctx, false), child: const Text('Keep it')),
            FilledButton(onPressed: () => Navigator.pop(ctx, true), child: const Text('Delete')),
          ],
        ),
      );
      if (ok != true) return;
    } else if (what != 'close') {
      final text = await showDialog<String>(context: context, builder: (_) => _WordsDialog(reopen: what == 'reopen'));
      if (text == null || (what == 'comments' && text.trim().isEmpty)) return;
      body = {'text': text};
    }
    try {
      await callServer(s, what == 'remove' ? 'DELETE' : 'POST', '/api/bugs/$id${what == 'remove' ? '' : '/$what'}', body: body);
      if (mounted) _load();
    } catch (e) {
      if (mounted) _tell(_why(e));
    }
  }

  @override
  Widget build(BuildContext context) {
    final s = SessionScope.of(context);
    final wide = MediaQuery.sizeOf(context).width > 760;
    final all = _reports ?? const [];
    final open = [for (final b in all) if (_isOpen(b)) b];
    final done = [for (final b in all) if (!_isOpen(b)) b];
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
              const Text('Debugging', style: TextStyle(fontSize: 28, fontWeight: FontWeight.w700, letterSpacing: -0.4)),
              const SizedBox(height: 4),
              const Text('Tell what went wrong, and it gets looked at.', style: TextStyle(color: Pal.quiet, fontSize: 15)),
              const SizedBox(height: 22),
              TvField(
                controller: _title,
                textCapitalization: TextCapitalization.sentences,
                textInputAction: TextInputAction.next,
                decoration: const InputDecoration(labelText: 'What went wrong?'),
              ),
              const SizedBox(height: 16),
              Wrap(spacing: 8, runSpacing: 8, children: [
                for (final a in _areas.entries)
                  ChoiceChip(label: Text(a.value), selected: _area == a.key, onSelected: (_) => setState(() => _area = a.key)),
              ]),
              const SizedBox(height: 16),
              TvField(
                controller: _details,
                textCapitalization: TextCapitalization.sentences,
                minLines: 4,
                maxLines: 10,
                decoration: const InputDecoration(
                  labelText: 'Tell more: which film, what you pressed, what happened',
                  alignLabelWithHint: true,
                ),
              ),
              const SizedBox(height: 16),
              if (Device.isTv)
                const Text('To add pictures, send the report from your phone or the web page.',
                    style: TextStyle(color: Pal.quiet, fontSize: 13.5))
              else
                Wrap(spacing: 10, runSpacing: 10, crossAxisAlignment: WrapCrossAlignment.center, children: [
                  for (final p in _pictures)
                    _Shot(
                      image: Image.memory(p, fit: BoxFit.cover, cacheWidth: 320, errorBuilder: (_, _, _) => const Icon(Icons.image_outlined)),
                      tooltip: 'Remove this picture',
                      remove: true,
                      onTap: () => setState(() => _pictures.remove(p)),
                    ),
                  if (_pictures.length < _maxPictures)
                    OutlinedButton.icon(
                      onPressed: _busy ? null : _pick,
                      icon: const Icon(Icons.add_photo_alternate_outlined),
                      label: const Text('Add pictures'),
                    ),
                ]),
              if (_error != null) ...[
                const SizedBox(height: 12),
                Text(_error!, style: const TextStyle(color: _warm, fontSize: 14)),
              ],
              const SizedBox(height: 18),
              FilledButton(onPressed: _busy ? null : _send, child: Text(_busy ? 'Sending…' : 'Send report')),
              const SizedBox(height: 34),
              Text(s.user?.isAdmin ?? false ? 'All reports' : 'Your reports',
                  style: const TextStyle(fontSize: 20, fontWeight: FontWeight.w700)),
              const SizedBox(height: 12),
              if (_listError != null)
                Text(_listError!, style: const TextStyle(color: Pal.quiet))
              else if (_reports != null && open.isEmpty)
                const Text('Nothing open.', style: TextStyle(color: Pal.quiet)),
              for (final b in open) _ReportCard(b, session: s, onAct: (w) => _act(b, w)),
              if (done.isNotEmpty) ...[
                const SizedBox(height: 6),
                Align(
                  alignment: Alignment.centerLeft,
                  child: TextButton.icon(
                    onPressed: () => setState(() => _showDone = !_showDone),
                    icon: Icon(_showDone ? Icons.expand_less_rounded : Icons.expand_more_rounded),
                    label: Text('Fixed and closed (${done.length})'),
                  ),
                ),
                if (_showDone)
                  for (final b in done) _ReportCard(b, session: s, onAct: (w) => _act(b, w)),
              ],
            ]),
          ),
        ),
      ),
    );
  }
}

class _WordsDialog extends StatefulWidget {
  final bool reopen;
  const _WordsDialog({required this.reopen});

  @override
  State<_WordsDialog> createState() => _WordsDialogState();
}

class _WordsDialogState extends State<_WordsDialog> {
  final _c = TextEditingController();

  @override
  void dispose() {
    _c.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
        backgroundColor: const Color(0xFF141418),
        title: Text(widget.reopen ? 'What is still wrong?' : 'Add to the report'),
        content: SizedBox(
          width: 460,
          child: TvField(
            controller: _c,
            autofocus: true,
            minLines: 3,
            maxLines: 8,
            textCapitalization: TextCapitalization.sentences,
            decoration: const InputDecoration(hintText: 'Write here'),
          ),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
          FilledButton(onPressed: () => Navigator.pop(context, _c.text), child: const Text('Send')),
        ],
      );
}

class _Shot extends StatelessWidget {
  final Widget image;
  final String tooltip;
  final bool remove;
  final VoidCallback onTap;
  const _Shot({required this.image, required this.tooltip, required this.onTap, this.remove = false});

  @override
  Widget build(BuildContext context) => Tooltip(
        message: tooltip,
        child: SizedBox(
          width: 104,
          height: 76,
          child: Material(
            color: Pal.glassHigh,
            borderRadius: BorderRadius.circular(14),
            clipBehavior: Clip.antiAlias,
            child: Stack(fit: StackFit.expand, children: [
              image,
              Material(type: MaterialType.transparency, child: InkWell(onTap: onTap, focusColor: const Color(0x66FFFFFF))),
              if (remove)
                const Positioned(
                  right: 5,
                  top: 5,
                  child: IgnorePointer(
                    child: CircleAvatar(radius: 11, backgroundColor: Color(0xB3000000), child: Icon(Icons.close_rounded, size: 14, color: Colors.white)),
                  ),
                ),
            ]),
          ),
        ),
      );
}

class _ReportCard extends StatelessWidget {
  final Map<String, dynamic> b;
  final Session session;
  final void Function(String what) onAct;
  const _ReportCard(this.b, {required this.session, required this.onAct});

  static String _when(String at) {
    final t = DateTime.tryParse(at)?.toLocal();
    if (t == null) return '';
    String two(int n) => '$n'.padLeft(2, '0');
    return '${t.year}-${two(t.month)}-${two(t.day)} ${two(t.hour)}:${two(t.minute)}';
  }

  @override
  Widget build(BuildContext context) {
    final (state, colour) = _stateName(b['state'] as String);
    final base = '${serverBase(baseUrl: session.serverUrl)}/api/bugs/${b['id']}/pictures';
    final headers = {'Authorization': 'Bearer ${session.token}'};
    Widget picture(String n, BoxFit fit) => CachedNetworkImage(
          imageUrl: '$base/$n',
          httpHeaders: headers,
          fit: fit,
          errorWidget: (_, _, _) => const Icon(Icons.broken_image_outlined, color: Pal.quiet),
        );
    final facts = [
      '#${b['id']}',
      b['mine'] == true ? 'You' : b['user_name'] as String,
      _when(b['created_at'] as String),
      _areas[b['area']] ?? '',
      b['device'] as String,
      b['app_build'] as String,
    ].where((x) => x.isNotEmpty).join(' · ');
    return Padding(
      padding: const EdgeInsets.only(bottom: 10),
      child: Material(
        color: Pal.glass,
        borderRadius: BorderRadius.circular(Pal.radius),
        child: Padding(
          padding: const EdgeInsets.fromLTRB(18, 16, 18, 10),
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Expanded(child: Text(b['title'] as String, style: const TextStyle(fontSize: 16.5, fontWeight: FontWeight.w600))),
              const SizedBox(width: 12),
              Text(state, style: TextStyle(color: colour, fontSize: 13.5, fontWeight: FontWeight.w600)),
            ]),
            const SizedBox(height: 4),
            Text(facts, style: const TextStyle(color: Pal.quiet, fontSize: 13)),
            if ((b['details'] as String).isNotEmpty) ...[
              const SizedBox(height: 10),
              Text(b['details'] as String, style: const TextStyle(fontSize: 14.5, height: 1.4)),
            ],
            if ((b['pictures'] as List).isNotEmpty) ...[
              const SizedBox(height: 12),
              Wrap(spacing: 8, runSpacing: 8, children: [
                for (final n in (b['pictures'] as List).cast<String>())
                  _Shot(
                    image: picture(n, BoxFit.cover),
                    tooltip: 'Show it bigger',
                    onTap: () => showDialog<void>(
                      context: context,
                      builder: (ctx) => GestureDetector(
                        onTap: () => Navigator.pop(ctx),
                        child: InteractiveViewer(maxScale: 6, child: Center(child: picture(n, BoxFit.contain))),
                      ),
                    ),
                  ),
              ]),
            ],
            if (b['note'] != null) ...[
              const SizedBox(height: 12),
              Container(
                width: double.infinity,
                padding: const EdgeInsets.all(14),
                decoration: BoxDecoration(color: Pal.glassHigh, borderRadius: BorderRadius.circular(14)),
                child: Text(b['note'] as String, style: const TextStyle(fontSize: 14, height: 1.4)),
              ),
            ],
            for (final c in (b['comments'] as List).cast<Map<String, dynamic>>()) ...[
              const SizedBox(height: 10),
              Text.rich(TextSpan(children: [
                TextSpan(text: '${c['user_name']}: ', style: const TextStyle(color: Pal.quiet)),
                TextSpan(text: c['text'] as String),
              ], style: const TextStyle(fontSize: 14, height: 1.4))),
            ],
            const SizedBox(height: 6),
            Wrap(spacing: 4, children: [
              if (_isOpen(b)) ...[
                TextButton(onPressed: () => onAct('comments'), child: const Text('Add something')),
                TextButton(onPressed: () => onAct('close'), child: const Text('It works now')),
              ] else
                TextButton(onPressed: () => onAct('reopen'), child: const Text('Still broken')),
              TextButton(onPressed: () => onAct('remove'), child: const Text('Delete', style: TextStyle(color: _warm))),
            ]),
          ]),
        ),
      ),
    );
  }
}
