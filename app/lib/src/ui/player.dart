import 'dart:async';
import 'dart:convert';
import 'dart:io' show HttpClient, HttpHeaders;
import 'dart:io' show Platform;
import 'dart:math' as math;

import 'package:flutter/gestures.dart' show GestureBinding;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:media_kit/media_kit.dart';
import 'package:media_kit_video/media_kit_video.dart';

import '../plain.dart';
import '../cast.dart';
import '../device.dart';
import '../exo_player.dart';
import '../film_facts.dart';
import '../video_config.dart';
import '../downloads.dart';
import '../hdr_out.dart';
import '../languages.dart';
import '../later.dart';
import '../rust/api/palantiri.dart';
import '../key_pictures.dart';
import '../mine.dart';
import '../night_sound.dart';
import '../reconnect.dart';
import '../remote.dart';
import '../session.dart';
import '../sub_look.dart';
import '../sub_wait.dart';
import '../together.dart';
import 'player_controls.dart';
import 'sub_look_dialog.dart';
import 'theme.dart';
import 'wave.dart';
import 'trickplay.dart';
import 'tv.dart';
import 'widgets.dart' show PictureRoom;
import '../words.dart';
import 'screen_scale.dart';

/// Something that plays: a film or an episode.
class Playable {
  final MediaKind kind;
  final int id;
  final String title;
  final String? subtitle;
  final double positionSecs;
  final bool watched;
  /// How long it runs, when known (a converted stream doesn't say).
  final double? lengthSecs;
  /// Where the intro and the end credits are, when the server found them.
  final double? introStart;
  final double? introEnd;
  final double? creditsStart;
  /// A copy on this phone: plays without the server.
  final String? localFile;
  /// Choices made in the player are remembered per film or per show.
  final String? group;
  /// Poster or still, shown while it plays on a Cast device.
  final String? image;
  /// The title as art, shown in the player's top corner.
  final String? logo;
  const Playable({
    this.group,
    this.image,
    this.logo,
    required this.kind,
    required this.id,
    required this.title,
    this.subtitle,
    this.positionSecs = 0,
    this.watched = false,
    this.lengthSecs,
    this.introStart,
    this.introEnd,
    this.creditsStart,
    this.localFile,
  });

  factory Playable.film(Film f) => Playable(
        group: 'm${f.id}',
        image: f.posterUrl ?? f.backdropUrl,
        logo: f.logoUrl,
        kind: MediaKind.movie,
        id: f.id,
        title: f.title,
        subtitle: f.year?.toString(),
        positionSecs: f.positionSecs,
        watched: f.watched,
        lengthSecs: f.durationSecs ?? (f.runtimeMin == null ? null : f.runtimeMin! * 60.0),
      );

  factory Playable.download(Download d, {double positionSecs = 0}) => Playable(
        kind: d.mediaKind,
        id: d.id,
        title: d.title,
        subtitle: d.subtitle,
        lengthSecs: d.lengthSecs,
        positionSecs: positionSecs,
        localFile: d.path,
      );

  factory Playable.episode(EpisodeInfo e) => Playable(
        group: 's${e.showId}',
        image: e.stillUrl ?? e.backdropUrl,
        kind: MediaKind.episode,
        id: e.id,
        title: e.showTitle,
        subtitle: 'S${e.season} · E${e.episode}${e.title == null ? '' : '  ${e.title}'}',
        positionSecs: e.positionSecs,
        watched: e.watched,
        lengthSecs: e.durationSecs ?? (e.runtimeMin == null ? null : e.runtimeMin! * 60.0),
        introStart: e.introStart,
        introEnd: e.introEnd,
        creditsStart: e.creditsStart,
      );
}

/// Full-screen playback with mpv. Plays the file as it is when this device
/// decodes AV1, otherwise asks the server to convert. Picks the surround or
/// stereo audio track to suit the device, saves progress every 10 seconds,
/// and rolls on to the next episode.
class PlayerPage extends StatefulWidget {
  final Playable item;
  final bool resume;
  /// Start here (seconds), e.g. a chapter, instead of where it was left.
  final double? startAt;
  const PlayerPage({required this.item, required this.resume, this.startAt, super.key});

  /// With a Chromecast or Google TV connected it plays there, and the
  /// phone shows the controls instead.
  @override
  // ignore: no_logic_in_create_state
  State<PlayerPage> createState() => Cast.connected && item.localFile == null ? CastPlayerState() : _PlayerPageState();
}

class _PlayerPageState extends State<PlayerPage> {
  @override
  void initState() {
    super.initState();
    if (Device.isTv) PictureRoom.filmStarts();
    _sight = AppLifecycleListener(onHide: Device.isTv ? _outOfSight : null, onShow: () => _away = false);
  }

  late (Player, VideoController?, LoadedFilm?) _pv = WarmPlayer.take();
  late LoadedFilm? _ready = _pv.$3;
  /// Android's own player plays (Google TV).
  bool get _exo => _player.platform is ExoPlatformPlayer;
  /// The stream keeps the picture as it is and only converts the sound.
  bool _copy = false;
  Player get _player => _pv.$1;
  // The picture is made once and kept apart from the controls drawn over
  // it: a countdown or a seek redraws only the controls (fewer dropped
  // frames on the Chromecast).
  // With Android's own player the picture is behind the app: nothing here.
  // So is an HDR film on Windows (_hdrOut), apart from its subtitles.
  Widget? _picture;
  Widget get _tvVideo => _picture ??= switch ((_hdrOut, _video)) {
        (final HdrOut out, _) => RepaintBoundary(child: HdrPicture(out: out, lift: _subLiftNow)),
        (_, final VideoController v) => RepaintBoundary(child: LookedVideo(videoKey: _videoKey, controller: v)),
        _ => const SizedBox.expand(),
      };

  /// Windows, a screen with HDR on: mpv draws the film in HDR behind the app.
  HdrOut? _hdrOut;
  final ValueNotifier<double> _subLiftNow = ValueNotifier(24);

  /// Another player than the spare one: this film needs the other kind of
  /// picture (HDR, or the ordinary one). Only before anything listens to it.
  void _swapPlayer({required bool hdr}) {
    final old = _pv.$1;
    final (p, v) = WarmPlayer.make(hdr: hdr);
    setState(() {
      _pv = (p, v, null);
      _ready = null;
      _picture = null;
    });
    unawaited(old.dispose());
  }

  /// Gives the film its HDR window, or the ordinary picture when that
  /// can't be had.
  Future<void> _openHdr(bool odd) async {
    final np = _player.platform;
    // A film already open plays without a picture until now.
    if (_ready != null && np is NativePlayer) {
      try {
        await np.setProperty('vid', 'no');
      } catch (_) {}
    }
    if (!mounted) return;
    // Known from here on, so leaving the page meanwhile closes it first.
    final out = HdrOut(_player, hwdec: odd ? 'no' : videoConfig().hwdec ?? 'auto');
    setState(() {
      _hdrOut = out;
      _picture = null;
    });
    if (await out.attach() || !mounted) return;
    _trouble.add('no HDR window for ${widget.item.title}');
    _hdrOut = null;
    _swapPlayer(hdr: false);
  }

  /// The HDR window stayed without a picture: on with the ordinary one.
  Future<void> _checkHdr() async {
    final out = _hdrOut;
    if (out == null || await out.works() || !mounted || _hdrOut != out) return;
    HdrOut.broken = true;
    _trouble.add('no HDR picture for ${widget.item.title}');
    final at = _stall.played ? _position : _goOn;
    final paused = _stall.played && !_player.state.playing;
    await out.close();
    if (!mounted) return;
    setState(() {
      _pv = (_player, VideoController(_player, configuration: videoConfig()), null);
      _hdrOut = null;
      _picture = null;
    });
    if (_height == null) _audioPicked = _subsPicked = false;
    await _open(at);
    if (paused) await _player.pause();
  }
  final _videoKey = GlobalKey<VideoState>();
  double _subLift = 24;

  /// Subtitles move up above the bar and the chapter pictures when they show.
  void _liftSubtitles(double lift) {
    if ((lift - _subLift).abs() < 1) return;
    _subLift = lift;
    if (_hdrOut != null) {
      // This may be in the middle of drawing the page.
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _subLiftNow.value = lift;
      });
      return;
    }
    WidgetsBinding.instance.addPostFrameCallback((_) => _videoKey.currentState
        ?.setSubtitleViewPadding(EdgeInsets.fromLTRB(16, 0, 16, lift), duration: const Duration(milliseconds: 250)));
  }
  VideoController? get _video => _pv.$2;
  late Session _session;
  Device? _device;
  Timer? _saver;
  final List<StreamSubscription> _subs = [];

  /// Height we ask the server to convert to; null = the original file.
  int? _height;
  /// When converting, the stream starts at this point of the film.
  double _offset = 0;
  int? _audioIndex;
  List<AudioInfo> _audio = const [];
  List<ChapterInfo> _chapters = const [];
  /// Sleep timer: pause at this time, or at the end of this episode/film.
  DateTime? _sleepAt;
  bool _sleepAtEnd = false;
  Timer? _sleepTimer;
  List<SubtitleInfo> _sideSubs = const [];
  /// Picture subtitles (Blu-ray, DVD) in the file, for when this device
  /// can't draw them itself: the server draws [_burn] into the picture.
  List<SubtitleInfo> _picSubs = const [];
  SubtitleInfo? _burn;
  bool _audioPicked = false;
  bool _subsPicked = false;
  /// The subtitle file in use on a converted stream; it is added again
  /// each time the conversion restarts.
  SubtitleInfo? _sideSub;
  /// Side subtitles on their way from the server, and which choice that is:
  /// another one meanwhile, and they are not turned on.
  SubtitleInfo? _subComing;
  int _subAsk = 0;
  bool _badge = true;
  EpisodeInfo? _next;
  int? _countdown;
  /// Episodes that started by themselves since anybody touched anything.
  static int _alone = 0;
  /// "Still watching?" is up, and the remote is on "I'm done".
  bool _asking = false, _onDone = false;

  void _touched(PointerEvent e) {
    if (e is! PointerHoverEvent || e.delta != Offset.zero) _alone = 0;
  }

  bool _keyed(KeyEvent _) {
    _alone = 0;
    return false;
  }

  Timer? _countdownTimer;
  /// The Next episode card is up (from the credits on, or at the end).
  bool _nextShown = false;
  /// Closed by the person: don't bring it back for this episode.
  bool _nextDismissed = false;
  /// Inside the intro (or the recap): the Skip button shows.
  bool _inIntro = false;
  bool _inRecap = false;

  /// "Previously on…": start and end in seconds.
  (double, double)? _recap;

  Future<void> _findRecap() async {
    try {
      final r = await callServer(_session, 'GET', '/api/episodes/${widget.item.id}/recap');
      if (r is Map && mounted) _recap = ((r['start'] as num).toDouble(), (r['end'] as num).toDouble());
    } catch (_) {}
  }

  bool _started = false;
  /// Phones: fill the screen (cut the edges) or show the whole picture.
  bool _fill = false;

  void _setFill(bool v) {
    setState(() => _fill = v);
    _session.setLastPick('fill2', 'all', v ? 'yes' : 'no');
  }

  // TV remote: our own controls, since the touch ones don't work with a D-pad.
  bool get _tv => _device?.tv ?? false;
  bool _overlay = true;
  /// TV pause screen: it shows once the film has played (not while it
  /// first loads). Rows: -1 the bar (left/right jump), 0 the buttons,
  /// 1 the chapters.
  bool _hasPlayed = false;
  int _row = 0, _btn = 0, _chap = 0;
  final ScrollController _strip = ScrollController();
  bool _hdrPic = false;
  String? _story;
  List<String> _facts = const [];
  /// Playback info (TV: ▲): what decodes the picture, dropped frames,
  /// buffer, and how fast the server converts.
  bool _info = false;
  Timer? _infoTimer;
  List<(String, String)> _infoRows = const [];
  Timer? _hideOverlay;
  /// Where a held left/right is heading on a converted stream; the
  /// conversion restarts there once the button is let go.
  double? _seekTarget;
  Timer? _seekCommit;
  final FocusNode _keys = FocusNode();
  /// Timeline pictures for the seek bar.
  Trickplay? _trick;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_started) return;
    _started = true;
    GestureBinding.instance.pointerRouter.addGlobalRoute(_touched);
    HardwareKeyboard.instance.addHandler(_keyed);
    _session = SessionScope.of(context);
    _rate = Party.active.value == null ? _rateOn : 1;
    _rateOn = 1;
    _fill = Device.isPhone && _session.lastPick('fill2', 'all') == 'yes';
    if (widget.item.localFile == null) _trick = Trickplay(_session, widget.item.kind, widget.item.id, ahead: _big);
    // Phones: the film fills the screen, without the clock and battery bar.
    if (Platform.isAndroid || Platform.isIOS) {
      SystemChrome.setEnabledSystemUIMode(SystemUiMode.immersiveSticky);
    }
    Device.pipReady(true);
    Device.pipClosed.addListener(_pipClosed);
    _start();
  }

  Future<void> _start() async {
    final item = widget.item;
    _time('Film started in');
    _device = await Device.get();
    final q = _session.quality;
    final local = item.localFile != null;
    _height = local
        ? null
        : switch (q) {
            'original' => null,
            // The Chromecast 4K (lite build) is slow and sits on a 720p TV.
            'auto' => _device!.av1 ? null : (Device.lite ? 720 : 1080),
            _ => int.tryParse(q),
          };
    // A downloaded copy plays without asking the server anything first.
    // All asked at once (one after the other made the start slow on Wi-Fi).
    var hdr = false;
    var odd = false;
    Future<void>? lists;
    if (!local) {
      // Night mode on a phone: the picture as it is, the sound from the server.
      if (_height == null && _session.nightMode && NightSound.byServer) {
        _height = 2160;
        _copy = _copyForNight = true;
      }
      // Who's signed in only matters for later choices: not worth waiting for.
      unawaited(_session.refreshMe());
      final rest = Future.wait<void>([
        _session.audioStreams(item.kind, item.id).then((v) => _audio = v, onError: (_) => _audio),
        _session.subtitles(item.kind, item.id).then((v) {
          _sideSubs = v.where((s) => s.burn == null).toList();
          _picSubs = v.where((s) => s.burn != null).toList();
        }, onError: (_) {}),
        chapters(baseUrl: _session.serverUrl, token: _session.token!, kind: item.kind, id: item.id)
            .then((v) => _chapters = v, onError: (_) => _chapters),
      ]);
      final keys = _loadKeyPics();
      if (_height == null && ((_tv && !Device.lite && Platform.isAndroid) || _desktop)) {
        final v = await _videoInfo();
        hdr = v.hdr;
        _hdrPic = hdr;
        odd = v.odd;
      }
      if (_height == null && !_tv) {
        // mpv gets the file as it is: it can start opening it while the
        // lists of sound, subtitles and chapters are still on their way.
        lists = rest;
      } else {
        await rest;
        // Android's own player is told where to start (see below).
        if ((_exo && _height == null) || _copy) await keys.timeout(const Duration(milliseconds: 800), onTimeout: () {});
      }
      if (_big) unawaited(_loadDetails());
      // The next episode only matters near the end: not worth waiting for.
      if (item.kind == MediaKind.episode) {
        unawaited(_findRecap());
        _session.episode(item.id).then((p) {
          if (mounted) setState(() => _next = p.next);
        }, onError: (_) {});
      } else if (item.localFile == null) {
        unawaited(_findNextFilm());
      }
    }
    int? pick() => _pickAudio(_audio.map((a) => (a.channels ?? 2, a.title, a.language)).toList());
    _audioIndex = pick();
    final start = widget.startAt ?? (widget.resume ? await Later.position(_session, item.kind, item.id) ?? item.positionSecs : 0.0);
    // Google TV: HDR films go to Android's own player, which hands HDR10
    // to the TV (mpv draws into an SDR texture, and its 10-bit HDR copy
    // path showed green, blocky pictures on the Streamer).
    // An SDR screen gets the server's tone-mapped SDR stream instead.
    if (_exo && !local && _height == null) {
      // Android's own player: HDR goes to an HDR screen as it is, and odd
      // picture sizes are cropped right. An SDR screen gets the server's
      // tone-mapped SDR stream; DTS and TrueHD (which Google TV can't
      // decode) come as a stream with the picture copied and AAC sound.
      final i = _audioIndex ?? 0;
      final codec = i < _audio.length ? (_audio[i].codec ?? '').toLowerCase() : '';
      // Asked again: a TV that was just waking up may have said no.
      if (hdr && !_device!.hdr) _device = await Device.again();
      if (hdr && !_device!.hdr) {
        _trouble.add('the screen said it has no HDR, so ${item.title} was converted');
        _height = 1080;
      } else if (!_device!.plays(codec) || ((_session.nightMode || _rate != 1) && NightSound.untouched(codec))) {
        _height = 2160;
        _copy = true;
      }
      odd = false;
    }
    if (_tv && !_exo && !Device.lite && Platform.isAndroid && !local && _height == null && hdr) {
      if (_device!.hdr) {
        await _playHdr(start);
        return;
      }
      _height = 1080;
    }
    // An unusual picture height (3840×1744, say): the Streamer's hardware
    // decoder turned it into green noise in mpv, and the PC's graphics card
    // left a green strip at the bottom. Android's own player crops it right;
    // on computers mpv decodes such files in software.
    if (_tv && !_exo && !Device.lite && Platform.isAndroid && !local && _height == null && odd) {
      await _playHdr(start);
      return;
    }
    if (!mounted) return;
    if (WarmPlayer.canHdr) {
      final want = hdr && _height == null && await HdrOut.screen();
      if (!mounted) return;
      if (want != (_video == null)) _swapPlayer(hdr: want);
      if (want) await _openHdr(odd);
      if (!mounted) return;
    }
    // Only picture subtitles in the person's language: into the picture from
    // the start. (Not when the picture is sent as it is: they can be chosen
    // in the menu, which then converts it.)
    if (_height != null && !_copy) {
      final want = _wantedSub;
      final best = want == null ? null : bestSubtitle([..._sideSubs, ..._picSubs], want);
      if (best?.burn != null) _burn = best;
    }
    // Before the first sound (the spare player may have been used without).
    if (_exo || (_session.nightMode && !NightSound.byServer)) await NightSound.apply(_player, _session.nightMode);
    if (_exo || _player.state.rate != _rate) await _player.setRate(_rate);
    if (!mounted) return;
    _subs.add(_player.stream.error.listen(_playerError));
    final exo = _player.platform;
    if (exo is ExoPlatformPlayer) {
      exo.onStill = (at) => _trouble.add('the picture stood still at ${at.round()} s');
      final want = _wantedSub;
      if (!local && _height == null && want != null) exo.openWith = sideToOpenWith([..._sideSubs, ..._picSubs], want);
      exo.onNoVision = (name) => _trouble.add('Dolby Vision was not shown in ${item.title} (decoder $name)');
    }
    final ready = _ready;
    _ready = null;
    if (!local && _height == null && widget.startAt == null && ready != null && ready.fits(item, start)) {
      // Already open and paused right there.
      _goOn = start;
      await _player.play();
    } else {
      final np = _player.platform;
      if (_desktop && !local && _height == null && np is NativePlayer) {
        try {
          await np.setProperty('hwdec', odd ? 'no' : videoConfig().hwdec ?? 'auto');
        } catch (_) {}
      }
      await _open(start, exact: widget.startAt != null);
    }
    unawaited(_checkHdr());
    if (lists != null) {
      await lists;
      _audioIndex = pick();
    }
    if (!mounted) return;
    if (local == false) _joinParty();
    _keepSleep();

    void onTracks(Tracks t) {
      // Original file: mpv sees all tracks, choose ours once.
      if (_height == null && !_audioPicked && t.audio.length > 2) {
        final real = t.audio.where((a) => a.id != 'auto' && a.id != 'no').toList();
        final i = _pickAudio(real.map((a) => (a.channelscount ?? 2, a.title, a.language)).toList());
        if (i != null && i < real.length) _player.setAudioTrack(real[i]);
        _audioPicked = true;
      }
      if (_height == null && !_subsPicked && t.audio.length > 2) {
        _subsPicked = true;
        _pickSubtitles(t.subtitle.where((s) => s.id != 'auto' && s.id != 'no').toList());
      }
    }

    _subs.add(_player.stream.tracks.listen(onTracks));
    // The film may have opened before the lists were here.
    onTracks(_player.state.tracks);
    if (_height != null) {
      _subsPicked = true;
      _pickSubtitles(const []);
    }
    // Picture subtitles (Blu-ray PGS, DVD) can't be drawn as text by the
    // app: mpv draws those into the picture itself.
    _subs.add(_player.stream.track.listen((t) => _pictureSubs(t.subtitle)));
    if (lists != null) _pictureSubs(_player.state.track.subtitle);
    // No screensaver while it plays (it may come when paused).
    if (_player.state.playing) {
      screensaverHold.value = true;
      if (_big) _hasPlayed = true;
    }
    _subs.add(_player.stream.playing.listen((p) {
      screensaverHold.value = p;
      if (!_big) return;
      if (p) {
        _hasPlayed = true;
      } else if (_hasPlayed && mounted) {
        // Paused: the remote starts on Resume.
        setState(() {
          _row = 0;
          _btn = 0;
          _chap = _chapterIndex(_position);
        });
        _scrollStrip(jump: true);
      }
    }));
    _subs.add(_player.stream.position.listen((_) {
      if (_reconnect.busy && _stall.played) _reconnect.fine();
      _markers();
    }));
    _subs.add(_player.stream.completed.listen((done) {
      if (done) _completed();
    }));
    _saver = Timer.periodic(const Duration(seconds: 10), (_) => _save());
    Future.delayed(const Duration(seconds: 5), () {
      if (mounted) setState(() => _badge = false);
    });
    if (mounted) setState(() {});
    if (_big) {
      _poke();
      FocusManager.instance.addListener(_keepKeys);
    }
    // A phone can be the remote for this player.
    if (widget.item.localFile == null) {
      _remote = RemoteLink(session: _session, state: _remoteState, onCommand: _remoteCommand)..start();
      _subs.add(_player.stream.playing.listen((_) => _remote?.now()));
    }
  }

  // ---- a lost connection ----
  late final _reconnect = Reconnect(open: _openAgain, gone: tr("The server can't be reached. Go back and start it again later."));
  late final _stall = StallWatch(
    _player,
    onStall: () => _lost('stood still'),
    // A conversion may take a while to start: asking again starts it over.
    patience: (played) => Duration(seconds: !played ? 60 : _height == null ? 25 : 45),
  );
  final _trouble = PlayerTrouble();
  /// Where to go on: the last known place, or where it was asked to start.
  double _goOn = 0;
  /// Where the stream stopped too early, and how often in a row there.
  double _cutAt = -1;
  int _cuts = 0;
  bool _pausedThen = false;

  void _lost(String why) {
    if (!mounted || widget.item.localFile != null) return;
    if (_stall.played) _goOn = _position;
    _trouble.add('$why at ${_goOn.round()} s of ${_duration?.round() ?? '?'}');
    screensaverHold.value = true;
    _reconnect.lost();
  }

  Future<bool> _serverAnswers() async {
    try {
      await callServer(_session, 'GET', '/api/me', timeout: const Duration(seconds: 5));
      return true;
    } catch (_) {
      return false;
    }
  }

  Future<void> _openAgain() async {
    if (!mounted) return;
    // The server is there and it still won't play: it isn't the connection.
    if (_reconnect.tries > 5 && !_stall.played && await _serverAnswers()) {
      if (!mounted) return;
      _trouble.add('would not play');
      _reconnect.stop(tr("This won't play right now. The Admin can see why under App problems."));
      return;
    }
    if (!mounted) return;
    // The file's own tracks are chosen again, as at the start.
    if (_height == null) _audioPicked = _subsPicked = false;
    final paused = _pausedThen;
    _pausedThen = false;
    await _open(_goOn);
    if (paused) await _player.pause();
  }

  /// The player says the film is over. When that is far from its end the
  /// connection was lost, unless it keeps stopping at the same spot.
  Future<void> _completed() async {
    final at = _stall.played ? _position : _goOn;
    if (widget.item.localFile != null || !cutOff(at, _duration, exact: _height == null)) return _ended();
    _cuts = (at - _cutAt).abs() < 20 ? _cuts + 1 : 1;
    _cutAt = at;
    if (_cuts > (_height == null ? 3 : 1) && await _serverAnswers()) {
      _reconnect.fine();
      if (mounted) _ended();
      return;
    }
    _lost('the stream stopped');
  }

  void _playerError(String e) {
    if (!mounted) return;
    _trouble.add(e);
    if (_exo) {
      // Android's player only reports what it can't get past itself.
      if (!_reconnect.busy) _pausedThen = _stall.played && !_player.state.playing;
      _lost('error');
      return;
    }
    // mpv also reports what it gets past: only when nothing opened.
    Future.delayed(const Duration(seconds: 3), () {
      if (mounted && !_stall.played && _player.state.duration == Duration.zero) _lost('did not open');
    });
  }

  RemoteLink? _remote;

  /// A side subtitle's id is its address; the sign-in in it stays here.
  static String _plainId(String id) => id.split('?').first;

  Map<String, dynamic> _remoteState() {
    String? img(String? u) => u == null ? null : u.startsWith('/') ? u : Uri.tryParse(u)?.path;
    return {
      'kind': widget.item.kind == MediaKind.movie ? 'movie' : 'episode',
      'id': widget.item.id,
      'title': widget.item.title,
      'subtitle': widget.item.subtitle,
      'poster_url': img(widget.item.image),
      'pos': _seekTarget ?? _position,
      'duration': _duration,
      'playing': _player.state.playing,
      'audio': [for (final c in _audioChoices()) {'id': _plainId(c.id), 'name': c.label, 'on': c.on}],
      'subs': [for (final c in _subChoices()) {'id': _plainId(c.id), 'name': c.label, 'on': c.on}],
    };
  }

  void _remoteCommand(String cmd, dynamic value) {
    if (!mounted) return;
    switch (cmd) {
      case 'play':
        _player.play();
      case 'pause':
        _player.pause();
      case 'toggle':
        _player.playOrPause();
      case 'jump':
        if (value is num) _seekBy(value.toDouble());
      case 'seek':
        if (value is num) _jumpTo(value.toDouble());
      case 'audio':
        _audioChoices().where((c) => _plainId(c.id) == value).firstOrNull?.pick();
      case 'sub':
        _subChoices().where((c) => _plainId(c.id) == (value ?? '')).firstOrNull?.pick();
      case 'stop':
        Navigator.of(context).maybePop();
    }
    if (_big) _poke();
    Future.delayed(const Duration(milliseconds: 600), () => _remote?.now());
  }

  // ---- watch together ----
  /// A change from the party is being applied: don't send it back.
  bool _following = false;
  Timer? _followDone;
  /// What this device played before this page (to tell "moved on to the
  /// next episode" from "someone else is on another one").
  (MediaKind, int)? _before;

  /// Following the party: also after leaving one and starting another.
  final List<StreamSubscription> _partySubs = [];

  /// Listens to the party again in a moment (what the player does now is
  /// the party's doing).
  void _followSoon() {
    _followDone?.cancel();
    _followDone = Timer(const Duration(milliseconds: 1500), () => _following = false);
  }

  void _joinParty() {
    final p = Party.active.value;
    _before = Party.playing;
    Party.playing = (widget.item.kind, widget.item.id);
    if (p == null) return;
    if (_rate != 1) unawaited(_setRate(1));
    // Nothing is sent until the party's state has been applied here (a
    // player that is still starting would pull everyone back to 0).
    _following = true;
    for (final s in _partySubs) {
      s.cancel();
    }
    _partySubs.clear();
    _partySubs.add(p.follow().listen(_onParty));
    _partySubs.add(_player.stream.playing.listen((playing) {
      if (!_following && _seekTarget == null) Party.active.value?.tell(_position, playing);
    }));
  }

  /// [at]: where a jump lands (the player's own clock catches up a moment
  /// after the jump).
  void _tellParty([double? at]) {
    if (!_following) Party.active.value?.tell(at ?? _position, _player.state.playing);
  }

  Future<void> _onParty(PartyState st) async {
    if (!mounted) return;
    final item = widget.item;
    if (st.mediaKind != item.kind || st.id != item.id) {
      final before = _before;
      if (before != null && before.$1 == st.mediaKind && before.$2 == st.id) {
        // This player moved on (next episode): the party follows.
        Party.active.value?.tell(_position, true, kind: item.kind, id: item.id);
      } else if (st.by != Party.client) {
        await _switchTo(st);
        if (!mounted) return;
      }
      _followSoon();
      return;
    }
    if (st.by == Party.client) {
      _followSoon();
      return;
    }
    _following = true;
    _followDone?.cancel();
    if ((st.pos - _position).abs() > 2.5) await _seekTo(st.pos);
    if (!mounted) return;
    if (st.playing) {
      await _player.play();
    } else {
      await _player.pause();
    }
    if (mounted) _followSoon();
  }

  /// Someone in the party started another film or episode: go there too.
  Future<void> _switchTo(PartyState st) async {
    try {
      final next = st.mediaKind == MediaKind.episode
          ? Playable.episode((await _session.episode(st.id)).episode)
          : Playable.film(await _session.film(st.id));
      if (!mounted) return;
      _sleepOn = _sleepAt;
      Navigator.of(context).pushReplacement(MaterialPageRoute<void>(
        builder: (_) => PlayerPage(item: next, resume: false, startAt: st.pos),
      ));
    } catch (_) {}
  }

  /// Picks a Chromecast or Google TV; the film goes on there from here.
  Future<void> _castIt() async {
    final yes = await showCastPicker(context, playing: true);
    if (!mounted) return;
    if (!yes) {
      if (_big) _keys.requestFocus();
      return;
    }
    final at = _reconnect.busy && !_stall.played ? _goOn : _position;
    _player.pause();
    await _save();
    if (!mounted) return;
    // The same page, which now shows the controls for the TV.
    Navigator.of(context).pushReplacement(MaterialPageRoute<void>(builder: (_) => PlayerPage(item: widget.item, resume: false, startAt: at)));
  }

  Future<void> _partyMenu() async {
    var p = Party.active.value;
    PartyState? st;
    try {
      if (p == null) {
        st = await Party.start(_session, widget.item.kind, widget.item.id, _position, _player.state.playing);
        _joinParty();
        p = Party.active.value;
      }
    } catch (e) {
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(tr('Couldn’t start a watch party. {0}', [plain(e)]))));
      return;
    }
    if (!mounted || p == null) return;
    final leave = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(tr('Watch together')),
        content: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text(tr('Others open Settings › Join a watch party and type this code:')),
          const SizedBox(height: 16),
          Text(p!.code, style: const TextStyle(fontFamily: 'Outfit', fontSize: 44, fontWeight: FontWeight.w600, letterSpacing: 10)),
          const SizedBox(height: 12),
          Text(st == null ? tr('Play, pause and jumps happen for everyone in the party.') : tr('Started. Play, pause and jumps happen for everyone.'),
              style: const TextStyle(color: Pal.quiet)),
        ]),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx, true), child: Text(tr('Leave the party'))),
          FilledButton(onPressed: () => Navigator.pop(ctx, false), child: Text(tr('OK'))),
        ],
      ),
    );
    if (leave == true) {
      Party.leave();
      if (mounted) setState(() {});
    }
  }

  /// The picture as it is with the sound made by the server, only because
  /// night mode is on: turning that off goes back to the file itself.
  bool _copyForNight = false;
  /// How long the file is, from when it played as it is.
  double? _fileLength;

  Future<void> _setNight(bool on) async {
    final local = widget.item.localFile != null;
    if (NightSound.byServer && local) {
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(tr("Night mode doesn't work on downloaded films on this device"))));
      return;
    }
    _session.nightMode = on;
    if (NightSound.byServer) {
      final at = _position;
      if (on && _height == null) {
        await _soundFromServer(_player.state.track.audio);
      } else if (!on && _copyForNight) {
        // Back to the file itself; it picks its tracks again.
        _copyForNight = _copy = false;
        _height = null;
        _sideSub = null;
        _dropSub();
        _audioPicked = _subsPicked = false;
        await _open(at);
        await _subDelay();
      } else {
        await _open(at);
      }
    } else if (!await NightSound.apply(_player, on)) {
      _session.nightMode = false;
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(tr("This device can't do night mode"))));
    } else if (on) {
      await _nightDolby(_player.state.track.audio);
    }
    if (mounted) setState(() {});
  }

  /// Faster or slower. Everyone in a watch party plays at the same speed, so
  /// there it stays as it is.
  Future<void> _setRate(double rate) async {
    if (rate == _rate) return;
    setState(() => _rate = rate);
    await _player.setRate(rate);
    if (rate != 1) await _nightDolby(_player.state.track.audio);
  }

  static String _rateName(double r) => r == 1 ? tr('Normal|speed') : '${r == r.roundToDouble() ? '${r.round()}' : decimal2(r)}×';

  Future<void> _pickRate() async {
    final r = await showDialog<double>(
      context: context,
      builder: (ctx) => SimpleDialog(
        backgroundColor: const Color(0xF2141418),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(28)),
        title: Text(tr('Speed')),
        children: [
          for (final v in const [0.75, 1.0, 1.25, 1.5, 1.75, 2.0])
            ListTile(
              autofocus: v == _rate,
              focusColor: const Color(0x33FFFFFF),
              contentPadding: const EdgeInsets.symmetric(horizontal: 24),
              title: Text(_rateName(v)),
              trailing: v == _rate ? const Icon(Icons.check_rounded, color: Colors.white) : null,
              onTap: () => Navigator.pop(ctx, v),
            ),
        ],
      ),
    );
    if (r != null && mounted) await _setRate(r);
    if (mounted && _big) _keys.requestFocus();
  }

  /// Google TV hands Dolby sound to the TV untouched: with night mode on (or
  /// at another speed), the same picture comes from the server with the sound as AAC.
  Future<void> _nightDolby(AudioTrack track) async {
    if (!_exo || _height != null || widget.item.localFile != null || !NightSound.untouched(track.codec)) return;
    await _soundFromServer(track);
  }

  /// From the file itself to the same picture with the sound from the
  /// server, at the same place with the same tracks.
  Future<void> _soundFromServer(AudioTrack track) async {
    final at = _position;
    final own = _player.state.tracks.audio.where((a) => a.id != 'auto' && a.id != 'no').toList();
    final i = own.indexWhere((a) => a.id == track.id);
    if (i >= 0) _audioIndex = i;
    _fileLength = _duration;
    // The subtitles in use come from the server too from here on.
    final sub = _player.state.track.subtitle;
    _height = 2160;
    _copy = _copyForNight = true;
    if (sub.id != 'no') {
      final lang = subtitleLanguages.where((l) => isLanguage(l.code, language: sub.language, title: sub.title)).firstOrNull;
      final same = _sideSubs.where((s) => lang != null && isLanguage(lang.code, language: s.language)).toList()
        ..sort((a, b) => (a.forced ? 1 : 0) - (b.forced ? 1 : 0));
      _sideSub = same.firstOrNull;
    }
    await _open(at);
  }

  Future<({bool hdr, bool odd})> _videoInfo() async =>
      await FilmFacts.picture(_session, widget.item.kind, widget.item.id, timeout: Duration(seconds: _tv ? 25 : 8)) ?? (hdr: false, odd: false);

  static const _native = MethodChannel('palantiri/device');

  /// Plays in HdrPlayerActivity and saves where it got to.
  Future<void> _playHdr(double start) async {
    final item = widget.item;
    final group = item.group;
    final last = group == null ? null : _session.lastPick('sub', group);
    final want = last == 'off' ? '' : (last ?? _session.user?.subLang ?? '');
    final side = _sideSubs.where((s) => !s.embedded).toList();
    final full = want.isEmpty ? null : bestSubtitle(side.where((s) => !s.forced), want);
    final i = _audioIndex ?? 0;
    final codec = i < _audio.length ? (_audio[i].codec ?? '').toLowerCase() : '';
    final copy = !(_device?.plays(codec) ?? true)
        ? '${_session.playUrl(item.kind, item.id, height: 2160, audio: i).replaceFirst(RegExp(r'&start=[0-9.]+'), '')}&video=copy'
            '${(_device?.channels ?? 2) >= 6 ? '&channels=6' : ''}'
        : null;
    Future<void> saveAt(Map m) async {
      final pos = ((m['pos'] as num?) ?? 0) / 1000.0;
      final len = ((m['len'] as num?) ?? 0) / 1000.0;
      if (pos < 5) return;
      try {
        await _session.saveProgressFor(item.kind, item.id, pos, len > 0 ? len : item.lengthSecs);
      } catch (_) {}
    }
    _native.setMethodCallHandler((call) async {
      if (call.method == 'hdrProgress') await saveAt(call.arguments as Map);
    });
    screensaverHold.value = true;
    try {
      final r = await _native.invokeMapMethod<String, Object?>('playHdr', {
        'url': _session.playUrl(item.kind, item.id),
        'title': item.subtitle == null ? item.title : '${item.title} · ${item.subtitle}',
        'startMs': (start * 1000).round(),
        'subLang': want,
        'subUrls': [for (final s in side) s.url],
        'subLangs': [for (final s in side) s.language ?? ''],
        'subDefault': full == null ? -1 : side.indexOf(full),
        'subFormats': [for (final s in side) s.format],
        // DTS or TrueHD: this player can't play it, so the server sends
        // the same picture (4K HDR as it is) with the sound as AAC.
        'copyUrl': ?copy,
        'night': _session.nightMode,
        'lengthMs': ((item.lengthSecs ?? 0) * 1000).round(),
      });
      if (r != null) {
        await saveAt(r);
        if (r['ended'] == true) {
          try {
            await _session.setWatchedFor(item.kind, item.id, true);
          } catch (_) {}
        }
      }
    } catch (e) {
      debugPrint('HDR player: $e');
    }
    screensaverHold.value = false;
    if (mounted) Navigator.of(context).maybePop();
  }

  /// Surround on a surround TV, the stereo track everywhere else, unless
  /// the user chose otherwise for this device.
  int? _pickAudio(List<(int, String?, String?)> tracks) {
    if (tracks.isEmpty) return null;
    final group = widget.item.group;
    final last = group == null ? null : _session.lastPick('audio', group);
    final want = switch (last ?? _session.audioChoice) {
      'surround' => true,
      'stereo' => false,
      _ => (_device?.channels ?? 2) > 2,
    };
    // Never start on a commentary track when there is anything else.
    final commentary = RegExp(r'commentary|kommentar', caseSensitive: false);
    final usable = [
      for (var i = 0; i < tracks.length; i++)
        if (!commentary.hasMatch(tracks[i].$2 ?? '')) i
    ];
    var pool = usable.isEmpty ? [for (var i = 0; i < tracks.length; i++) i] : usable;
    // The person's audio language, when the film has it.
    final lang = _session.audioLang;
    if (lang != 'auto' && last == null) {
      final codes = lang == 'sv' ? const ['sv', 'swe', 'sve'] : const ['en', 'eng'];
      final mine = pool.where((i) => codes.contains(tracks[i].$3?.toLowerCase())).toList();
      if (mine.isNotEmpty) pool = mine;
    }
    var best = pool.first;
    for (final i in pool) {
      final ch = tracks[i].$1, bc = tracks[best].$1;
      if (want ? ch > bc : (ch == 2 && bc != 2)) best = i;
    }
    return best;
  }

  /// Plays from [start]. The file as it is starts at the key picture just
  /// before that, up to 10 seconds earlier, which shows at once; [exact]
  /// first decodes up to the very spot.
  Future<void> _open(double start, {bool exact = false, bool Function()? play}) async {
    final item = widget.item;
    final mpv = _player.platform;
    _goOn = start;
    _stall.reset();
    if (mpv is NativePlayer) {
      try {
        // A short break in the connection: mpv picks up where it was, with
        // what it has in memory playing on meanwhile. (Not for a converted
        // stream, which can't be picked up half-way.)
        await mpv.setProperty('stream-lavf-o', _height == null && item.localFile == null ? 'reconnect=1,reconnect_on_network_error=1,reconnect_delay_max=4' : '');
        await mpv.setProperty('hr-seek', _height == null && !exact ? 'no' : 'yes');
      } catch (_) {}
    }
    if (_height == null) {
      _offset = 0;
      if (_exo && !exact && start > 0) start = keyPictureBefore(_keyPics, start) ?? start;
      await _player.open(Media(item.localFile ?? _session.playUrl(item.kind, item.id), start: Duration(milliseconds: (start * 1000).round())));
    } else {
      // A copied picture can only start at a key picture: ask for just after
      // one, so picture, sound and subtitles agree on where they are.
      final key = _copy && start > 0 ? keyPictureBefore(_keyPics, start) : null;
      if (key != null) start = key;
      _offset = start;
      var url = _session.playUrl(item.kind, item.id, height: _height, start: key == null || key == 0 ? start : key + 0.1, audio: _audioIndex);
      if ((_device?.channels ?? 2) >= 6) url += '&channels=6';
      if (_copy) url += '&video=copy';
      if (_burn != null && !_copy) url += '&burn=${_burn!.burn}';
      if (_session.nightMode && NightSound.byServer) url += '&night=1';
      final np = _player.platform;
      if (np is NativePlayer) {
        // Keep what was already played in memory, so jumping back a little
        // doesn't restart the conversion.
        try {
          await np.setProperty('force-seekable', 'yes');
          if (!_desktop) await np.setProperty('demuxer-max-back-bytes', Device.lite ? '48MiB' : Device.isPhone ? '64MiB' : '160MiB');
        } catch (_) {}
      }
      await _player.open(Media(url), play: play?.call() ?? true);
      // A new conversion starts at 0, so the subtitles move back with it.
      await _subDelay();
      final sub = _sideSub;
      // (Not waited for: the picture is there long before a slow answer.)
      if (sub != null) unawaited(_useSideSub(sub));
    }
  }

  bool? _mpvSubs;
  /// The file's own Blu-ray subtitle track that a DVD-picture copy from the
  /// server stands in for (Android: media_kit's libmpv has no PGS decoder).
  String? _pgsFor;
  static const _dvdCopy = 'palantiri-picture';
  Future<void> _pictureSubs(SubtitleTrack t) async {
    final c = (t.codec ?? '').toLowerCase();
    final copy = t.uri && t.title == _dvdCopy;
    // The Chromecast's picture goes straight to the screen, so mpv can't
    // draw on it: the server does.
    if (Device.lite && _height == null && !t.uri && (t.image == true || c.contains('pgs') || c.contains('dvd'))) {
      final n = int.tryParse(t.id);
      final pic = _picSubs.where((s) => s.burn == (n ?? 0) - 1).firstOrNull;
      if (pic != null) return _drawIn(pic);
    }
    if (!copy) _pgsFor = null;
    if (!_exo && (Platform.isAndroid || const bool.fromEnvironment('PALANTIRI_PGS_COPY')) && !t.uri && c.contains('pgs') && _height == null && widget.item.localFile == null) {
      final n = int.tryParse(t.id);
      if (n != null && n > 0) {
        _pgsFor = t.id;
        final kind = widget.item.kind == MediaKind.episode ? 'episodes' : 'movies';
        final url = '${serverBase(baseUrl: _session.serverUrl)}/api/$kind/${widget.item.id}/picture-sub/${n - 1}'
            '?token=${Uri.encodeQueryComponent(_session.linkKey)}';
        final keep = t.id;
        await _player.setSubtitleTrack(SubtitleTrack.uri(url, title: _dvdCopy, language: t.language));
        _pgsFor = keep;
        return;
      }
    }
    final picture = copy || t.image == true || c.contains('pgs') || c.contains('dvd') || c.contains('dvb') || c == 'xsub';
    if (picture == _mpvSubs) return;
    _mpvSubs = picture;
    final p = _player.platform;
    if (p is NativePlayer) {
      try {
        await p.setProperty('sub-visibility', picture ? 'yes' : 'no');
      } catch (_) {}
    }
  }

  Future<void> _subDelay() async {
    final p = _player.platform;
    if (p is NativePlayer) {
      try {
        await p.setProperty('sub-delay', (-_offset).toStringAsFixed(3));
      } catch (_) {}
    }
  }

  /// Picture subtitles this device can't show: the server draws them into a
  /// converted picture, which starts again at the same place.
  Future<void> _drawIn(SubtitleInfo s) async {
    final at = _position;
    if (_height == null) _fileLength = _duration;
    if (_height == null || _copy) _height = Device.lite ? 720 : 1080;
    _copy = _copyForNight = false;
    _sideSub = null;
    _dropSub();
    _burn = s;
    await _player.setSubtitleTrack(SubtitleTrack.no());
    await _open(at);
    if (mounted) setState(() {});
  }

  /// Back to a picture without them, with [then] as text or nothing.
  Future<void> _undraw(SubtitleInfo? then) async {
    _dropSub();
    _burn = null;
    _sideSub = then;
    await _open(_position);
    if (mounted) setState(() {});
  }

  /// Whatever was on its way isn't wanted any more.
  void _dropSub() {
    _subAsk++;
    _subComing = null;
  }

  Future<void> _useSideSub(SubtitleInfo s) async {
    _sideSub = _height == null ? null : s;
    _dropSub();
    final ask = _subAsk;
    _subComing = s;
    // Pulling them out of a big film can take the server longer than the
    // players wait (mpv: 5 seconds, then no subtitles at all).
    final ready = await subtitlesReady(Uri.parse(s.url), wanted: () => mounted && ask == _subAsk);
    if (!mounted || ask != _subAsk) return;
    _subComing = null;
    if (!ready) {
      _sideSub = null;
      _trouble.add('no subtitles from ${s.url}');
      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(tr("The subtitles couldn't be fetched. Choose them again to retry."))));
      setState(() {});
      return;
    }
    var url = s.url;
    if (_exo) {
      // Android's player can't delay subtitles: for a stream that starts
      // part-way in, the server moves the cues (as WebVTT) instead.
      if (_height != null) url += '${url.contains('?') ? '&' : '?'}shift=${_offset.toStringAsFixed(2)}';
      url += '#fmt=${_height != null || s.embedded ? 'vtt' : s.format}';
    }
    await _player.setSubtitleTrack(SubtitleTrack.uri(url, title: s.language, language: s.language));
  }

  /// The subtitle language to start with; null for none.
  String? get _wantedSub => wantedSub(_session, widget.item);

  static String? wantedSub(Session session, Playable item) {
    final group = item.group;
    final want = (group == null ? null : session.lastPick('sub', group)) ?? session.user?.subLang;
    return want == null || want.isEmpty || want == 'off' ? null : want;
  }

  /// Turns on subtitles in the person's language, if the film has them:
  /// full subtitles before forced ones, text before pictures, and the
  /// film's own before files next to it.
  void _pickSubtitles(List<SubtitleTrack> inFile) {
    final want = _wantedSub;
    if (want == null || _burn != null) return;
    final own = inFile.where((t) => isLanguage(want, language: t.language, title: t.title)).toList()
      ..sort((a, b) => _rankOwn(a) - _rankOwn(b));
    final side = bestSubtitle(_sideSubs.where((s) => _height != null || !s.embedded), want);
    if (own.isNotEmpty && (side == null || _rankOwn(own.first) <= subtitleRank(side))) {
      _player.setSubtitleTrack(own.first);
    } else if (side != null) {
      _useSideSub(side);
    }
  }

  /// Pictures (Blu-ray, DVD) rather than text.
  static bool _isPicture(SubtitleTrack t) => t.image == true || isPictureCodec(t.codec);

  /// As [subtitleRank], for a track in the film. The server knows which of
  /// them only hold the forced lines when the track's name doesn't say.
  int _rankOwn(SubtitleTrack t) {
    final n = int.tryParse(t.id);
    final text = _sideSubs.where((s) => s.embedded && t.language != null && isLanguage(t.language!, language: s.language));
    final forced = (t.title ?? '').toLowerCase().contains('forced') ||
        (_isPicture(t)
            ? n != null && _picSubs.any((s) => s.burn == n - 1 && s.forced)
            : text.isNotEmpty && text.every((s) => s.forced));
    return (forced ? 2 : 0) + (_isPicture(t) ? 1 : 0);
  }

  /// Whether there is text to show instead of a picture track.
  bool _hasText(String? language, {required bool forced}) =>
      language != null && _sideSubs.any((s) => s.forced == forced && isLanguage(language, language: s.language));

  /// The chapter playing at [secs], e.g. "Chapter 4 · The Mines", or null.
  String? _chapterAt(double secs) {
    if (_chapters.isEmpty) return null;
    var i = -1;
    for (var k = 0; k < _chapters.length; k++) {
      if (_chapters[k].start <= secs + 0.5) i = k;
    }
    if (i < 0) return null;
    final t = _chapters[i].title;
    return t == null || RegExp(r'^(chapter )?\d+$', caseSensitive: false).hasMatch(t.trim()) ? tr('Chapter {0}', [i + 1]) : tr('Chapter {0} · {1}', [i + 1, t]);
  }

  static String _langName(String? code) {
    if (code == null || code.isEmpty) return tr('Subtitle');
    for (final l in subtitleLanguages) {
      if (isLanguage(l.code, language: code)) return l.name;
    }
    return code.toUpperCase();
  }

  String? _sleepLabel() {
    if (_sleepAtEnd) return tr('Stops at the end');
    final at = _sleepAt;
    if (at == null) return null;
    final m = at.difference(DateTime.now()).inMinutes + 1;
    return tr('Stops in {0} min', [m]);
  }

  /// The sleep timer goes along to the next episode or film.
  static DateTime? _sleepOn;
  /// How fast it plays; goes along to the next episode, not to other films.
  static double _rateOn = 1;
  double _rate = 1;

  void _keepSleep() {
    final at = _sleepOn;
    _sleepOn = null;
    if (at == null || !mounted) return;
    final left = at.difference(DateTime.now());
    setState(() => _sleepAt = at);
    _sleepIn(left.isNegative ? const Duration(seconds: 1) : left);
  }

  void _sleepIn(Duration left) {
    _sleepTimer?.cancel();
    _sleepTimer = Timer(left, () {
      if (!mounted) return;
      _player.pause();
      _save();
      setState(() => _sleepAt = null);
    });
  }

  /// 0 = off, -1 = at the end, else minutes from now.
  void _setSleep(int mins) {
    _sleepTimer?.cancel();
    setState(() {
      _sleepAtEnd = mins == -1;
      _sleepAt = mins > 0 ? DateTime.now().add(Duration(minutes: mins)) : null;
    });
    if (mins > 0) _sleepIn(Duration(minutes: mins));
  }

  void _remember(String what, String v) {
    final g = widget.item.group;
    if (g != null) _session.setLastPick(what, g, v);
  }

  double get _position => _offset + _player.state.position.inMilliseconds / 1000;
  double? get _duration {
    final d = _player.state.duration.inMilliseconds / 1000;
    // A converted stream grows as it plays, so its length means nothing.
    if (_height != null) return widget.item.lengthSecs ?? _fileLength;
    return d > 0 ? d + _offset : widget.item.lengthSecs;
  }

  /// Skip intro while the intro plays; the Next episode card once the
  /// end credits start.
  void _markers() {
    if (!mounted || _seekTarget != null) return;
    final item = widget.item;
    final pos = _position;
    final s = item.introStart, e = item.introEnd;
    final intro = s != null && e != null && pos >= s && pos < e - 1.5;
    final r = _recap;
    final recap = !intro && r != null && pos >= r.$1 && pos < r.$2 - 1.5;
    if ((intro || recap) != _inIntro || recap != _inRecap) {
      setState(() {
        _inIntro = intro || recap;
        _inRecap = recap;
      });
    }
    final c = item.creditsStart;
    if (c != null && pos >= c && _next != null && !_nextShown && !_nextDismissed) _showNext(15);
    if (item.kind == MediaKind.movie && !_filmCardDone && (_nextFilm != null || _session.token != null)) {
      final fc = _filmCredits;
      final on = fc != null && pos >= fc && pos < (_duration ?? 0) - 2;
      if (on != _filmCard) setState(() => _filmCard = on);
    }
    // Two minutes before the end (or the credits): the server gets the
    // next episode ready, so it starts at once.
    final next = _next;
    final len = _duration ?? 0;
    if (next != null && !_prepared && len > 0 && pos >= (c ?? len) - 120) {
      _prepared = true;
      _prepareNext(next.id);
      FilmFacts.ahead(_session, MediaKind.episode, next.id);
    }
    // In the last minute it is opened too, paused at its first picture.
    if (!_nextLoaded && len > 0 && _desktop) {
      final film = _nextFilm, fc = _filmCredits;
      if (next != null && pos >= (c ?? len) - 60) {
        _nextLoaded = true;
        WarmPlayer.load(_session, Playable.episode(next));
      } else if (next == null && film != null && fc != null && pos >= fc) {
        _nextLoaded = true;
        WarmPlayer.load(_session, Playable.film(film));
      }
    }
  }

  bool _prepared = false;
  bool _nextLoaded = false;

  // ---- films: a card when the end credits start ----
  Film? _nextFilm;
  bool _nextFilmFromSeries = false;
  bool _filmCard = false;
  bool _filmCardDone = false;

  /// The next film of its series (collection), else the most alike one.
  Future<void> _findNextFilm() async {
    try {
      final f = await _session.film(widget.item.id);
      Film? pick;
      if (f.collectionId != null) {
        final c = await _session.collection(f.collectionId!);
        final list = [...c.films]..sort((a, b) => (a.year ?? 0).compareTo(b.year ?? 0));
        final i = list.indexWhere((x) => x.id == f.id);
        if (i >= 0 && i + 1 < list.length) {
          pick = list[i + 1];
          _nextFilmFromSeries = true;
        }
      }
      if (pick == null) {
        final more = await filmMore(baseUrl: _session.serverUrl, token: _session.token!, id: f.id);
        pick = more.similar.where((x) => !x.watched).firstOrNull ?? more.similar.firstOrNull;
      }
      if (mounted) setState(() => _nextFilm = pick);
    } catch (_) {}
  }

  /// Where a film's end credits start: a chapter called that, else the
  /// last two and a half minutes of a feature-length film.
  double? get _filmCredits {
    for (final c in _chapters.reversed) {
      if ((c.title ?? '').toLowerCase().contains('credit')) return c.start;
    }
    final len = _duration ?? 0;
    return len > 2400 ? len - 150 : null;
  }

  void _playNextFilm() {
    final f = _nextFilm;
    if (f == null) return;
    _sleepOn = _sleepAt;
    _rateOn = _rate;
    Navigator.of(context).pushReplacement(PageRouteBuilder(
      pageBuilder: (_, _, _) => PlayerPage(item: Playable.film(f), resume: true),
      transitionsBuilder: (_, a, _, c) => FadeTransition(opacity: a, child: c),
    ));
  }

  void _closeFilmCard() => setState(() {
        _filmCard = false;
        _filmCardDone = true;
      });

  Future<void> _prepareNext(int id) async {
    final c = HttpClient()..connectionTimeout = const Duration(seconds: 5);
    try {
      final req = await c.postUrl(Uri.parse('${serverBase(baseUrl: _session.serverUrl)}/api/episodes/$id/prepare'));
      req.headers.set(HttpHeaders.authorizationHeader, 'Bearer ${_session.token}');
      await (await req.close()).drain<void>();
    } catch (_) {
    } finally {
      c.close();
    }
  }

  void _skipIntro() {
    final e = _inRecap ? _recap?.$2 : widget.item.introEnd;
    if (e == null) return;
    setState(() => _inIntro = false);
    _jump(e - _position, exact: true);
    if (_tv) _poke();
  }

  /// The Next episode card; it counts down and plays on by itself when the
  /// person has "play the next episode" on.
  void _showNext(int seconds) {
    // Sleep timer "at the end": no next episode.
    if (_next == null || _sleepAtEnd || _asking) return;
    _countdownTimer?.cancel();
    // This was the third in a row that nobody touched: maybe asleep.
    if (_alone >= 2 && _session.autoplayNext && _session.stillWatching && Party.active.value == null) {
      setState(() {
        _asking = true;
        _onDone = false;
      });
      return;
    }
    final auto = _session.autoplayNext;
    setState(() {
      _nextShown = true;
      _countdown = auto ? seconds : null;
    });
    if (!auto) return;
    _countdownTimer = Timer.periodic(const Duration(seconds: 1), (t) {
      if (!mounted) return t.cancel();
      if (_away) return; // nothing starts behind the TV's own menu
      if ((_countdown ?? 0) <= 1) {
        t.cancel();
        _playNext(alone: true);
      } else {
        setState(() => _countdown = _countdown! - 1);
      }
    });
  }

  /// The answer to "Still watching?".
  void _answer(bool on) {
    if (on) return _playNext();
    Navigator.of(context).maybePop();
  }

  void _closeNext() {
    _countdownTimer?.cancel();
    setState(() {
      _nextShown = false;
      _nextDismissed = true;
      _countdown = null;
    });
    if (_tv) _keys.requestFocus();
  }

  /// TV: the remote must always reach the player. Nothing else on this page
  /// takes the focus, so whenever it has wandered off (and no panel is
  /// open over the player) it comes straight back.
  void _keepKeys() {
    if (!mounted || _keys.hasFocus) return;
    final route = ModalRoute.of(context);
    if (route == null || !route.isCurrent) return; // a panel or dialog is open
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && !_keys.hasFocus && (ModalRoute.of(context)?.isCurrent ?? false)) _keys.requestFocus();
    });
  }

  void _poke() {
    _hideOverlay?.cancel();
    if (!_overlay) setState(() => _overlay = true);
    // A screen reader needs time to find the buttons, so there they stay.
    if (WidgetsBinding.instance.platformDispatcher.accessibilityFeatures.accessibleNavigation) return;
    _hideOverlay = Timer(const Duration(seconds: 4), () {
      if (mounted && _player.state.playing && _seekTarget == null) setState(() => _overlay = false);
    });
  }

  /// The remote's left/right: each press moves a target on the bar, and
  /// the player jumps there once, when the presses stop. (Sending mpv a
  /// seek for every press, or for a held button's repeats, piled them up
  /// and froze the picture on 4K.)
  void _seekBy(double by) {
    _poke();
    final len = _duration;
    var t = (_seekTarget ?? _from) + by;
    t = t.clamp(0, len == null ? double.infinity : (len - 5).clamp(0, double.infinity)).toDouble();
    setState(() => _seekTarget = t);
    _commitSoon(600);
  }

  /// The first press jumps at once; more presses right after it, a held
  /// button, or a drag along the bar are gathered into one jump, made when
  /// they stop: every jump has the TV start its picture and sound over, and
  /// one after another they brought it to a standstill. A converted stream
  /// always waits [converted] ms, as every jump there starts a new conversion.
  void _commitSoon(int converted) {
    _seekCommit?.cancel();
    final now = DateTime.now();
    final alone = !_held && now.difference(_lastStep) > const Duration(milliseconds: 600);
    _lastStep = now;
    if (_height == null && _seeking == null && alone) {
      _commitSeek();
      return;
    }
    // (Letting go of a held button jumps at once, see [_onKey].)
    _seekCommit = Timer(Duration(milliseconds: _held ? 900 : _height == null ? 350 : converted), _commitSeek);
  }

  /// When the target was last moved, and whether by a button held down.
  DateTime _lastStep = DateTime(2000);
  bool _held = false;

  Future<void>? _seeking;
  DateTime _lastRepeat = DateTime(2000);

  Future<void> _commitSeek() async {
    // One jump at a time; a newer target waits for the one under way.
    while (_seeking != null) {
      await _seeking;
    }
    // Android's player takes a jump and loads it afterwards: the next one
    // waits until the picture is there, so a TV never has two under way.
    if (_exo && _dragFrom == null && _player.state.buffering && DateTime.now().difference(_landedAt) < const Duration(seconds: 3)) {
      _seekCommit?.cancel();
      _seekCommit = Timer(const Duration(milliseconds: 150), _commitSeek);
      return;
    }
    final target = _seekTarget;
    if (target == null || !mounted) return;
    // Paused: the chapter strip follows to where it jumped.
    if (_big && _hasPlayed && !_player.state.playing && _row != 1) {
      _chap = _chapterIndex(target);
      _scrollStrip();
    }
    var landed = target;
    final f = _height == null
        ? _seekFile(target).then((t) => landed = t)
        : _seekConverted(target);
    _seeking = f;
    try {
      await f;
    } catch (_) {}
    _seeking = null;
    _tellParty(landed);
    // Another press came in meanwhile: that one commits by itself.
    if (mounted && _seekTarget == target && _dragFrom == null) setState(() => _seekTarget = null);
    _poke();
  }

  KeyEventResult _onKey(FocusNode _, KeyEvent e) {
    if (e is KeyUpEvent && _held) {
      _held = false;
      if (_seekTarget != null) {
        _seekCommit?.cancel();
        _commitSeek();
      }
    }
    if (!_big || e is KeyUpEvent) return KeyEventResult.ignored;
    final k = e.logicalKey;
    final repeat = e is KeyRepeatEvent;
    if (_asking) {
      if (k == LogicalKeyboardKey.arrowRight || k == LogicalKeyboardKey.arrowLeft) {
        setState(() => _onDone = k == LogicalKeyboardKey.arrowRight);
        return KeyEventResult.handled;
      }
      if (k == LogicalKeyboardKey.select || k == LogicalKeyboardKey.enter || k == LogicalKeyboardKey.space || k == LogicalKeyboardKey.gameButtonA || k == LogicalKeyboardKey.mediaPlayPause) {
        if (!repeat) _answer(!_onDone);
        return KeyEventResult.handled;
      }
    }
    if (_desktop) {
      // Computers: full screen, sound, and Escape.
      if ((k == LogicalKeyboardKey.keyF || k == LogicalKeyboardKey.f11) && !repeat) {
        _toggleFullscreen();
        return KeyEventResult.handled;
      }
      if (k == LogicalKeyboardKey.escape) {
        if (_fullscreen) {
          _toggleFullscreen();
        } else {
          Navigator.of(context).maybePop();
        }
        return KeyEventResult.handled;
      }
      if (k == LogicalKeyboardKey.keyM && !repeat) {
        _player.setVolume(_player.state.volume > 0 ? 0 : 100);
        _poke();
        return KeyEventResult.handled;
      }
    }
    if (k == LogicalKeyboardKey.select || k == LogicalKeyboardKey.enter || k == LogicalKeyboardKey.space ||
        k == LogicalKeyboardKey.mediaPlayPause || k == LogicalKeyboardKey.gameButtonA) {
      if (repeat) return KeyEventResult.handled;
      if (_nextShown) {
        // The Next episode card: OK plays it.
        _playNext();
        return KeyEventResult.handled;
      }
      if (_filmCard && !_pauseScreen && _nextFilm != null && k != LogicalKeyboardKey.mediaPlayPause) {
        _playNextFilm();
        return KeyEventResult.handled;
      }
      if (_inIntro && k != LogicalKeyboardKey.mediaPlayPause) {
        _skipIntro();
        return KeyEventResult.handled;
      }
      if (_pauseScreen && k != LogicalKeyboardKey.mediaPlayPause) {
        _pressPaused();
        return KeyEventResult.handled;
      }
      _player.playOrPause();
      _poke();
      return KeyEventResult.handled;
    }
    if (_pauseScreen && _row >= 0) {
      final step = k == LogicalKeyboardKey.arrowLeft ? -1 : (k == LogicalKeyboardKey.arrowRight ? 1 : 0);
      if (step != 0) {
        setState(() {
          if (_row == 0) {
            _btn = (_btn + step).clamp(0, _buttons.length - 1);
          } else {
            _chap = (_chap + step).clamp(0, _chapters.length - 1);
          }
        });
        if (_row == 1) _scrollStrip();
        return KeyEventResult.handled;
      }
      if (k == LogicalKeyboardKey.arrowDown && !repeat) {
        if (_row == 0 && _chapters.length > 1) {
          setState(() => _row = 1);
          _scrollStrip(jump: true);
        }
        return KeyEventResult.handled;
      }
      if (k == LogicalKeyboardKey.arrowUp && !repeat) {
        setState(() => _row -= 1);
        return KeyEventResult.handled;
      }
    }
    if (_pauseScreen && _row < 0 && k == LogicalKeyboardKey.arrowDown && !repeat) {
      setState(() => _row = 0);
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.mediaPlay) {
      _player.play();
      _poke();
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.mediaPause) {
      _player.pause();
      _poke();
      return KeyEventResult.handled;
    }
    // A held button repeats ~30 times a second; take a step every 150 ms
    // so the target moves at a pace you can follow and stop on.
    if (repeat && (k == LogicalKeyboardKey.arrowLeft || k == LogicalKeyboardKey.arrowRight ||
        k == LogicalKeyboardKey.mediaRewind || k == LogicalKeyboardKey.mediaFastForward)) {
      final now = DateTime.now();
      if (now.difference(_lastRepeat) < const Duration(milliseconds: 150)) return KeyEventResult.handled;
      _lastRepeat = now;
    }
    _held = repeat && (k == LogicalKeyboardKey.arrowLeft || k == LogicalKeyboardKey.arrowRight ||
        k == LogicalKeyboardKey.mediaRewind || k == LogicalKeyboardKey.mediaFastForward);
    if (k == LogicalKeyboardKey.arrowLeft || k == LogicalKeyboardKey.mediaRewind) {
      _seekBy(repeat ? -30 : -10);
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.arrowRight || k == LogicalKeyboardKey.mediaFastForward) {
      _seekBy(30);
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.arrowUp) {
      if (_nextShown && !repeat) {
        _closeNext();
        return KeyEventResult.handled;
      }
      if (_filmCard && !_pauseScreen && !repeat) {
        _closeFilmCard();
        return KeyEventResult.handled;
      }
      if (!repeat) _toggleInfo();
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.arrowDown || k == LogicalKeyboardKey.info || k == LogicalKeyboardKey.contextMenu) {
      if (!repeat) _tracks().then((_) => _keys.requestFocus());
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.mediaTrackNext && _next != null) {
      _playNext();
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  /// TV and computers share the big-screen player.
  bool get _big => _tv || _desktop;
  bool _fullscreen = false;
  static const _mkChannel = MethodChannel('com.alexmercerind/media_kit_video');

  Future<void> _toggleFullscreen() async {
    try {
      await _mkChannel.invokeMethod(_fullscreen ? 'Utils.ExitNativeFullscreen' : 'Utils.EnterNativeFullscreen');
      if (mounted) setState(() => _fullscreen = !_fullscreen);
    } catch (_) {}
  }

  bool get _pauseScreen => _big && _hasPlayed && !_player.state.playing && _seekTarget == null && !_reconnect.busy;

  List<(IconData, String)> get _buttons => [
        (Icons.play_arrow_rounded, tr('Resume')),
        (Icons.subtitles_outlined, tr('Audio & subtitles')),
        if (_next != null) (Icons.skip_next_rounded, tr('Next episode')),
        (Icons.replay_rounded, tr('Start over')),
      ];

  int _chapterIndex(double secs) {
    var i = 0;
    for (var k = 0; k < _chapters.length; k++) {
      if (_chapters[k].start <= secs + 0.5) i = k;
    }
    return i;
  }

  static const double _cardW = 150, _cardGap = 12;

  void _scrollStrip({bool jump = false}) {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!_strip.hasClients) return;
      final to = ((_chap - 1) * (_cardW + _cardGap)).clamp(0, _strip.position.maxScrollExtent).toDouble();
      jump ? _strip.jumpTo(to) : _strip.animateTo(to, duration: const Duration(milliseconds: 220), curve: Curves.easeOutCubic);
    });
  }

  void _pressPaused() {
    if (_row == 1 && _chap < _chapters.length) {
      _jumpTo(_chapters[_chap].start);
      _player.play();
      return;
    }
    if (_row < 0) {
      _player.play();
      return;
    }
    switch (_buttons[_btn].$1) {
      case Icons.subtitles_outlined:
        _tracks().then((_) => _keys.requestFocus());
      case Icons.skip_next_rounded:
        _playNext();
      case Icons.replay_rounded:
        _jumpTo(0);
        _player.play();
      default:
        _player.play();
    }
    _poke();
  }

  /// A jump from the pause screen (a chapter, the start).
  void _jumpTo(double secs) {
    _seekCommit?.cancel();
    _jumpPlays = _height != null;
    setState(() => _seekTarget = secs);
    _commitSeek();
  }

  /// The next jump in a converted film plays on, though it is paused now.
  bool _jumpPlays = false;

  Future<void> _loadDetails() async {
    final item = widget.item;
    final facts = <String>[];
    String? story;
    try {
      if (item.kind == MediaKind.movie) {
        final f = await _session.film(item.id);
        story = f.overview;
        if (f.year != null) facts.add('${f.year}');
        if (f.runtimeMin != null) facts.add(_runtime(f.runtimeMin!));
        if ((f.certification ?? '').isNotEmpty) facts.add(RegExp(r'^\d+$').hasMatch(f.certification!) ? '${f.certification}+' : f.certification!);
      } else if (item.kind == MediaKind.episode) {
        final e = (await _session.episode(item.id)).episode;
        story = e.overview;
        facts.add(tr('Season {0} · Episode {1}', [e.season, e.episode]));
        if (e.runtimeMin != null) facts.add(_runtime(e.runtimeMin!));
      }
    } catch (_) {}
    if (_hdrPic) facts.add('HDR');
    final a = _audioIndex == null || _audioIndex! >= _audio.length ? null : _audio[_audioIndex!];
    if (a != null) {
      final ch = a.channels;
      final lang = a.language == null || a.language!.isEmpty ? null : _langName(a.language);
      final sound = [if (lang != null && lang != tr('Subtitle')) lang, if (ch != null) ch >= 8 ? '7.1' : (ch >= 6 ? '5.1' : (ch == 2 ? 'stereo' : '$ch ch'))].join(' ');
      if (sound.isNotEmpty) facts.add(sound);
    }
    if (!mounted) return;
    setState(() {
      _story = story;
      _facts = facts;
    });
  }

  /// [_facts] with Dolby Vision for HDR once the decoder shows it. (They are
  /// gathered before it has started; a screen without it plays the HDR.)
  List<String> get _factsNow {
    final exo = _player.platform;
    final vision = exo is ExoPlatformPlayer && exo.vision && exo.visionOn;
    return [for (final f in _facts) vision && f == 'HDR' ? 'Dolby Vision' : f];
  }

  static String _runtime(int min) => min >= 60 ? '${min ~/ 60} h ${min % 60} min' : '$min min';

  static String _endsAt(double left) {
    final t = DateTime.now().add(Duration(seconds: left.round()));
    return '${t.hour.toString().padLeft(2, '0')}:${t.minute.toString().padLeft(2, '0')}';
  }

  void _toggleInfo() {
    setState(() => _info = !_info);
    _infoTimer?.cancel();
    if (_info) {
      _refreshInfo();
      _infoTimer = Timer.periodic(const Duration(seconds: 2), (_) => _refreshInfo());
    }
  }

  Future<void> _refreshInfo() async {
    final rows = <(String, String)>[];
    final np = _player.platform;
    if (np is NativePlayer) {
      Future<String> p(String name) => np.getProperty(name).catchError((_) => '');
      final w = await p('video-params/w'), h = await p('video-params/h');
      final hw = await p('hwdec-current');
      rows.add((tr('Picture'), '${(await p('video-codec')).split(' / ').first}  ${w}x$h'));
      rows.add((tr('Decoder'), hw.isEmpty || hw == 'no' ? tr('software (CPU)') : tr('hardware ({0})', [hw])));
      if (_hdrOut != null) {
        final light = double.tryParse(await p('video-target-params/max-luma'));
        rows.add(('HDR', [tr('on'), if (light != null) '${light.round()} nits'].join(' · ')));
      }
      rows.add((tr('Frame rate'), double.tryParse(await p('estimated-vf-fps'))?.toStringAsFixed(1) ?? '?'));
      rows.add((tr('Dropped frames'), tr('player {0} · decoder {1}', [await p('frame-drop-count'), await p('decoder-frame-drop-count')])));
      final cache = double.tryParse(await p('demuxer-cache-duration'));
      rows.add((tr('Buffered'), cache == null ? '?' : '${cache.toStringAsFixed(1)} s'));
      rows.add((tr('Sound'), '${await p('audio-codec-name')} · ${await p('audio-params/channel-count')} ch'));
    }
    if (np is ExoPlatformPlayer && np.decoder != null) {
      rows.add((tr('Decoder'), np.decoder!));
      if (np.vision) rows.add(('Dolby Vision', np.visionOn ? tr('on') : tr('off')));
    }
    if (_session.nightMode) rows.add((tr('Night mode'), tr('on')));
    if (_height == null) {
      rows.add((tr('Server'), tr('playing the original file')));
    } else {
      try {
        final c = HttpClient()..connectionTimeout = const Duration(seconds: 4);
        final req = await c.getUrl(Uri.parse('${serverBase(baseUrl: _session.serverUrl)}/api/streams'));
        req.headers.set(HttpHeaders.authorizationHeader, 'Bearer ${_session.token}');
        final res = await req.close();
        final list = jsonDecode(await res.transform(utf8.decoder).join()) as List;
        c.close();
        if (list.isEmpty) {
          rows.add((tr('Server'), tr('no conversion running')));
        } else {
          final x = list.last as Map;
          final speed = (x['speed'] as num?)?.toDouble();
          rows.add((tr('Server'), tr('{0}p on {1}', [x['height'], x['converter']])));
          rows.add((tr('Converting at'), speed == null ? tr('starting…') : '${speed.toStringAsFixed(2)}× ${speed < 1.05 ? tr('(too slow!)') : ''}'));
        }
      } catch (_) {
        rows.add((tr('Server'), tr('couldn’t be asked')));
      }
    }
    rows.addAll([for (final e in _took.entries) (e.key, e.value)]);
    if (mounted && _info) setState(() => _infoRows = rows);
  }

  static String _clock(double secs) {
    final s = secs.round();
    final h = s ~/ 3600, m = (s % 3600) ~/ 60, x = s % 60;
    String two(int v) => v.toString().padLeft(2, '0');
    return h > 0 ? '$h:${two(m)}:${two(x)}' : '$m:${two(x)}';
  }

  Widget _tvControls() {
    return StreamBuilder<Duration>(
      stream: _player.stream.position,
      builder: (context, _) {
        final pos = _seekTarget ?? _position;
        final len = _duration;
        final paused = _pauseScreen;
        final show = paused || _overlay || !_player.state.playing || _seekTarget != null;
        final k = _desktop ? (MediaQuery.sizeOf(context).width / 960).clamp(1.0, 2.2) : 1.0;
        _liftSubtitles(k * (paused ? (_chapters.length > 1 ? 196 : 90) : show ? 112 : 24));
        // TV: the remote does everything. Computers: the mouse works too.
        return IgnorePointer(
          ignoring: _tv || !show,
          child: AnimatedOpacity(
            opacity: show ? 1 : 0,
            duration: const Duration(milliseconds: 300),
            child: Stack(children: [
              // The fades: from the left and from the bottom while paused,
              // only from the bottom (under the bar) while it plays.
              Positioned.fill(
                child: IgnorePointer(child: AnimatedOpacity(
                  opacity: paused ? 1 : 0,
                  duration: const Duration(milliseconds: 300),
                  child: const DecoratedBox(
                    decoration: FadeBox(
                      gradient: SoftFade(
                        colors: [Color(0xD9000000), Color(0x73000000), Color(0x00000000)],
                        stops: [0, 0.32, 0.56],
                      ),
                    ),
                  ),
                )),
              ),
              Positioned.fill(
                child: IgnorePointer(child: DecoratedBox(
                  decoration: FadeBox(
                    gradient: SoftFade(
                      begin: Alignment.bottomCenter,
                      end: Alignment.topCenter,
                      colors: const [Color(0xEB000000), Color(0x66000000), Color(0x00000000)],
                      stops: paused ? const [0, 0.38, 0.58] : const [0, 0.16, 0.32],
                    ),
                  ),
                )),
              ),
              if (_desktop) Positioned(left: 20, right: 20, top: 14, child: _deskTop()),
              if (paused) Positioned(left: 48, top: _desktop ? 64 : 40, width: math.min(_desktop ? 380.0 : 330.0, MediaQuery.sizeOf(context).width - 48 - 20), child: _tvPausedInfo(pos)),
              Positioned(
                left: 48,
                right: 0,
                bottom: paused && _chapters.length > 1 ? 22 : 30,
                child: Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisSize: MainAxisSize.min, children: [
                  if (!paused) ...[
                    Text(widget.item.title, style: const TextStyle(fontFamily: 'Outfit', fontSize: 22, fontWeight: FontWeight.w600, color: Colors.white)),
                    if (_chapterAt(pos) ?? widget.item.subtitle case final sub?)
                      Padding(
                        padding: const EdgeInsets.only(top: 2),
                        child: Text(sub, style: const TextStyle(fontSize: 12.5, color: Pal.quiet)),
                      ),
                    const SizedBox(height: 10),
                  ],
                  // Fast-forwarding: a picture of where it lands, over the bar.
                  if (_seekTarget != null && len != null && len > 0)
                    LayoutBuilder(builder: (context, c) {
                      const w = 200.0;
                      final barW = c.maxWidth - 48 - 72 - 96;
                      final x = 72 + barW * (pos / len).clamp(0, 1) - w / 2;
                      return Padding(
                        padding: EdgeInsets.only(left: x.clamp(0, c.maxWidth - 48 - w).toDouble(), bottom: 10),
                        child: SizedBox(width: w, child: TrickFrame(trick: _trick, secs: pos, width: w, label: _clock(pos))),
                      );
                    }),
                  Padding(
                    padding: const EdgeInsets.only(right: 48),
                    child: Row(children: [
                      SizedBox(
                        width: 72,
                        child: Text(_clock(pos), style: const TextStyle(color: Colors.white, fontSize: 13, fontFeatures: [FontFeature.tabularFigures()])),
                      ),
                      Expanded(
                        child: _desktop && len != null && len > 0
                            ? LayoutBuilder(
                                builder: (context, c) => MouseRegion(
                                  cursor: SystemMouseCursors.click,
                                  child: Semantics(
                                    container: true,
                                    slider: true,
                                    label: tr('Place in the film'),
                                    value: tr('{0} of {1}', [_clock(pos), _clock(len)]),
                                    increasedValue: _clock((pos + 30).clamp(0, len).toDouble()),
                                    decreasedValue: _clock((pos - 30).clamp(0, len).toDouble()),
                                    onIncrease: () => _seekBy(30),
                                    onDecrease: () => _seekBy(-30),
                                    excludeSemantics: true,
                                    child: GestureDetector(
                                    behavior: HitTestBehavior.opaque,
                                    onTapDown: (d) => _barSeek(d.localPosition.dx / c.maxWidth * len),
                                    onHorizontalDragUpdate: (d) => _scrub(d.localPosition.dx / c.maxWidth * len),
                                    onHorizontalDragEnd: (_) => _scrubEnd(),
                                    onHorizontalDragCancel: _scrubEnd,
                                    child: Padding(padding: const EdgeInsets.symmetric(vertical: 6), child: _tvBar(pos, len, focused: paused && _row < 0, shown: show)),
                                  ),
                                  ),
                                ),
                              )
                            : _tvBar(pos, len, focused: paused && _row < 0, shown: show),
                      ),
                      SizedBox(
                        width: 96,
                        child: Text(len == null ? '' : tr('Ends {0}', [_endsAt(len - pos)]),
                            textAlign: TextAlign.right,
                            maxLines: 1,
                            style: const TextStyle(color: Pal.quiet, fontSize: 13, fontFeatures: [FontFeature.tabularFigures()])),
                      ),
                    ]),
                  ),
                  if (paused && _chapters.length > 1) ...[const SizedBox(height: 16), _tvChapterStrip()],
                ]),
              ),
            ]),
          ),
        );
      },
    );
  }

  /// Computers: the mouse picks (hover) and presses (click) like the remote.
  Widget _clickable({required VoidCallback hover, required VoidCallback tap, required Widget child}) => !_desktop
      ? child
      : MouseRegion(
          cursor: SystemMouseCursors.click,
          onEnter: (_) => hover(),
          child: Semantics(container: true, button: true, child: GestureDetector(
            onTap: () {
              hover();
              tap();
            },
            child: child,
          )),
        );

  /// Computers: a click or drag on the bar jumps there (once the mouse rests).
  void _barSeek(double secs) {
    _poke();
    final len = _duration ?? 0;
    setState(() => _seekTarget = secs.clamp(0, (len - 5).clamp(0, double.infinity)).toDouble());
    _commitSoon(350);
  }

  /// Where the film was when a drag along the bar began; null when none.
  double? _dragFrom;

  /// Computers: dragging along the bar. The film follows a few times a
  /// second, always to a key picture, so it is there when the mouse lets go.
  void _scrub(double secs) {
    // Together, everyone would follow every step; a conversion restarts.
    if (_height != null || Party.active.value != null) return _barSeek(secs);
    _dragFrom ??= _from;
    _poke();
    final len = _duration ?? 0;
    setState(() => _seekTarget = secs.clamp(0, (len - 5).clamp(0, double.infinity)).toDouble());
    if (_seekCommit?.isActive != true) _seekCommit = Timer(const Duration(milliseconds: 200), _commitSeek);
  }

  Future<void> _scrubEnd() async {
    if (_dragFrom == null) return;
    _seekCommit?.cancel();
    while (_seeking != null) {
      await _seeking;
    }
    await _commitSeek();
    _dragFrom = null;
    if (mounted) setState(() => _seekTarget = null);
  }

  /// Computers: back on the left; watch together and full screen on the right.
  Widget _deskTop() {
    Widget b(IconData i, String tip, VoidCallback f) =>
        IconButton(tooltip: tip, onPressed: f, iconSize: 20, icon: Icon(i, color: Colors.white));
    return Row(children: [
      b(Icons.arrow_back_rounded, tr('Back'), () => Navigator.of(context).maybePop()),
      const Spacer(),
      if (widget.item.localFile == null) CastButton(onPressed: _castIt, size: 20),
      if (widget.item.localFile == null)
        b(Party.active.value == null ? Icons.group_add_rounded : Icons.groups_rounded, tr('Watch together'), _partyMenu),
      b(Icons.subtitles_outlined, tr('Audio and subtitles'), () => _tracks().then((_) => _keys.requestFocus())),
      b(_fullscreen ? Icons.fullscreen_exit_rounded : Icons.fullscreen_rounded, _fullscreen ? tr('Leave full screen') : tr('Full screen'), _toggleFullscreen),
    ]);
  }

  /// Computers: the TV's layout, made bigger on big windows.
  Widget _scaled(Widget child) => !_desktop
      ? child
      : LayoutBuilder(builder: (context, c) {
          final k = (c.maxWidth / 960).clamp(1.0, 2.2);
          return FittedBox(fit: BoxFit.fill, child: SizedBox(width: c.maxWidth / k, height: c.maxHeight / k, child: child));
        });

  Widget _tvBar(double pos, double? len, {required bool focused, required bool shown}) => WaveLine(
        value: len == null || len <= 0 ? 0 : pos / len,
        moving: shown && _player.state.playing && _seekTarget == null,
        height: 22,
        thick: 4.5,
        knob: focused ? 8 : 6.5,
        focused: focused,
        marks: [
          if (len != null && len > 0)
            for (final ch in _chapters)
              if (ch.start > 1 && ch.start < len - 1) ch.start / len,
        ],
      );

  Widget _tvPausedInfo(double pos) {
    final item = widget.item;
    final chapter = _chapterAt(pos);
    return Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
      Text([tr('Paused'), ?chapter].join(' · ').toUpperCase(),
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: const TextStyle(fontSize: 9.5, letterSpacing: 1.6, fontWeight: FontWeight.w600, color: Color(0xFF9DB4FF))),
      const SizedBox(height: 6),
      Text(item.title, maxLines: 2, overflow: TextOverflow.ellipsis, style: const TextStyle(fontFamily: 'Outfit', fontSize: 30, height: 1.1, fontWeight: FontWeight.w600, letterSpacing: -0.4, color: Colors.white)),
      if (item.subtitle != null && item.kind == MediaKind.episode)
        Padding(
          padding: const EdgeInsets.only(top: 4),
          child: Text(item.subtitle!, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 14, color: Colors.white)),
        ),
      if (_facts.isNotEmpty) ...[
        const SizedBox(height: 10),
        Wrap(spacing: 6, runSpacing: 6, children: [
          for (final f in _factsNow)
            Container(
              padding: const EdgeInsets.symmetric(horizontal: 7, vertical: 3),
              decoration: BoxDecoration(color: const Color(0x21FFFFFF), borderRadius: BorderRadius.circular(12)),
              child: Text(f, style: const TextStyle(fontSize: 10, color: Colors.white)),
            ),
        ]),
      ],
      // A very low window has no room for it above the timeline.
      if ((_story ?? '').isNotEmpty && (_tv || MediaQuery.sizeOf(context).height > 400 * context.textGrowth)) ...[
        const SizedBox(height: 10),
        Text(_story!, maxLines: 3, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 11.5, height: 1.45, color: Pal.quiet)),
      ],
      if (_sleepLabel() case final z?)
        Padding(padding: const EdgeInsets.only(top: 8), child: Text(z, style: const TextStyle(fontSize: 11.5, color: Pal.quiet))),
      const SizedBox(height: 14),
      Wrap(spacing: 4, runSpacing: 6, children: [
        for (var i = 0; i < _buttons.length; i++)
          _clickable(
            hover: () => setState(() {
              _row = 0;
              _btn = i;
            }),
            tap: _pressPaused,
            child: _tvButton(_buttons[i].$1, _buttons[i].$2, _row == 0 && _btn == i),
          ),
      ]),
    ]);
  }

  Widget _tvButton(IconData icon, String label, bool on) => AnimatedContainer(
        duration: const Duration(milliseconds: 150),
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 7),
        decoration: BoxDecoration(color: on ? Colors.white : const Color(0x00FFFFFF), borderRadius: BorderRadius.circular(20)),
        child: Row(mainAxisSize: MainAxisSize.min, children: [
          if (on || icon == Icons.play_arrow_rounded) ...[Icon(icon, size: 16, color: on ? const Color(0xFF111111) : Colors.white), const SizedBox(width: 6)],
          Text(label, style: TextStyle(fontSize: 13, fontWeight: FontWeight.w500, color: on ? const Color(0xFF111111) : Colors.white)),
        ]),
      );

  Widget _tvChapterStrip() {
    return SizedBox(
      height: 84 + 34,
      child: ListView.separated(
        controller: _strip,
        scrollDirection: Axis.horizontal,
        padding: const EdgeInsets.only(right: 48, top: 4),
        clipBehavior: Clip.none,
        itemCount: _chapters.length,
        separatorBuilder: (_, _) => const SizedBox(width: _cardGap),
        itemBuilder: (context, i) {
          final c = _chapters[i];
          final on = _row == 1 && _chap == i;
          final t = c.title;
          final name = t == null || RegExp(r'^(chapter )?\d+$', caseSensitive: false).hasMatch(t.trim()) ? tr('Chapter {0}', [i + 1]) : '${i + 1} · $t';
          return _clickable(
            hover: () => setState(() {
              _row = 1;
              _chap = i;
            }),
            tap: _pressPaused,
            child: SizedBox(
            width: _cardW,
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              AnimatedContainer(
                duration: const Duration(milliseconds: 150),
                height: 84,
                decoration: BoxDecoration(
                  borderRadius: BorderRadius.circular(14),
                  border: Border.all(color: on ? Colors.white : const Color(0x00FFFFFF), width: 2),
                ),
                padding: const EdgeInsets.all(2),
                child: ClipRRect(
                  borderRadius: BorderRadius.circular(11),
                  child: Opacity(opacity: on ? 1 : 0.75, child: TrickThumb(trick: _trick, secs: c.start + 8)),
                ),
              ),
              const SizedBox(height: 6),
              Text(name, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 11, fontWeight: FontWeight.w500, color: Colors.white)),
              Text(_clock(c.start), style: const TextStyle(fontSize: 10, color: Pal.quiet)),
            ]),
          ));
        },
      ),
    );
  }

  Future<void> _save() async {
    // While it reconnects the player itself is at 0.
    final pos = _reconnect.busy && !_stall.played ? _goOn : _position;
    if (pos < 5) return;
    if (widget.item.localFile != null) {
      Downloads.instance.setPosition(widget.item.kind == MediaKind.movie ? 'movie' : 'episode', widget.item.id, pos);
    }
    try {
      await _session.saveProgressFor(widget.item.kind, widget.item.id, pos, _duration);
    } catch (_) {}
  }

  /// Where the film's key pictures are (seconds). A jump to one shows at
  /// once; to anywhere else, everything after the last one has to be
  /// decoded first, up to 10 seconds of 4K in most of our films.
  List<double> _keyPics = const [];

  Future<void> _loadKeyPics() async {
    _keyPics = await FilmFacts.keyPictures(_session, widget.item.kind, widget.item.id) ?? const [];
  }

  /// Jumps in the file as it is and says where it landed: on the key
  /// picture nearest to [secs] if that is close enough for a jump this
  /// long, else (or when [exact]) on the very spot.
  Future<double> _seekFile(double secs, {bool exact = false}) async {
    final by = secs - _from;
    var to = secs;
    var fast = false;
    final p = _player.platform;
    if (_dragFrom != null) {
      // Along the bar: whichever key picture is nearest, once each.
      to = (nearestKeyPicture(_keyPics, secs) ?? secs) + 0.02;
      fast = true;
      if (to == _landed) return to;
    } else if (p is ExoPlatformPlayer) {
      // Android's player knows the key pictures itself; it takes how far
      // off a jump may land. Together, everyone has to land alike.
      p.slack = exact || Party.active.value != null ? 0 : by.abs() >= 25 ? 6 : by.abs() * 0.55;
    } else if (!exact) {
      final key = nearKeyPicture(_keyPics, from: _from, to: secs);
      if (key != null) {
        // A touch past it, so rounding never picks the one before.
        to = key + 0.02;
        fast = true;
      } else if (_keyPics.isEmpty && by.abs() >= 25 && Party.active.value == null) {
        fast = true;
      }
    }
    if (p is NativePlayer) {
      try {
        await p.setProperty('hr-seek', fast ? 'no' : 'yes');
        // Exact: don't draw the frames on the way there.
        await p.setProperty('hr-seek-framedrop', 'yes');
      } catch (_) {}
    }
    _landed = to;
    _landedAt = DateTime.now();
    _time('Last jump took');
    await _player.seek(Duration(milliseconds: (to * 1000).round()));
    return to;
  }

  /// How long the last start or jump took until the picture moved again
  /// (shown in Playback info).
  final Map<String, String> _took = {};
  StreamSubscription<Duration>? _clocking;
  void _time(String what) {
    _clocking?.cancel();
    final w = Stopwatch()..start();
    Duration? first;
    _clocking = _player.stream.position.listen((p) {
      // The first report is the new spot itself; it plays once that moves.
      if (p == Duration.zero) return;
      if (first == null) {
        first = p;
      } else if (p > first! && p - first! < const Duration(seconds: 1)) {
        _took[what] = '${(w.elapsedMilliseconds / 1000).toStringAsFixed(2)} s';
        _clocking?.cancel();
      } else {
        first = p;
      }
    });
  }

  /// Where the last jump went. The player's own clock only follows a moment
  /// later, and the next press has to count from here.
  double _landed = 0;
  DateTime _landedAt = DateTime(2000);
  double get _from => DateTime.now().difference(_landedAt) < const Duration(milliseconds: 700) ? _landed : _position;

  Future<void> _jump(double by, {bool exact = false}) async {
    var to = (_position + by).clamp(0, double.infinity).toDouble();
    if (_height == null) {
      to = await _seekFile(to, exact: exact);
    } else {
      await _seekConverted(to);
    }
    _tellParty(to);
  }

  void _ended() {
    _save();
    if (_sleepAtEnd) {
      // Sleep timer "end of this one": no next episode.
      _sleepAtEnd = false;
      return;
    }
    if (_next == null || _nextDismissed) return;
    // Already counting down from the credits: let it run.
    if (_nextShown && _countdown != null) return;
    if (_session.autoplayNext || !_nextShown) _showNext(10);
  }

  void _playNext({bool alone = false}) {
    final next = _next;
    if (next == null) return;
    _alone = alone ? _alone + 1 : 0;
    _countdownTimer?.cancel();
    _sleepOn = _sleepAt;
    _rateOn = _rate;
    Navigator.of(context).pushReplacement(PageRouteBuilder(
      pageBuilder: (_, _, _) => PlayerPage(item: Playable.episode(next), resume: true),
      transitionsBuilder: (_, a, _, c) => FadeTransition(opacity: a, child: c),
    ));
  }

  /// A TV has no small window: leaving for its own menu, or turning it off,
  /// pauses. Otherwise the sound went on with nothing to see.
  late final AppLifecycleListener _sight;
  bool _away = false;
  void _outOfSight() {
    _away = true;
    // One that is being opened again comes back paused.
    if (_reconnect.busy) _pausedThen = true;
    _pipClosed();
  }

  /// The small window was swiped away: pause, so it doesn't play on unseen.
  void _pipClosed() {
    _player.pause();
    _save();
  }

  @override
  void dispose() {
    if (_started) {
      GestureBinding.instance.pointerRouter.removeGlobalRoute(_touched);
      HardwareKeyboard.instance.removeHandler(_keyed);
    }
    _remote?.stop();
    if (_fullscreen) _mkChannel.invokeMethod('Utils.ExitNativeFullscreen').catchError((_) => null);
    _strip.dispose();
    _clocking?.cancel();
    _sleepTimer?.cancel();
    _infoTimer?.cancel();
    _hideOverlay?.cancel();
    _seekCommit?.cancel();
    FocusManager.instance.removeListener(_keepKeys);
    _keys.dispose();
    _saver?.cancel();
    _countdownTimer?.cancel();
    _followDone?.cancel();
    for (final s in [..._subs, ..._partySubs]) {
      s.cancel();
    }
    _trouble.tell('player: ${widget.item.kind == MediaKind.movie ? 'film' : 'episode'}',
        '${widget.item.title}${widget.item.subtitle == null ? '' : ' · ${widget.item.subtitle}'}${_height == null ? '' : _copy ? tr(' · sound from the server') : tr(' · converted to {0}p', [_height])}');
    screensaverHold.value = false;
    if (Platform.isAndroid || Platform.isIOS) {
      SystemChrome.setEnabledSystemUIMode(SystemUiMode.edgeToEdge);
    }
    Device.pipReady(false);
    Device.pipClosed.removeListener(_pipClosed);
    _trick?.dispose();
    if (Device.isTv) PictureRoom.filmEnds();
    _sight.dispose();
    // It has read where we are; the sound mustn't go on until the server
    // has answered.
    _save();
    final out = _hdrOut;
    if (out == null) {
      _player.dispose();
    } else {
      // Quiet at once; mpv leaves its window before it goes.
      final p = _player;
      unawaited(p.pause());
      unawaited(out.close().whenComplete(p.dispose));
    }
    _stall.dispose();
    _reconnect.dispose();
    _subLiftNow.dispose();
    super.dispose();
  }

  /// The sound tracks to choose from (the tracks panel and the phone remote).
  List<({String id, String label, bool on, VoidCallback pick})> _audioChoices() {
    final t = _player.state.tracks;
    final current = _player.state.track;
    String chan(int? c) => switch (c) { 8 => '7.1', 6 => '5.1', 2 => tr('Stereo'), 1 => tr('Mono'), null => '', _ => '$c ch' };
    return _height == null
        ? [
            for (final a in t.audio.where((a) => a.id != 'auto' && a.id != 'no'))
              (
                id: 'a${a.id}',
                label: '${flagFor(language: a.language, title: a.title)} ${[a.title ?? a.language ?? tr('Track {0}', [a.id]), chan(a.channelscount), a.codec ?? ''].where((s) => s.isNotEmpty).join(' · ')}'.trim(),
                on: current.audio.id == a.id,
                pick: () {
                  _player.setAudioTrack(a);
                  _remember('audio', (a.channelscount ?? 2) > 2 ? 'surround' : 'stereo');
                  if (_session.nightMode || _rate != 1) _nightDolby(a);
                },
              ),
          ]
        : [
            for (final a in _audio)
              (
                id: 'c${a.index}',
                label: '${flagFor(language: a.language, title: a.title)} ${[a.title ?? a.language ?? tr('Track {0}', [a.index + 1]), chan(a.channels?.toInt()), a.codec ?? ''].where((s) => s.isNotEmpty).join(' · ')}'.trim(),
                on: _audioIndex == a.index,
                pick: () {
                  _audioIndex = a.index;
                  _remember('audio', (a.channels ?? 2) > 2 ? 'surround' : 'stereo');
                  _open(_position);
                },
              ),
          ];
  }

  /// The subtitles to choose from, Off first.
  List<({String id, String label, bool on, VoidCallback pick})> _subChoices() {
    final t = _player.state.tracks;
    final current = _player.state.track;
    final embedded = _height == null ? t.subtitle.where((s) => s.id != 'auto' && s.id != 'no' && s.title != _dvdCopy).toList() : <SubtitleTrack>[];
    return [
      (
        id: '',
        label: tr('Off'),
        // (A converted stream carries none of its own, whatever the player says.)
        on: _burn == null && _subComing == null && (_height == null ? current.subtitle.id == 'no' : _sideSub == null),
        pick: () {
          _remember('sub', 'off');
          if (_burn != null) {
            _undraw(null);
            return;
          }
          _sideSub = null;
          _dropSub();
          _player.setSubtitleTrack(SubtitleTrack.no());
        },
      ),
      // Pictures only where the same subtitles aren't there as text.
      for (final s in embedded.where((s) => !_isPicture(s) || !_hasText(s.language, forced: _rankOwn(s) >= 2)))
        (
          id: 'e${s.id}',
          label: '${flagFor(language: s.language, title: s.title)} ${s.title ?? s.language ?? tr('Subtitle {0}', [s.id])}'.trim(),
          on: _subComing == null && (current.subtitle.id == s.id || _pgsFor == s.id),
          pick: () {
            _sideSub = null;
            _dropSub();
            if (s.language != null) _remember('sub', s.language!);
            _player.setSubtitleTrack(s);
          },
        ),
      // Subtitles inside the film come straight from it when the original
      // plays; a converted stream gets them from the server.
      for (final s in _sideSubs.where((s) => _height != null || !s.embedded))
        (
          id: 's${s.url}',
          label: '${flagFor(language: s.language)} ${_langName(s.language)}${s.forced ? tr(' (forced)') : ''}${s.embedded || !embedded.any((t) => !_isPicture(t) && s.language != null && isLanguage(s.language!, language: t.language)) ? '' : tr(' · file')}'.trim(),
          on: _burn == null && (_subComing != null ? _subComing!.url == s.url : _height != null ? _sideSub?.url == s.url : current.subtitle.id == s.url),
          pick: () {
            if (s.language != null) _remember('sub', s.language!);
            _burn == null ? _useSideSub(s) : _undraw(s);
          },
        ),
      if (_height != null)
        for (final s in _picSubs.where((s) => !_hasText(s.language, forced: s.forced)))
          (
            id: 'p${s.burn}',
            label: '${flagFor(language: s.language)} ${_langName(s.language)}${s.forced ? tr(' (forced)') : ''}${tr(' · picture')}'.trim(),
            on: _burn?.burn == s.burn,
            pick: () {
              if (s.language != null) _remember('sub', s.language!);
              if (_burn?.burn != s.burn) _drawIn(s);
            },
          ),
    ];
  }

  Future<void> _subtitleLook() async {
    await showSubLook(context, _session);
    if (mounted && _big) _keys.requestFocus();
  }

  Future<void> _tracks() async {
    // On a TV (and big screens) a panel slides in from the right, with the
    // remote on the track in use; on phones a sheet comes up from below.
    final side = _tv || MediaQuery.sizeOf(context).width > 900;
    Widget sheet(BuildContext context) {
        Widget head(String s) => Padding(
              padding: const EdgeInsets.fromLTRB(24, 20, 24, 8),
              child: Text(s, style: const TextStyle(color: Pal.quiet, fontSize: 12.5, letterSpacing: 2, fontWeight: FontWeight.w600)),
            );
        Widget row(String label, bool selected, VoidCallback onTap) => ListTile(
              autofocus: selected && side,
              focusColor: const Color(0x33FFFFFF),
              shape: side ? RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)) : null,
              contentPadding: const EdgeInsets.symmetric(horizontal: 24),
              title: Text(label),
              trailing: selected ? const Icon(Icons.check_rounded, color: Colors.white) : null,
              onTap: () {
                onTap();
                Navigator.of(context).pop();
              },
            );
        return SafeArea(
          child: ListView(shrinkWrap: true, padding: side ? const EdgeInsets.fromLTRB(8, 24, 8, 24) : null, children: [
            head(tr('AUDIO')),
            for (final c in _audioChoices()) row(c.label, c.on, c.pick),
            ListTile(
              focusColor: const Color(0x33FFFFFF),
              shape: side ? RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)) : null,
              contentPadding: const EdgeInsets.symmetric(horizontal: 24),
              title: Text(tr('Night mode')),
              subtitle: Text(tr('Quieter bangs, clearer voices'), style: TextStyle(color: Pal.quiet)),
              trailing: ExcludeFocus(child: IgnorePointer(child: Switch(value: _session.nightMode, onChanged: (_) {}))),
              onTap: () {
                _setNight(!_session.nightMode);
                Navigator.of(context).pop();
              },
            ),
            head(tr('SUBTITLES')),
            for (final c in _subChoices()) row(c.label, c.on, c.pick),
            ListTile(
              focusColor: const Color(0x33FFFFFF),
              shape: side ? RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)) : null,
              contentPadding: const EdgeInsets.symmetric(horizontal: 24),
              title: Text(tr('How subtitles look')),
              trailing: const Icon(Icons.chevron_right_rounded, color: Pal.quiet),
              onTap: () {
                Navigator.of(context).pop();
                _subtitleLook();
              },
            ),
            head(tr('SPEED')),
            ListTile(
              enabled: Party.active.value == null,
              focusColor: const Color(0x33FFFFFF),
              shape: side ? RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)) : null,
              contentPadding: const EdgeInsets.symmetric(horizontal: 24),
              title: Text(_rateName(_rate)),
              subtitle: Party.active.value == null ? null : Text(tr('Everyone in a watch party plays at the same speed'), style: const TextStyle(color: Pal.quiet)),
              trailing: const Icon(Icons.chevron_right_rounded, color: Pal.quiet),
              onTap: () {
                Navigator.of(context).pop();
                _pickRate();
              },
            ),
            head(tr('SLEEP TIMER')),
            for (final (label, mins) in [(tr('Off'), 0), (tr('In 15 minutes'), 15), (tr('In 30 minutes'), 30), (tr('In 45 minutes'), 45), (tr('In an hour'), 60), (tr('At the end of this one'), -1)])
              row(label, mins == 0 ? _sleepAt == null && !_sleepAtEnd : mins == -1 ? _sleepAtEnd : false, () => _setSleep(mins)),
            const SizedBox(height: 12),
          ]),
        );
    }

    if (!side) {
      await showModalBottomSheet<void>(
        context: context,
        backgroundColor: const Color(0xFA12141D),
        shape: const RoundedRectangleBorder(borderRadius: BorderRadius.vertical(top: Radius.circular(28))),
        builder: sheet,
      );
      return;
    }
    await showGeneralDialog<void>(
      context: context,
      barrierDismissible: true,
      barrierLabel: tr('Close'),
      barrierColor: const Color(0x66000000),
      transitionDuration: const Duration(milliseconds: 260),
      pageBuilder: (context, _, _) => Align(
        alignment: Alignment.centerRight,
        child: Material(
          color: const Color(0xFA12141D),
          borderRadius: const BorderRadius.horizontal(left: Radius.circular(28)),
          child: SizedBox(width: 400, height: double.infinity, child: sheet(context)),
        ),
      ),
      transitionBuilder: (context, a, _, child) => SlideTransition(
        position: Tween(begin: const Offset(1, 0), end: Offset.zero).animate(CurvedAnimation(parent: a, curve: Curves.easeOutCubic)),
        child: child,
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final item = widget.item;
    final converted = _height != null;
    final buttons = <Widget>[
      if (_desktop) ...[
        IconButton(tooltip: tr('Back 10 seconds'), onPressed: () => _seekBy(-10), icon: const Icon(Icons.replay_10_rounded, color: Colors.white)),
        IconButton(tooltip: tr('Forward 30 seconds'), onPressed: () => _seekBy(30), icon: const Icon(Icons.forward_30_rounded, color: Colors.white)),
      ],
      IconButton(tooltip: tr('Audio and subtitles'), onPressed: _tracks, icon: const Icon(Icons.subtitles_rounded, color: Colors.white)),
      if (_next != null)
        IconButton(tooltip: tr('Next episode'), onPressed: _playNext, icon: const Icon(Icons.skip_next_rounded, color: Colors.white)),
      if (Device.isPhone)
        IconButton(
          tooltip: _fill ? tr('Show the whole picture') : tr('Fill the screen'),
          onPressed: () => _setFill(!_fill),
          icon: Icon(_fill ? Icons.fit_screen_rounded : Icons.fullscreen_rounded, color: Colors.white),
        ),
      if (widget.item.localFile == null)
        IconButton(
          tooltip: tr('Watch together'),
          onPressed: _partyMenu,
          icon: Icon(Party.active.value == null ? Icons.group_add_rounded : Icons.groups_rounded, color: Colors.white),
        ),
      if (Device.canPip)
        IconButton(tooltip: tr('Small window'), onPressed: Device.pipNow, icon: const Icon(Icons.picture_in_picture_alt_rounded, color: Colors.white)),
    ];
    final top = <Widget>[
      const BackButton(color: Colors.white),
      const SizedBox(width: 8),
      Expanded(
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisSize: MainAxisSize.min, children: [
          Text(item.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: Colors.white, fontWeight: FontWeight.w600, fontSize: 16)),
          if (item.subtitle != null)
            Text(item.subtitle!, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: Pal.quiet, fontSize: 13)),
        ]),
      ),
    ];
    if (_big) {
      return Scaffold(
        // Android's player draws the picture behind the app, and so does mpv
        // with HDR on Windows.
        backgroundColor: _exo || _hdrOut != null ? Colors.transparent : Colors.black,
        body: Focus(
          focusNode: _keys,
          autofocus: true,
          onKeyEvent: _onKey,
          child: MouseRegion(
            cursor: !_desktop || _overlay || _pauseScreen ? MouseCursor.defer : SystemMouseCursors.none,
            onHover: _desktop ? (_) => _poke() : null,
            child: Stack(children: [
            Positioned.fill(child: _tvVideo),
            if (_desktop)
              Positioned.fill(
                child: Semantics(container: true, button: true, label: tr('Play or pause'), child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onTap: () {
                    _player.playOrPause();
                    _poke();
                  },
                  onDoubleTap: _toggleFullscreen,
                )),
              ),
            Positioned.fill(child: _scaled(_tvControls())),
            Positioned.fill(child: ReconnectNote(_reconnect)),
            if (_info) Positioned(top: 32, right: 40, child: _InfoPanel(rows: _infoRows)),
            if (_inIntro && !_nextShown && _seekTarget == null)
              // Pressed with OK; it never takes the focus itself.
              Positioned(right: 64, bottom: 120, child: ExcludeFocus(child: _SkipIntro(tv: _tv, recap: _inRecap, onSkip: _skipIntro))),
            if (_nextShown && _next != null)
              Positioned(
                right: 64,
                bottom: 120,
                // The remote drives it (OK / up), so its buttons never take
                // the focus away from the player.
                child: ExcludeFocus(child: _NextCard(next: _next!, seconds: _countdown, tv: _tv, onPlay: _playNext, onCancel: _closeNext)),
              ),
            if (_asking && _next != null) Positioned.fill(child: ExcludeFocus(child: StillWatching(next: _next!, onDone: _onDone, onAnswer: _answer))),
            if (_filmCard && !_pauseScreen && !_nextShown && _seekTarget == null)
              Positioned(
                right: 64,
                bottom: 120,
                child: ExcludeFocus(
                  excluding: _tv,
                  child: _FilmEndCard(kind: 'movie', id: widget.item.id, next: _nextFilm, series: _nextFilmFromSeries, tv: _tv, onPlay: _playNextFilm, onClose: _closeFilmCard),
                ),
              ),
          ]),
          ),
        ),
      );
    }
    return ValueListenableBuilder<bool>(
      valueListenable: Device.pip,
      // In the small window: only the picture.
      builder: (context, pip, child) => pip
          ? ColoredBox(color: Colors.black, child: _tvVideo)
          : child!,
      child: _phoneAndDesktop(top, buttons, converted),
    );
  }

  // --dart-define=PALANTIRI_FORCE_PHONE=true tries the phone controls on a computer.
  static final bool _desktop =
      !const bool.fromEnvironment('PALANTIRI_FORCE_PHONE') && (Platform.isWindows || Platform.isLinux || Platform.isMacOS);

  /// Jumps to a point of the film; a converted stream restarts there.
  Future<void> _seekTo(double secs) async {
    if (_height == null) {
      await _seekFile(secs, exact: true);
    } else {
      await _seekConverted(secs.clamp(0, double.infinity).toDouble());
    }
    _tellParty(secs);
  }

  /// A converted stream: a jump the player still holds in memory (the last
  /// minute or so behind, what has arrived ahead) happens at once; only a
  /// jump further away asks the server to start converting from there.
  Future<void> _seekConverted(double target) async {
    final local = target - _offset;
    final now = _player.state.position.inMilliseconds / 1000;
    final p = _player.platform;
    var ahead = _player.state.buffer.inMilliseconds / 1000;
    if (p is NativePlayer) {
      try {
        final t = double.tryParse(await p.getProperty('demuxer-cache-time'));
        if (t != null) ahead = t;
      } catch (_) {}
    }
    // Android's player can't jump inside a stream that is still arriving,
    // so there every jump asks the server to start from the new point.
    if (!_exo && local >= 0 && local >= now - 60 && local <= ahead - 1) {
      await _player.seek(Duration(milliseconds: (local * 1000).round()));
      return;
    }
    // OK may have paused it just before the jump is made: then it stays paused.
    final go = _jumpPlays;
    _jumpPlays = false;
    await _open(target, play: () => !_exo || go || _player.state.playing);
  }

  Widget _phoneAndDesktop(List<Widget> top, List<Widget> buttons, bool converted) {
    return Scaffold(
      backgroundColor: Colors.black,
      body: _pinch(Stack(children: [
        // Phones: the picture fills the screen (the edges are cut); a pinch
        // or the button switches between filling and the whole picture.
        Positioned.fill(child: _video == null ? const SizedBox.expand() : RepaintBoundary(child: LookedVideo(controller: _video!, fit: _fill ? BoxFit.cover : BoxFit.contain))),
        Positioned.fill(
          child: PlayerControls(
            player: _player,
            desktop: _desktop,
            title: widget.item.title,
            subtitle: widget.item.subtitle,
            logo: widget.item.logo,
            position: () => _position,
            duration: () => _duration,
            seekTo: _seekTo,
            jump: _jump,
            buttons: buttons,
            corner: widget.item.localFile == null ? CastButton(onPressed: _castIt) : null,
            trick: _trick,
            chapters: [for (final c in _chapters) c.start],
            onBack: () => Navigator.of(context).maybePop(),
            // Away from rounded corners and the gesture bar on phones.
            safe: _desktop ? EdgeInsets.zero : MediaQuery.paddingOf(context) + const EdgeInsets.fromLTRB(8, 0, 8, 6),
          ),
        ),
        Positioned.fill(child: ReconnectNote(_reconnect)),
        // Which way it plays, shown for a few seconds, under the Cast button.
        Positioned(
          top: 68,
          right: 18,
          child: IgnorePointer(
            child: AnimatedOpacity(
              opacity: _badge && _device != null ? 1 : 0,
              duration: const Duration(milliseconds: 600),
              child: Container(
                padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
                decoration: BoxDecoration(color: const Color(0xB3000000), borderRadius: BorderRadius.circular(40)),
                child: Text(
                  _copy ? tr('Original picture, sound from the server') : converted ? tr('Converting for this device · {0}p', [_height]) : tr('Playing original'),
                  style: const TextStyle(color: Colors.white, fontSize: 13, fontWeight: FontWeight.w500),
                ),
              ),
            ),
          ),
        ),
        if (_inIntro && !_nextShown && _seekTarget == null)
          Positioned(right: 32, bottom: 110, child: _SkipIntro(tv: false, recap: _inRecap, onSkip: _skipIntro)),
        if (_nextShown && _next != null)
          Positioned(
            right: 32,
            bottom: 110,
            child: _NextCard(next: _next!, seconds: _countdown, onPlay: _playNext, onCancel: _closeNext),
          ),
        if (_asking && _next != null) Positioned.fill(child: StillWatching(next: _next!, onAnswer: _answer)),
        if (_filmCard && !_pauseScreen && !_nextShown && _seekTarget == null)
          Positioned(
            right: 32,
            bottom: 110,
            child: _FilmEndCard(kind: 'movie', id: widget.item.id, next: _nextFilm, series: _nextFilmFromSeries, onPlay: _playNextFilm, onClose: _closeFilmCard),
          ),
      ])),
    );
  }

  /// Phones: pinch out fills the screen, pinch in shows the whole picture.
  /// A Listener, so it never takes drags from the seek bar.
  final Map<int, Offset> _touches = {};
  double? _pinchFrom;

  double? _spread() {
    if (_touches.length < 2) return null;
    final p = _touches.values.take(2).toList();
    return (p[0] - p[1]).distance;
  }

  Widget _pinch(Widget child) => !Device.isPhone
      ? child
      : Listener(
          behavior: HitTestBehavior.translucent,
          onPointerDown: (e) {
            _touches[e.pointer] = e.position;
            _pinchFrom = _spread();
          },
          onPointerMove: (e) {
            _touches[e.pointer] = e.position;
            final from = _pinchFrom, now = _spread();
            if (from == null || now == null || from < 1) return;
            if (now / from > 1.2 && !_fill) _setFill(true);
            if (now / from < 0.83 && _fill) _setFill(false);
          },
          onPointerUp: (e) {
            _touches.remove(e.pointer);
            _pinchFrom = _spread();
          },
          onPointerCancel: (e) {
            _touches.remove(e.pointer);
            _pinchFrom = _spread();
          },
          child: child,
        );
}

/// "Skip intro", while the intro plays. On a TV, OK presses it.
class _SkipIntro extends StatelessWidget {
  final bool tv;
  final bool recap;
  final VoidCallback onSkip;
  const _SkipIntro({required this.tv, required this.recap, required this.onSkip});

  @override
  Widget build(BuildContext context) => TweenAnimationBuilder<double>(
        tween: Tween(begin: 0, end: 1),
        duration: const Duration(milliseconds: 400),
        curve: Curves.easeOutCubic,
        builder: (context, v, c) => Opacity(opacity: v, child: Transform.translate(offset: Offset(24 * (1 - v), 0), child: c)),
        child: FilledButton.icon(
          onPressed: onSkip,
          style: FilledButton.styleFrom(
            padding: const EdgeInsets.symmetric(horizontal: 22, vertical: 16),
            backgroundColor: const Color(0xF2FFFFFF),
            foregroundColor: Colors.black,
          ),
          icon: const Icon(Icons.fast_forward_rounded),
          label: Text(tr('Skip {0}{1}', [tr(recap ? 'recap' : 'intro'), tv ? '  ·  OK' : '']), style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w600)),
        ),
      );
}

class _NextCard extends StatelessWidget {
  final EpisodeInfo next;
  /// Counting down to play on by itself; null = waits for the person.
  final int? seconds;
  final bool tv;
  final VoidCallback onPlay;
  final VoidCallback onCancel;
  const _NextCard({required this.next, required this.seconds, this.tv = false, required this.onPlay, required this.onCancel});

  @override
  Widget build(BuildContext context) => TweenAnimationBuilder<double>(
        tween: Tween(begin: 0, end: 1),
        duration: const Duration(milliseconds: 500),
        curve: Curves.easeOutCubic,
        builder: (context, v, c) => Opacity(opacity: v, child: Transform.translate(offset: Offset(30 * (1 - v), 0), child: c)),
        child: Container(
          width: 340,
          padding: const EdgeInsets.all(18),
          decoration: BoxDecoration(color: const Color(0xE6141418), borderRadius: BorderRadius.circular(22)),
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisSize: MainAxisSize.min, children: [
            Text(seconds == null ? tr('NEXT EPISODE') : tr('NEXT EPISODE IN {0}', [seconds]), style: const TextStyle(color: Pal.quiet, fontSize: 12, letterSpacing: 2, fontWeight: FontWeight.w600)),
            const SizedBox(height: 8),
            Text('S${next.season} · E${next.episode}  ${next.title ?? ''}', style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w600)),
            const SizedBox(height: 14),
            Row(children: [
              FilledButton(autofocus: !tv, onPressed: onPlay, child: Text(tv ? tr('OK  Play now') : tr('Play now'))),
              const SizedBox(width: 10),
              OutlinedButton(onPressed: onCancel, child: Text(tv ? '▲  ${seconds == null ? tr('Close') : tr('Cancel')}' : (seconds == null ? tr('Close') : tr('Cancel')))),
            ]),
          ]),
        ),
      );
}


/// After a few episodes that nobody touched: go on, or stop here?
class StillWatching extends StatelessWidget {
  final EpisodeInfo next;
  /// Keys: which button they are on (null: touch).
  final bool? onDone;
  final ValueChanged<bool> onAnswer;
  const StillWatching({required this.next, required this.onAnswer, this.onDone, super.key});

  @override
  Widget build(BuildContext context) {
    ButtonStyle ring(bool here) => ButtonStyle(
          side: WidgetStatePropertyAll(BorderSide(color: here ? const Color(0xFF9DB4FF) : Colors.transparent, width: 3)),
        );
    return ColoredBox(
      color: const Color(0xD908090D),
      child: Center(
        child: SingleChildScrollView(
          padding: const EdgeInsets.all(24),
          child: Column(mainAxisSize: MainAxisSize.min, children: [
            Text(tr('Still watching?'), textAlign: TextAlign.center, style: const TextStyle(fontFamily: 'Outfit', fontSize: 38, height: 1.1, fontWeight: FontWeight.w600, letterSpacing: -0.8)),
            const SizedBox(height: 10),
            Text('${next.showTitle} · ${tr('next is season {0}, episode {1}', [next.season, next.episode])}',
                textAlign: TextAlign.center, style: const TextStyle(fontSize: 16, color: Pal.soft)),
            const SizedBox(height: 26),
            Wrap(alignment: WrapAlignment.center, spacing: 14, runSpacing: 12, children: [
              FilledButton.icon(
                style: ring(onDone == false),
                onPressed: () => onAnswer(true),
                icon: const Icon(Icons.play_arrow_rounded, size: 26),
                label: Text(tr('Keep watching')),
              ),
              OutlinedButton(style: ring(onDone == true), onPressed: () => onAnswer(false), child: Text(tr('I’m done'))),
            ]),
          ]),
        ),
      ),
    );
  }
}

/// A film's end credits: rate it, and what to watch next (the next in its
/// series, or the most alike film).
class _FilmEndCard extends StatelessWidget {
  final String kind;
  final int id;
  final Film? next;
  final bool series;
  final bool tv;
  final VoidCallback onPlay;
  final VoidCallback onClose;
  const _FilmEndCard({required this.kind, required this.id, required this.next, required this.series, this.tv = false, required this.onPlay, required this.onClose});

  @override
  Widget build(BuildContext context) => TweenAnimationBuilder<double>(
        tween: Tween(begin: 0, end: 1),
        duration: const Duration(milliseconds: 500),
        curve: Curves.easeOutCubic,
        builder: (context, v, c) => Opacity(opacity: v, child: Transform.translate(offset: Offset(30 * (1 - v), 0), child: c)),
        child: Container(
          width: 360,
          padding: const EdgeInsets.all(18),
          decoration: BoxDecoration(color: const Color(0xE6141418), borderRadius: BorderRadius.circular(22)),
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisSize: MainAxisSize.min, children: [
            Row(children: [
              Expanded(child: Text(tr('DID YOU LIKE IT?'), style: TextStyle(color: Pal.quiet, fontSize: 12, letterSpacing: 2, fontWeight: FontWeight.w600))),
              Thumbs(kind: kind, id: id, small: true),
            ]),
            if (next != null) ...[
              const SizedBox(height: 8),
              Text(series ? tr('NEXT IN THE SERIES') : tr('MORE LIKE THIS'), style: const TextStyle(color: Pal.quiet, fontSize: 12, letterSpacing: 2, fontWeight: FontWeight.w600)),
              const SizedBox(height: 6),
              Text('${next!.title}${next!.year != null ? ' (${next!.year})' : ''}', style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w600)),
              const SizedBox(height: 14),
              Row(children: [
                FilledButton(autofocus: !tv, onPressed: onPlay, child: Text(tv ? tr('OK  Play it') : tr('Play it'))),
                const SizedBox(width: 10),
                OutlinedButton(onPressed: onClose, child: Text(tv ? tr('▲  Close') : tr('Close'))),
              ]),
            ] else ...[
              const SizedBox(height: 10),
              OutlinedButton(onPressed: onClose, child: Text(tv ? tr('▲  Close') : tr('Close'))),
            ],
          ]),
        ),
      );
}

class _InfoPanel extends StatelessWidget {
  final List<(String, String)> rows;
  const _InfoPanel({required this.rows});

  @override
  Widget build(BuildContext context) => Container(
        width: 420,
        padding: const EdgeInsets.all(18),
        decoration: BoxDecoration(color: const Color(0xE0101014), borderRadius: BorderRadius.circular(16)),
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisSize: MainAxisSize.min, children: [
          Text(tr('Playback info'), style: TextStyle(color: Colors.white, fontWeight: FontWeight.w700, fontSize: 16)),
          const SizedBox(height: 10),
          if (rows.isEmpty) Text(tr('Looking…'), style: TextStyle(color: Pal.quiet)),
          for (final (k, v) in rows)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 3),
              child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
                SizedBox(width: 130, child: Text(k, style: const TextStyle(color: Pal.quiet, fontSize: 13.5))),
                Expanded(child: Text(v, style: const TextStyle(color: Colors.white, fontSize: 13.5))),
              ]),
            ),
        ]),
      );
}


/// A video player made ahead of time: a film or show page makes one when
/// it opens, so Play doesn't wait for mpv to start (200-400 ms on phones
/// and the Streamer). The Chromecast 4K has too little memory to spare.
class WarmPlayer {
  static (Player, VideoController?)? _spare;
  /// The film the spare player already has open, paused where it starts.
  static LoadedFilm? _loaded;
  static Timer? _unload;
  static int _ask = 0;

  static bool get _pc => Platform.isWindows || Platform.isLinux;
  static const _memory = 256 << 20;

  /// This computer can show HDR, when the screen does.
  static bool get canHdr => Platform.isWindows;

  /// [hdr]: without the ordinary picture, for [HdrOut].
  static (Player, VideoController?) make({bool hdr = false}) {
    // Google TV: Android's own player draws the picture behind the app.
    if (Device.useExo) {
      return (Player(platformPlayer: ExoPlatformPlayer()), null);
    }
    // Computers keep much more of the film in memory, both ways, so a short
    // jump is already here instead of a new question to the server.
    final p = Player(configuration: PlayerConfiguration(bufferSize: _pc ? _memory : 64 << 20));
    final np = p.platform;
    if (_pc && np is NativePlayer) {
      unawaited(np.setProperty('cache-on-disk', 'no').catchError((_) {}));
      unawaited(np.setProperty('cache-pause-wait', '0.3').catchError((_) {}));
    }
    return (p, hdr ? null : VideoController(p, configuration: videoConfig()));
  }

  static void warm() {
    if (_spare != null || Device.lite) return;
    // After the page's first frame, so opening the page stays smooth.
    WidgetsBinding.instance.addPostFrameCallback((_) => _spare ??= make());
  }

  /// Opens [item] in the spare player, paused at the picture it will start
  /// with, so Play only has to let it go. Computers and Google TV only: on
  /// phones it would use mobile data for films that are never played.
  static Future<void> load(Session session, Playable item) async {
    if (Device.lite || !(_pc || Device.useExo) || item.localFile != null || Cast.connected || session.token == null) return;
    final ask = ++_ask;
    final device = await Device.get();
    final q = session.quality;
    // A converted stream would start a conversion on the server for nothing.
    if (q != 'original' && !(q == 'auto' && device.av1)) return;
    final facts = await FilmFacts.picture(session, item.kind, item.id);
    if (facts == null || ask != _ask) return;
    final url = session.playUrl(item.kind, item.id);
    if (Device.useExo) {
      final keys = await FilmFacts.keyPictures(session, item.kind, item.id) ?? const <double>[];
      final audio = await session.audioStreams(item.kind, item.id).catchError((_) => <AudioInfo>[]);
      final want = _PlayerPageState.wantedSub(session, item);
      final subs = want == null ? const <SubtitleInfo>[] : await session.subtitles(item.kind, item.id).catchError((_) => <SubtitleInfo>[]);
      // These come as a converted stream there (see _start).
      if (ask != _ask || (facts.hdr && !device.hdr)) return;
      if (audio.isEmpty || audio.any((a) => !device.plays(a.codec))) return;
      if (session.nightMode && audio.any((a) => NightSound.untouched(a.codec))) return;
      final p = (_spare ??= make()).$1.platform;
      final at = item.positionSecs > 0 ? keyPictureBefore(keys, item.positionSecs) ?? item.positionSecs : 0.0;
      if (p is ExoPlatformPlayer) await p.prepare(url, Duration(milliseconds: (at * 1000).round()), sub: want == null ? null : sideToOpenWith(subs, want));
    } else {
      if (_loaded?.fits(item, item.positionSecs) ?? false) return;
      final hdr = canHdr && facts.hdr && await HdrOut.screen();
      if (ask != _ask) return;
      final had = _spare;
      if (had != null && hdr != (had.$2 == null)) {
        _spare = _loaded = null;
        unawaited(had.$1.dispose());
      }
      final s = _spare ??= make(hdr: hdr);
      final np = s.$1.platform;
      if (np is! NativePlayer) return;
      bool gone() => ask != _ask || !identical(_spare, s);
      for (final (k, v) in [
        // Only its first seconds: it may never be played.
        ('demuxer-max-bytes', '${24 << 20}'),
        ('hr-seek', 'no'),
        ('hwdec', facts.odd ? 'no' : videoConfig().hwdec ?? 'auto'),
        // Without a picture of its own yet: read it too, draw it nowhere.
        if (hdr) ('vid', 'auto'),
      ]) {
        try {
          await np.setProperty(k, v);
        } catch (_) {}
        if (gone()) return;
      }
      _loaded = LoadedFilm(item, item.positionSecs);
      await s.$1.open(Media(url, start: Duration(milliseconds: (item.positionSecs * 1000).round())), play: false);
    }
    if (ask != _ask) return;
    _unload?.cancel();
    _unload = Timer(LoadedFilm.keep, unload);
  }

  /// Lets go of a film that wasn't played after all.
  static void unload() {
    _ask++;
    _unload?.cancel();
    final s = _spare;
    if (s == null) return;
    final p = s.$1.platform;
    if (p is ExoPlatformPlayer) {
      p.letGo();
    } else if (_loaded != null) {
      s.$1.stop();
    }
    _loaded = null;
  }

  /// The app went to the background: a player nobody is using is memory
  /// that Android would rather have back.
  static void drop() {
    unload();
    final s = _spare;
    _spare = null;
    s?.$1.dispose();
  }

  static (Player, VideoController?, LoadedFilm?) take() {
    _ask++;
    _unload?.cancel();
    final s = _spare ?? make();
    final l = _loaded;
    _spare = null;
    _loaded = null;
    final np = s.$1.platform;
    if (_pc && np is NativePlayer) unawaited(np.setProperty('demuxer-max-bytes', '$_memory').catchError((_) {}));
    return (s.$1, s.$2, l);
  }
}

class LoadedFilm {
  static const keep = Duration(minutes: 10);
  final MediaKind kind;
  final int id;
  final double start;
  final DateTime _at = DateTime.now();
  LoadedFilm(Playable item, this.start)
      : kind = item.kind,
        id = item.id;

  bool fits(Playable item, double from) =>
      item.kind == kind && item.id == id && (from - start).abs() < 0.5 && DateTime.now().difference(_at) < keep;
}
