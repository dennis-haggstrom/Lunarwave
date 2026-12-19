import 'package:material_ui/material_ui.dart';

import '../session.dart';
import 'stone.dart';
import 'theme.dart';

class SignInPage extends StatefulWidget {
  const SignInPage({super.key});

  @override
  State<SignInPage> createState() => _SignInPageState();
}

class _SignInPageState extends State<SignInPage> with SingleTickerProviderStateMixin {
  late final _server = TextEditingController(text: SessionScope.of(context).serverUrl);
  final _name = TextEditingController();
  final _password = TextEditingController();
  late final AnimationController _intro =
      AnimationController(vsync: this, duration: const Duration(milliseconds: 1400))..forward();
  bool _busy = false;
  bool _firstRun = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) => _checkServer());
  }

  @override
  void dispose() {
    _intro.dispose();
    _server.dispose();
    _name.dispose();
    _password.dispose();
    super.dispose();
  }

  Future<void> _checkServer() async {
    if (_server.text.trim().isEmpty) return;
    try {
      final info = await SessionScope.of(context).check(_server.text);
      if (mounted) setState(() => _firstRun = info.setupNeeded);
    } catch (_) {}
  }

  Future<void> _submit() async {
    final session = SessionScope.of(context);
    if (_server.text.trim().isEmpty || _name.text.trim().isEmpty || _password.text.isEmpty) {
      setState(() => _error = 'Fill in the server, your name and your password.');
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      if (!_firstRun) {
        final info = await session.check(_server.text);
        _firstRun = info.setupNeeded;
      }
      await session.signIn(_server.text, _name.text, _password.text, firstRun: _firstRun);
    } catch (e) {
      final msg = e.toString().replaceFirst(RegExp(r'^(AnyhowException|Exception)\(?'), '').replaceAll(RegExp(r'\)$'), '');
      if (mounted) setState(() => _error = msg.contains('reach') ? 'Could not reach that server.' : msg);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Animation<double> _step(double from) =>
      CurvedAnimation(parent: _intro, curve: Interval(from, (from + 0.5).clamp(0, 1), curve: Curves.easeOutCubic));

  Widget _rise(double from, Widget child) {
    final a = _step(from);
    return AnimatedBuilder(
      animation: a,
      builder: (context, c) => Opacity(
        opacity: a.value,
        child: Transform.translate(offset: Offset(0, 24 * (1 - a.value)), child: c),
      ),
      child: child,
    );
  }

  @override
  Widget build(BuildContext context) {
    final size = MediaQuery.sizeOf(context);
    final wide = size.width > 900 && size.width / size.height > 1.2;
    final stoneSize = wide ? (size.height * 0.42).clamp(180.0, 360.0) : (size.shortestSide * 0.42).clamp(140.0, 240.0);

    final stone = _rise(0, Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        PalantirStone(size: stoneSize),
        const SizedBox(height: 28),
        Wordmark(size: wide ? 40 : 30),
        const SizedBox(height: 10),
        const Text('Films, shows and live TV', style: TextStyle(color: Pal.quiet, fontSize: 15, letterSpacing: 0.4)),
      ],
    ));

    final form = ClipRRect(
      borderRadius: BorderRadius.circular(28),
      child: Container(
          width: 420,
          padding: const EdgeInsets.fromLTRB(32, 32, 32, 28),
          decoration: BoxDecoration(
            color: const Color(0x0FFFFFFF),
            borderRadius: BorderRadius.circular(28),
          ),
          child: AutofillGroup(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              mainAxisSize: MainAxisSize.min,
              children: [
                _rise(0.25, Text(
                  _firstRun ? 'Create the Keeper account' : 'Look into the stone',
                  style: const TextStyle(fontSize: 24, fontWeight: FontWeight.w600, letterSpacing: -0.3),
                )),
                const SizedBox(height: 6),
                _rise(0.3, Text(
                  _firstRun
                      ? 'This server is new. The first account looks after it.'
                      : 'Sign in to your Palantíri server.',
                  style: const TextStyle(color: Pal.quiet, fontSize: 14),
                )),
                const SizedBox(height: 26),
                _rise(0.35, Focus(
                  onFocusChange: (f) {
                    if (!f) _checkServer();
                  },
                  child: TextField(
                    controller: _server,
                    keyboardType: TextInputType.url,
                    textInputAction: TextInputAction.next,
                    decoration: const InputDecoration(labelText: 'Server', hintText: '192.168.1.10 or palantiri.example.com', prefixIcon: Icon(Icons.dns_rounded, color: Pal.quiet)),
                  ),
                )),
                const SizedBox(height: 14),
                _rise(0.4, TextField(
                  controller: _name,
                  autofillHints: const [AutofillHints.username],
                  textInputAction: TextInputAction.next,
                  decoration: const InputDecoration(labelText: 'Name', prefixIcon: Icon(Icons.person_rounded, color: Pal.quiet)),
                )),
                const SizedBox(height: 14),
                _rise(0.45, TextField(
                  controller: _password,
                  obscureText: true,
                  autofillHints: const [AutofillHints.password],
                  onSubmitted: (_) => _submit(),
                  decoration: const InputDecoration(labelText: 'Password', prefixIcon: Icon(Icons.lock_rounded, color: Pal.quiet)),
                )),
                AnimatedSize(
                  duration: const Duration(milliseconds: 250),
                  child: _error == null
                      ? const SizedBox(height: 22)
                      : Padding(
                          padding: const EdgeInsets.symmetric(vertical: 14),
                          child: Text(_error!, style: const TextStyle(color: Color(0xFFFF9E80), fontSize: 14)),
                        ),
                ),
                _rise(0.5, FilledButton(
                  onPressed: _busy ? null : _submit,
                  child: AnimatedSwitcher(
                    duration: const Duration(milliseconds: 200),
                    child: _busy
                        ? const SizedBox(width: 22, height: 22, child: CircularProgressIndicator(strokeWidth: 2.4, color: Colors.black))
                        : Text(_firstRun ? 'Create and sign in' : 'Sign in'),
                  ),
                )),
              ],
            ),
          ),
      ),
    );

    return Scaffold(
      body: Backdrop(
        child: SafeArea(
          child: Center(
            child: SingleChildScrollView(
              padding: const EdgeInsets.all(24),
              child: wide
                  ? Row(
                      mainAxisAlignment: MainAxisAlignment.center,
                      children: [stone, SizedBox(width: size.width * 0.08), form],
                    )
                  : Column(children: [stone, const SizedBox(height: 36), form]),
            ),
          ),
        ),
      ),
    );
  }
}
