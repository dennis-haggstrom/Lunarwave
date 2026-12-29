import 'dart:math' as math;
import '../plain.dart';
import 'widgets.dart';
import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../device.dart';
import '../rust/api/palantiri.dart' show SignInCodeView;

import '../session.dart';
import 'wave.dart';
import 'theme.dart';
import '../words.dart';

class SignInPage extends StatefulWidget {
  const SignInPage({super.key});

  @override
  State<SignInPage> createState() => _SignInPageState();
}

class _SignInPageState extends State<SignInPage> with SingleTickerProviderStateMixin {
  late final _server = TextEditingController(text: SessionScope.of(context).serverUrl);
  final _name = TextEditingController();
  final _password = TextEditingController();
  final _twoStep = TextEditingController();
  late final AnimationController _intro =
      AnimationController(vsync: this, duration: const Duration(milliseconds: 1400))..forward();
  bool _busy = false;
  bool _firstRun = false;
  String? _error;

  /// The password was right; the account wants a code too.
  bool _needCode = false;
  int _codeTries = 0;

  /// Signing in with a code typed on another device (easiest on a TV).
  bool _codeMode = false;
  SignInCodeView? _code;
  DateTime? _codeEnds;
  Timer? _poll;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) async {
      await _checkServer();
      final d = await Device.get();
      if (mounted && d.tv && !_firstRun && _server.text.trim().isNotEmpty) _startCode();
    });
  }

  Future<void> _startCode() async {
    final session = SessionScope.read(context);
    if (_server.text.trim().isEmpty) {
      setState(() => _error = tr('Fill in the server first.'));
      return;
    }
    _poll?.cancel();
    setState(() {
      _codeMode = true;
      _code = null;
      _error = null;
    });
    try {
      final c = await session.startSignInCode(_server.text);
      if (!mounted) return;
      setState(() {
        _code = c;
        _codeEnds = DateTime.now().add(Duration(seconds: c.expiresIn));
      });
      _poll = Timer.periodic(const Duration(seconds: 2), (_) => _checkCode());
    } catch (e) {
      if (!mounted || !_codeMode) return;
      setState(() => _error = _why(e));
      // The TV may have started before its network or the server.
      _poll?.cancel();
      _poll = Timer(const Duration(seconds: 10), () {
        if (mounted && _codeMode) _startCode();
      });
    }
  }

  /// Here the address may be wrong too.
  static String _why(Object e) {
    final m = plain(e);
    return m == unreachable ? tr('Can’t reach that server. Check the address and your connection, then try again.') : m;
  }

  Future<void> _checkCode() async {
    final c = _code;
    if (c == null) return;
    if (_codeEnds != null && DateTime.now().isAfter(_codeEnds!)) {
      _startCode();
      return;
    }
    try {
      final done = await SessionScope.read(context).pollSignInCode(_server.text, c.secret);
      if (done) _poll?.cancel();
    } catch (e) {
      // Someone may just be typing the code: a short break changes nothing.
      if (plain(e) == unreachable) return;
      // Ran out or the server restarted: get a fresh code.
      if (mounted && _codeMode) _startCode();
    }
  }

  void _stopCode() {
    _poll?.cancel();
    setState(() {
      _codeMode = false;
      _code = null;
      _error = null;
    });
  }

  @override
  void dispose() {
    _poll?.cancel();
    _intro.dispose();
    _server.dispose();
    _name.dispose();
    _password.dispose();
    _twoStep.dispose();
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
      setState(() => _error = tr('Fill in the server, your name and your password.'));
      return;
    }
    if (_needCode && _twoStep.text.trim().isEmpty) {
      setState(() => _error = tr('Type the code first.'));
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
      await session.signIn(_server.text, _name.text, _password.text, firstRun: _firstRun, code: _needCode ? _twoStep.text.trim() : null);
    } on NeedCode catch (e) {
      if (mounted) {
        setState(() {
          _needCode = true;
          _codeTries++; // a new field, which takes the focus again
          _error = e.message;
          _twoStep.clear();
        });
      }
    } catch (e) {
      if (mounted) setState(() => _error = _why(e));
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

  Widget _codeCard() {
    final c = _code;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      mainAxisSize: MainAxisSize.min,
      children: [
        Text(tr('Sign in with a code'), style: TextStyle(fontFamily: 'Outfit', fontSize: 24, fontWeight: FontWeight.w600, letterSpacing: -0.3)),
        const SizedBox(height: 6),
        Text(
          tr('On your phone or computer, open Lunarwave, tap your name and choose "Sign in a TV". Then type this code.'),
          style: TextStyle(color: Pal.quiet, fontSize: 14, height: 1.4),
        ),
        const SizedBox(height: 26),
        AnimatedSwitcher(
          duration: const Duration(milliseconds: 300),
          child: c == null
              ? (_error != null
                  ? Text(_error!, key: const ValueKey('e'), style: const TextStyle(color: Color(0xFFFF9E80), fontSize: 14))
                  : const SizedBox(key: ValueKey('w'), height: 64, child: Center(child: CircularProgressIndicator(strokeWidth: 2.4))))
              : Container(
                  key: ValueKey(c.code),
                  // As wide as the button below. The space after the last
                  // letter is evened out on the left.
                  width: double.infinity,
                  padding: const EdgeInsets.fromLTRB(8, 18, 0, 18),
                  decoration: BoxDecoration(color: Pal.glass, borderRadius: BorderRadius.circular(20)),
                  child: Text(
                    c.code,
                    textAlign: TextAlign.center,
                    style: const TextStyle(fontFamily: 'Outfit', fontSize: 44, fontWeight: FontWeight.w600, letterSpacing: 8, fontFeatures: [FontFeature.tabularFigures()]),
                  ),
                ),
        ),
        const SizedBox(height: 14),
        Row(mainAxisAlignment: MainAxisAlignment.center, children: [
          SizedBox(width: 14, height: 14, child: CircularProgressIndicator(strokeWidth: 1.8, color: Pal.quiet)),
          SizedBox(width: 10),
          Text(tr('Waiting for the code…'), style: TextStyle(color: Pal.quiet, fontSize: 13.5)),
        ]),
        const SizedBox(height: 22),
        OutlinedButton(autofocus: true, onPressed: _stopCode, child: Text(tr('Use name and password'))),
      ],
    );
  }

  /// Two-step sign-in: the code from the authenticator app.
  Widget _twoStepCard() => Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        mainAxisSize: MainAxisSize.min,
        children: [
          Text(tr('One more step'), style: TextStyle(fontFamily: 'Outfit', fontSize: 24, fontWeight: FontWeight.w600, letterSpacing: -0.3)),
          const SizedBox(height: 6),
          Text(
            tr('Type the 6-digit code from the authenticator app on your phone. Lost the phone? Type a recovery code instead.'),
            style: TextStyle(color: Pal.quiet, fontSize: 14, height: 1.4),
          ),
          const SizedBox(height: 22),
          TvField(
            key: ValueKey('two-step $_codeTries'),
            controller: _twoStep,
            autofocus: true,
            autocorrect: false,
            textAlign: TextAlign.center,
            textCapitalization: TextCapitalization.characters,
            autofillHints: const [AutofillHints.oneTimeCode],
            style: const TextStyle(fontFamily: 'Outfit', fontSize: 24, fontWeight: FontWeight.w600, letterSpacing: 3),
            decoration: const InputDecoration(hintText: '123456', hintStyle: TextStyle(color: Pal.faint, fontWeight: FontWeight.w500)),
            onSubmitted: (_) => _submit(),
          ),
          if (_error != null)
            Padding(
              padding: const EdgeInsets.only(top: 14),
              child: Text(_error!, style: const TextStyle(color: Color(0xFFFF9E80), fontSize: 14)),
            ),
          const SizedBox(height: 22),
          FilledButton(onPressed: _busy ? null : _submit, child: Text(_busy ? tr('Checking…') : tr('Sign in'))),
          const SizedBox(height: 10),
          OutlinedButton(
            onPressed: _busy
                ? null
                : () => setState(() {
                      _needCode = false;
                      _error = null;
                    }),
            child: Text(tr('Back')),
          ),
        ],
      );

  @override
  Widget build(BuildContext context) {
    final size = MediaQuery.sizeOf(context);
    // Wide: the form at the left, the moon at the right. Else the moon above.
    final wide = size.width > 760 && size.width / size.height > 1.05;
    final low = size.height < 640;

    final brand = _rise(0, Row(mainAxisSize: MainAxisSize.min, children: [
      WaveLogo(size: low ? 50 : (wide ? 74 : 60), loading: _busy),
      SizedBox(width: low ? 14 : 20),
      Flexible(child: FittedBox(fit: BoxFit.scaleDown, alignment: Alignment.centerLeft, child: Wordmark(size: low ? 38 : (wide ? 56 : 46)))),
    ]));

    final form = SizedBox(
          width: 430,
          child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
            brand,
            SizedBox(height: low ? 20 : 34),
            SizedBox(width: double.infinity, child: _codeMode ? _codeCard() : _needCode ? _twoStepCard() : AutofillGroup(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              mainAxisSize: MainAxisSize.min,
              children: [
                _rise(0.25, Text(
                  _firstRun ? tr('Create the Admin account') : tr('Good to see you'),
                  style: const TextStyle(fontFamily: 'Outfit', fontSize: 24, fontWeight: FontWeight.w600, letterSpacing: -0.3),
                )),
                const SizedBox(height: 6),
                _rise(0.3, Text(
                  _firstRun
                      ? tr('This server is new. The first account looks after it.')
                      : tr('Sign in to your Lunarwave server.'),
                  style: const TextStyle(color: Pal.quiet, fontSize: 14),
                )),
                const SizedBox(height: 22),
                _rise(0.35, Focus(
                  canRequestFocus: false,
                  skipTraversal: true,
                  onFocusChange: (f) {
                    if (!f) _checkServer();
                  },
                  child: TvField(
                    controller: _server,
                    keyboardType: TextInputType.url,
                    textInputAction: TextInputAction.next,
                    decoration: InputDecoration(labelText: tr('Server'), hintText: tr('192.168.1.10 or lunarwave.example.com'), prefixIcon: Icon(Icons.dns_rounded, color: Pal.quiet)),
                  ),
                )),
                const SizedBox(height: 14),
                _rise(0.4, TvField(
                  controller: _name,
                  autofillHints: const [AutofillHints.username],
                  textInputAction: TextInputAction.next,
                  decoration: InputDecoration(labelText: tr('Name'), prefixIcon: Icon(Icons.person_rounded, color: Pal.quiet)),
                )),
                const SizedBox(height: 14),
                _rise(0.45, TvField(
                  controller: _password,
                  obscureText: true,
                  autofillHints: const [AutofillHints.password],
                  onSubmitted: (_) => _submit(),
                  decoration: InputDecoration(labelText: tr('Password'), prefixIcon: Icon(Icons.lock_rounded, color: Pal.quiet)),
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
                        : Text(_firstRun ? tr('Create and sign in') : tr('Sign in')),
                  ),
                )),
                if (!_firstRun) ...[
                  const SizedBox(height: 10),
                  _rise(0.55, OutlinedButton.icon(
                    onPressed: _busy ? null : _startCode,
                    icon: const Icon(Icons.tv_rounded, size: 20),
                    label: Text(tr('Sign in with a code')),
                  )),
                ],
              ],
            ),
          )),
          ]),
    );
    final keyboard = MediaQuery.viewInsetsOf(context).bottom > 0;

    return Scaffold(
      backgroundColor: const Color(0xFF05060C),
      // The scene stands still behind the keyboard.
      resizeToAvoidBottomInset: false,
      body: Stack(fit: StackFit.expand, children: [
        MoonSea(
          // A small phone: the form needs nearly all of it, so the moon goes
          // up into the corner, clear of the logo.
          moon: wide ? const Alignment(.44, -.28) : low ? const Alignment(.8, -.88) : const Alignment(0, -.62),
          radius: wide ? math.min(size.width * .11, size.height * .2) : low ? 22 : math.min(size.width * .17, size.height * .09),
          horizon: wide ? .64 : .36,
          rays: wide ? 22 : 2,
        ),
        Padding(
          padding: EdgeInsets.only(bottom: MediaQuery.viewInsetsOf(context).bottom),
          child: SafeArea(
            child: LayoutBuilder(
              // One layout for both cases, so the field you tap keeps its
              // focus when the keyboard comes up. Without the keyboard the page
              // stands still (it shrinks a little on a short screen); with it,
              // it may scroll so the field stays above the keyboard.
              builder: (context, box) => ScrollConfiguration(
                behavior: ScrollConfiguration.of(context).copyWith(overscroll: false),
                child: SingleChildScrollView(
                  physics: keyboard ? const ClampingScrollPhysics() : const NeverScrollableScrollPhysics(),
                  child: SizedBox(
                    height: keyboard ? null : box.maxHeight,
                    width: box.maxWidth,
                    child: Padding(
                      padding: EdgeInsets.fromLTRB(wide ? (size.width * .09).clamp(24.0, 170.0) : 24, 20, 24, 20),
                      child: Align(
                        alignment: wide ? Alignment.centerLeft : Alignment.bottomCenter,
                        child: FittedBox(
                          fit: BoxFit.scaleDown,
                          alignment: wide ? Alignment.centerLeft : Alignment.bottomCenter,
                          child: SizedBox(width: math.min(430, box.maxWidth - 48), child: form),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      ]),
    );
  }
}
