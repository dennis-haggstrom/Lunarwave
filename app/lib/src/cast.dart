import 'dart:async';
import 'dart:convert';
import 'dart:io' show Platform, SecureSocket;
import 'dart:typed_data';

import 'package:bonsoir/bonsoir.dart';
import 'package:cast/cast_channel/cast_channel.pb.dart';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_chrome_cast/flutter_chrome_cast.dart';
import 'package:material_ui/material_ui.dart';

import 'plain.dart';
import 'device.dart';
import 'languages.dart';
import 'rust/api/palantiri.dart';
import 'session.dart';
import 'sub_look.dart';
import 'ui/player.dart';
import 'ui/theme.dart';
import 'ui/widgets.dart';
import 'words.dart';

/// Google Cast: the film plays on a Chromecast or a Google TV with
/// Google's own player (the Default Media Receiver). The server converts it
/// to H.264 + AAC in MP4, which every Cast device plays; seeking restarts
/// the conversion at the new point, like the app's own player does on a
/// converted stream.
///
/// Phones and tablets use Google's Cast SDK. Windows and Linux have none,
/// so there the app speaks the Cast protocol itself ([_Desk]).
class Cast {
  Cast._();

  static bool _started = false;

  static bool get _android => !kIsWeb && Platform.isAndroid;
  static bool get _desktop => !kIsWeb && (Platform.isWindows || Platform.isLinux);

  /// Phones, tablets and computers. TVs are what we cast to, not from.
  static bool get supported => (_android && !Device.isTv) || _desktop;

  /// Changes whenever a device connects or goes away (for the Cast icon).
  static final changed = ValueNotifier(0);

  static Future<void> init() async {
    if (!supported || _started) return;
    _started = true;
    if (_desktop) return;
    try {
      await GoogleCastContext.instance.setSharedInstanceWithOptions(GoogleCastOptionsAndroid(
        appId: GoogleCastDiscoveryCriteria.kDefaultApplicationId,
      ));
      GoogleCastSessionManager.instance.currentSessionStream.listen((_) => changed.value++);
      await GoogleCastDiscoveryManager.instance.startDiscovery();
    } catch (e) {
      _started = false;
      debugPrint('Cast: $e');
    }
  }

  /// A Cast device is connected: Play sends the film there.
  static bool get connected {
    if (!_started) return false;
    if (_desktop) return _Desk.ready;
    return GoogleCastSessionManager.instance.connectionState == GoogleCastConnectState.connected;
  }

  static String get deviceName => _desktop
      ? (_Desk.name ?? tr('the TV'))
      : (GoogleCastSessionManager.instance.currentSession?.device?.friendlyName ?? tr('the TV'));

  static Future<void> stopCasting() async {
    if (_desktop) return _Desk.disconnect(stopApp: true);
    await GoogleCastSessionManager.instance.endSessionAndStopCasting();
  }

  // ---- playback on the TV ----

  static Future<void> load({
    required String url,
    required String title,
    String? subtitle,
    String? image,
    String? subUrl,
    String? subName,
    String? subLang,
    // A TV channel: no length, and nothing to jump in.
    bool live = false,
  }) async {
    if (_desktop) {
      return _Desk.load(url: url, title: title, subtitle: subtitle, image: image, subUrl: subUrl, subName: subName, subLang: subLang, live: live);
    }
    _styleSubtitles(subUrl != null && defaultTargetPlatform == TargetPlatform.android);
    await GoogleCastRemoteMediaClient.instance.loadMedia(
      GoogleCastMediaInformationAndroid(
        contentId: url,
        contentUrl: Uri.parse(url),
        streamType: live ? CastMediaStreamType.live : CastMediaStreamType.buffered,
        contentType: 'video/mp4',
        metadata: GoogleCastMovieMediaMetadata(
          title: title,
          subtitle: subtitle,
          studio: 'Lunarwave',
          images: image == null ? null : [GoogleCastImage(url: Uri.parse(image))],
        ),
        tracks: subUrl == null
            ? null
            : [
                GoogleCastMediaTrack(
                  trackId: 1,
                  type: TrackType.text,
                  subtype: TextTrackType.subtitles,
                  trackContentId: subUrl,
                  trackContentType: 'text/vtt',
                  name: subName,
                  language: switch (subLang) {
                    'en' => Rfc5646Language.english,
                    'sv' => Rfc5646Language.swedish,
                    _ => null,
                  },
                ),
              ],
      ),
      autoPlay: true,
      activeTrackIds: subUrl == null ? const [] : const [1],
    );
  }

  static StreamSubscription? _styling;

  /// In the person's own look. The plugin leaves the
  /// style out when it loads a film, so it is set once the film plays.
  static void _styleSubtitles(bool on) {
    _styling?.cancel();
    _styling = null;
    if (!on) return;
    var playing = false;
    _styling = GoogleCastRemoteMediaClient.instance.mediaStatusStream.listen((s) {
      final now = s?.playerState == CastMediaPlayerState.playing;
      if (now && !playing) {
        const MethodChannel('palantiri/device').invokeMethod<void>('castSubtitles').catchError((_) {});
      }
      playing = now;
    });
  }

  static Future<void> play() => _desktop ? _Desk.media('PLAY') : GoogleCastRemoteMediaClient.instance.play();
  static Future<void> pause() => _desktop ? _Desk.media('PAUSE') : GoogleCastRemoteMediaClient.instance.pause();
  static Future<void> stop() => _desktop ? _Desk.media('STOP') : GoogleCastRemoteMediaClient.instance.stop();

  /// Seconds into the stream the TV is playing.
  static Stream<Duration> get position =>
      _desktop ? _Desk.position.stream : GoogleCastRemoteMediaClient.instance.playerPositionStream;

  /// What the TV's player is doing.
  static Stream<CastPlay> get state => _desktop
      ? _Desk.state.stream
      : GoogleCastRemoteMediaClient.instance.mediaStatusStream.where((s) => s != null).map((s) => switch (s!.playerState) {
            CastMediaPlayerState.playing => CastPlay.playing,
            CastMediaPlayerState.paused => CastPlay.paused,
            CastMediaPlayerState.buffering || CastMediaPlayerState.loading => CastPlay.loading,
            CastMediaPlayerState.idle =>
              s.idleReason == GoogleCastMediaIdleReason.finished ? CastPlay.finished : CastPlay.idle,
            _ => CastPlay.loading,
          });
}

enum CastPlay { loading, playing, paused, idle, finished }

/// One Chromecast or Google TV on the network.
class CastTarget {
  final String id;
  final String name;
  final String? model;
  final Object raw;
  const CastTarget(this.id, this.name, this.model, this.raw);
}

/// Google Cast without Google's SDK (Windows, Linux): finds devices with
/// mDNS and talks Cast v2 (length-prefixed protobuf over TLS, port 8009).
class _Desk {
  static const _conn = 'urn:x-cast:com.google.cast.tp.connection';
  static const _beat = 'urn:x-cast:com.google.cast.tp.heartbeat';
  static const _recv = 'urn:x-cast:com.google.cast.receiver';
  static const _media = 'urn:x-cast:com.google.cast.media';
  static const _app = 'CC1AD845'; // Default Media Receiver

  static SecureSocket? _sock;
  static String? _transport;
  static String? name;
  static String? id;
  static int? _mediaSession;
  static int _req = 1;
  static Timer? _beatTimer, _poll;
  static Completer<void>? _launched;
  static final _buf = BytesBuilder();
  static final position = StreamController<Duration>.broadcast();
  static final state = StreamController<CastPlay>.broadcast();

  static bool get ready => _sock != null && _transport != null;

  /// Chromecasts announce themselves as `_googlecast._tcp` over mDNS
  /// (Linux needs Avahi running for this).
  static Future<List<CastTarget>> search() async {
    final found = <String, CastTarget>{};
    BonsoirDiscovery? disc;
    try {
      disc = BonsoirDiscovery(type: '_googlecast._tcp', printLogs: false);
      await disc.initialize();
      disc.eventStream!.listen((e) {
        if (e is BonsoirDiscoveryServiceFoundEvent) {
          e.service.resolve(disc!.serviceResolver);
        } else if (e is BonsoirDiscoveryServiceResolvedEvent || e is BonsoirDiscoveryServiceUpdatedEvent) {
          final s = e.service!;
          final host = s.hostAddresses.where((a) => !a.contains(':')).firstOrNull ?? s.hostAddress;
          if (host == null) return;
          final id = s.attributes['id'] ?? '$host:${s.port}';
          found[id] = CastTarget(id, s.attributes['fn'] ?? s.name, s.attributes['md'], (host, s.port));
        }
      });
      await disc.start();
      await Future<void>.delayed(const Duration(seconds: 4));
    } catch (e) {
      debugPrint('Cast search: $e');
    } finally {
      try {
        await disc?.stop();
      } catch (_) {}
    }
    return found.values.toList();
  }

  static Future<void> connect(CastTarget t) async {
    await disconnect();
    final (host, port) = t.raw as (String, int);
    final sock = await SecureSocket.connect(host, port,
        onBadCertificate: (_) => true, // Cast devices use their own certificate
        timeout: const Duration(seconds: 6));
    _sock = sock;
    name = t.name;
    id = t.id;
    _buf.clear();
    // Only this connection's end counts: an older one may close later.
    void gone() => identical(_sock, sock) ? _closed() : null;
    sock.listen((b) => identical(_sock, sock) ? _bytes(b) : null, onDone: gone, onError: (_) => gone(), cancelOnError: true);
    _send(_conn, 'receiver-0', {'type': 'CONNECT'});
    _launched = Completer();
    _send(_recv, 'receiver-0', {'type': 'LAUNCH', 'appId': _app, 'requestId': _req++});
    _beatTimer = Timer.periodic(const Duration(seconds: 5), (_) => _send(_beat, 'receiver-0', {'type': 'PING'}));
    try {
      await _launched!.future.timeout(const Duration(seconds: 20));
    } catch (_) {
      await disconnect();
      throw Exception(tr('{0} did not answer', [t.name]));
    }
    _poll = Timer.periodic(const Duration(seconds: 1), (_) {
      if (_transport != null) _send(_media, _transport!, {'type': 'GET_STATUS', 'requestId': _req++});
    });
    Cast.changed.value++;
  }

  static Future<void> disconnect({bool stopApp = false}) async {
    _beatTimer?.cancel();
    _poll?.cancel();
    final s = _sock;
    if (s != null) {
      // The TV may be off: don't wait for it for ever.
      try {
        if (stopApp) _send(_recv, 'receiver-0', {'type': 'STOP', 'requestId': _req++});
        if (_transport != null) _send(_conn, _transport!, {'type': 'CLOSE'});
        await s.flush().timeout(const Duration(seconds: 2));
        await s.close().timeout(const Duration(seconds: 2));
      } catch (_) {}
      s.destroy();
    }
    _sock = null;
    _transport = null;
    _mediaSession = null;
    Cast.changed.value++;
  }

  static void _closed() {
    _sock?.destroy();
    _sock = null;
    _transport = null;
    _mediaSession = null;
    _beatTimer?.cancel();
    _poll?.cancel();
    Cast.changed.value++;
  }

  static Future<void> load({
    required String url,
    required String title,
    String? subtitle,
    String? image,
    String? subUrl,
    String? subName,
    String? subLang,
    bool live = false,
  }) async {
    final t = _transport;
    if (t == null) throw Exception(tr('Not connected to a TV'));
    _mediaSession = null;
    _send(_media, t, {
      'type': 'LOAD',
      'requestId': _req++,
      'autoplay': true,
      'currentTime': 0,
      'activeTrackIds': subUrl == null ? <int>[] : [1],
      'media': {
        'contentId': url,
        'contentUrl': url,
        'streamType': live ? 'LIVE' : 'BUFFERED',
        'contentType': 'video/mp4',
        'metadata': {
          'metadataType': 1,
          'title': title,
          'subtitle': ?subtitle,
          'images': [if (image != null) {'url': image}],
        },
        if (subUrl != null)
          'tracks': [
            {
              'trackId': 1,
              'type': 'TEXT',
              'trackContentId': subUrl,
              'trackContentType': 'text/vtt',
              'subtype': 'SUBTITLES',
              'name': ?subName,
              'language': ?subLang,
            }
          ],
        if (subUrl != null)
          'textTrackStyle': {
            'foregroundColor': SubLook.css(subLook.value.ink),
            'backgroundColor': SubLook.css(subLook.value.behind),
            'fontScale': subLook.value.scale,
            'windowType': 'NONE',
            'edgeType': 'OUTLINE',
            'edgeColor': '#000000FF',
          },
      },
    });
  }

  static Future<void> media(String type) async {
    final t = _transport, m = _mediaSession;
    if (t == null || m == null) return;
    _send(_media, t, {'type': type, 'mediaSessionId': m, 'requestId': _req++});
  }

  static void _send(String ns, String dest, Map<String, dynamic> payload) {
    final s = _sock;
    if (s == null) return;
    final msg = CastMessage()
      ..protocolVersion = CastMessage_ProtocolVersion.CASTV2_1_0
      ..sourceId = 'sender-0'
      ..destinationId = dest
      ..namespace = ns
      ..payloadType = CastMessage_PayloadType.STRING
      ..payloadUtf8 = jsonEncode(payload);
    final body = msg.writeToBuffer();
    final head = ByteData(4)..setUint32(0, body.length);
    try {
      s.add([...head.buffer.asUint8List(), ...body]);
    } catch (_) {}
  }

  /// TCP gives bytes, not messages: each message is a 4-byte length and
  /// then that many bytes.
  static void _bytes(List<int> data) {
    _buf.add(data);
    var all = _buf.takeBytes();
    var at = 0;
    while (all.length - at >= 4) {
      final len = ByteData.sublistView(all, at, at + 4).getUint32(0);
      if (all.length - at - 4 < len) break;
      try {
        final m = CastMessage.fromBuffer(all.sublist(at + 4, at + 4 + len));
        _message(m.namespace, jsonDecode(m.payloadUtf8) as Map<String, dynamic>);
      } catch (_) {}
      at += 4 + len;
    }
    if (at < all.length) _buf.add(all.sublist(at));
  }

  static void _message(String ns, Map<String, dynamic> p) {
    final type = p['type'];
    if (ns == _beat && type == 'PING') {
      _send(_beat, 'receiver-0', {'type': 'PONG'});
    } else if (ns == _recv && type == 'RECEIVER_STATUS') {
      final apps = (p['status']?['applications'] as List?) ?? const [];
      final ours = apps.cast<Map>().where((a) => a['appId'] == _app).firstOrNull;
      if (ours == null) {
        // Someone else started another app on the TV: we're done.
        if (_transport != null) _closed();
        return;
      }
      final t = ours['transportId'] as String;
      if (t != _transport) {
        _transport = t;
        _send(_conn, t, {'type': 'CONNECT'});
        if (_launched?.isCompleted == false) _launched!.complete();
      }
    } else if (ns == _media && type == 'MEDIA_STATUS') {
      final list = (p['status'] as List?) ?? const [];
      if (list.isEmpty) return;
      final st = list.first as Map;
      _mediaSession = (st['mediaSessionId'] as num?)?.toInt() ?? _mediaSession;
      final t = (st['currentTime'] as num?)?.toDouble();
      if (t != null) position.add(Duration(milliseconds: (t * 1000).round()));
      state.add(switch (st['playerState']) {
        'PLAYING' => CastPlay.playing,
        'PAUSED' => CastPlay.paused,
        'IDLE' => st['idleReason'] == 'FINISHED' ? CastPlay.finished : CastPlay.idle,
        _ => CastPlay.loading,
      });
    } else if (ns == _conn && type == 'CLOSE') {
      _closed();
    }
  }
}

/// The Cast icon: lists the Chromecasts and Google TVs on the Wi-Fi, or
/// stops casting. Shows nothing where casting isn't possible.
class CastButton extends StatelessWidget {
  final bool filled;
  /// In a player: pick a device and send what plays there.
  final VoidCallback? onPressed;
  final double size;
  const CastButton({this.filled = false, this.onPressed, this.size = 24, super.key});

  @override
  Widget build(BuildContext context) {
    if (!Cast.supported) return const SizedBox.shrink();
    return ValueListenableBuilder<int>(
      valueListenable: Cast.changed,
      builder: (context, _, _) {
        final on = Cast.connected;
        final icon = Icon(on ? Icons.cast_connected_rounded : Icons.cast_rounded, size: size, color: on ? Pal.amber : Colors.white);
        return filled
            ? IconButton.filledTonal(
                tooltip: tr('Cast'),
                onPressed: onPressed ?? () => showCastPicker(context),
                style: IconButton.styleFrom(backgroundColor: Pal.glassHigh),
                icon: icon,
              )
            : IconButton(tooltip: tr('Cast'), onPressed: onPressed ?? () => showCastPicker(context), icon: icon);
      },
    );
  }
}

/// Devices on the network, as the platform finds them.
Stream<List<CastTarget>> _targets() async* {
  if (Cast._desktop) {
    yield const [];
    yield await _Desk.search();
    return;
  }
  try {
    await GoogleCastDiscoveryManager.instance.startDiscovery(activeScan: true);
  } catch (_) {}
  List<CastTarget> map(List<GoogleCastDevice> l) =>
      [for (final d in l) CastTarget(d.deviceID, d.friendlyName, d.modelName, d)];
  yield map(GoogleCastDiscoveryManager.instance.devices);
  yield* GoogleCastDiscoveryManager.instance.devicesStream.map(map);
}

Future<void> _connect(CastTarget t) async {
  if (Cast._desktop) return _Desk.connect(t);
  if (Cast.connected) await GoogleCastSessionManager.instance.endSession();
  await GoogleCastSessionManager.instance.startSessionWithDevice(t.raw as GoogleCastDevice);
  // Google's SDK answers before the device has.
  for (var i = 0; i < 60 && !Cast.connected; i++) {
    await Future<void>.delayed(const Duration(milliseconds: 250));
  }
  if (!Cast.connected) throw Exception(tr('{0} did not answer', [t.name]));
}

String? get _currentId => !Cast.connected
    ? null
    : Cast._desktop
        ? _Desk.id
        : GoogleCastSessionManager.instance.currentSession?.device?.deviceID;

/// Lists the devices and connects to the one picked. [playing]: something
/// plays here and goes there. True when it can: the device is connected.
Future<bool> showCastPicker(BuildContext context, {bool playing = false}) async {
  await Cast.init();
  if (!context.mounted) return false;
  final messenger = ScaffoldMessenger.of(context);
  final stream = _targets().asBroadcastStream();
  var searching = true;
  final picked = await showModalBottomSheet<CastTarget>(
    context: context,
    backgroundColor: const Color(0xF0141416),
    showDragHandle: true,
    builder: (sheet) => SafeArea(
      child: StreamBuilder<List<CastTarget>>(
        stream: stream,
        builder: (context, snap) {
          if (snap.connectionState == ConnectionState.done) searching = false;
          final devices = snap.data ?? const <CastTarget>[];
          final current = _currentId;
          return Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
            Padding(
              padding: EdgeInsets.fromLTRB(24, 0, 24, 8),
              child: Text(tr('Cast to'), style: TextStyle(fontSize: 20, fontWeight: FontWeight.w600)),
            ),
            if (devices.isEmpty)
              Padding(
                padding: const EdgeInsets.fromLTRB(24, 12, 24, 24),
                child: Row(children: [
                  if (searching) const SizedBox(width: 18, height: 18, child: CircularProgressIndicator(strokeWidth: 2)),
                  const SizedBox(width: 14),
                  Expanded(
                    child: Text(
                      searching
                          ? tr('Looking for Chromecasts and Google TVs on this network…')
                          : tr('No Chromecast or Google TV found on this network.'),
                      style: const TextStyle(color: Colors.white70),
                    ),
                  ),
                ]),
              ),
            for (final d in devices)
              ListTile(
                leading: Icon(
                  current == d.id ? Icons.cast_connected_rounded : Icons.tv_rounded,
                  color: current == d.id ? Pal.amber : Colors.white70,
                ),
                title: Text(d.name),
                subtitle: d.model == null ? null : Text(d.model!, style: const TextStyle(color: Colors.white54)),
                onTap: () => Navigator.of(sheet).pop(d),
              ),
            if (Cast.connected)
              ListTile(
                leading: const Icon(Icons.stop_circle_outlined, color: Colors.white70),
                title: Text(tr('Stop casting')),
                onTap: () {
                  Navigator.of(sheet).pop();
                  Cast.stopCasting();
                },
              ),
            const SizedBox(height: 8),
          ]);
        },
      ),
    ),
  );
  if (picked == null) return false;
  if (picked.id == _currentId) return true;
  if (playing) messenger.showSnackBar(SnackBar(content: Text(tr('Connecting to {0}…', [picked.name]))));
  try {
    await _connect(picked);
    messenger.hideCurrentSnackBar();
    if (!playing) messenger.showSnackBar(SnackBar(content: Text(tr('Connected to {0}. Press Play on a film or episode.', [picked.name]))));
    return true;
  } catch (_) {
    messenger.hideCurrentSnackBar();
    messenger.showSnackBar(SnackBar(content: Text(tr('Couldn’t connect to {0}. Check that it is on and on the same Wi-Fi, then try again.', [picked.name]))));
    return false;
  }
}

/// What the phone shows while a film plays on the TV: the poster, where it
/// is, and the controls. Used in place of the app's own player when a Cast
/// device is connected (see PlayerPage.createState).
class CastPlayerState extends State<PlayerPage> {
  late Session _session;
  bool _ready = false;
  String? _error;

  /// The stream started this far into the film; the TV counts from 0.
  double _offset = 0;
  /// Where the person is dragging the bar, while they drag.
  double? _dragging;
  int? _audioIndex;
  List<SubtitleInfo> _subs = const [];
  SubtitleInfo? _sub;
  CastPlay _state = CastPlay.loading;
  Duration _pos = Duration.zero;
  /// A new conversion is starting: ignore the old one's idle/ended state.
  DateTime _loadedAt = DateTime.now();
  final List<StreamSubscription> _listen = [];
  Timer? _saver;

  Playable get item => widget.item;

  double get _position => _dragging ?? (_offset + _pos.inMilliseconds / 1000);

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_ready || _error != null) return;
    _session = SessionScope.of(context);
    _start();
  }

  Future<void> _start() async {
    try {
      final r = await Future.wait<Object?>([
        _session.audioStreams(item.kind, item.id).catchError((_) => const <AudioInfo>[]),
        _session.subtitles(item.kind, item.id).catchError((_) => const <SubtitleInfo>[]),
        _session.refreshMe().catchError((_) {}),
      ]);
      final audio = r[0] as List<AudioInfo>;
      _subs = (r[1] as List<SubtitleInfo>);
      final commentary = RegExp(r'commentary|kommentar', caseSensitive: false);
      final usable = [for (var i = 0; i < audio.length; i++) if (!commentary.hasMatch(audio[i].title ?? '')) i];
      _audioIndex = usable.isEmpty ? (audio.isEmpty ? null : 0) : usable.first;
      _sub = _pickSub();
      _listen.add(Cast.position.listen((p) {
        // At the end the TV says 0 before it says it is done.
        if (p == Duration.zero && _pos.inSeconds > 5) return;
        if (mounted && _dragging == null) setState(() => _pos = p);
      }));
      _listen.add(Cast.state.listen(_status));
      Cast.changed.addListener(_gone);
      final start = widget.startAt ?? (widget.resume ? item.positionSecs : 0.0);
      await _load(start);
      _saver = Timer.periodic(const Duration(seconds: 10), (_) => _save());
      if (mounted) setState(() => _ready = true);
    } catch (e) {
      if (mounted) setState(() => _error = tr('Couldn’t start casting. {0}', [plain(e)]));
    }
  }

  SubtitleInfo? _pickSub() {
    final group = item.group;
    final last = group == null ? null : _session.lastPick('sub', group);
    if (last == 'off') return null;
    final want = last ?? _session.user?.subLang;
    if (want == null || want.isEmpty) return null;
    return bestSubtitle(_subs, want);
  }

  Future<void> _load(double start) async {
    _offset = start;
    _pos = Duration.zero;
    _loadedAt = DateTime.now();
    final url = '${_session.playUrl(item.kind, item.id, height: 1080, start: start, audio: _audioIndex)}&format=mp4${_session.nightMode ? '&night=1' : ''}'
        '${_sub?.burn == null ? '' : '&burn=${_sub!.burn}'}';
    // Picture subtitles come drawn into the film.
    final sub = _sub?.burn == null ? _sub : null;
    final image = item.image;
    await Cast.load(
      url: url,
      title: item.title,
      subtitle: item.subtitle,
      image: image == null ? null : sized(image, 480),
      subUrl: sub == null ? null : '${sub.url}&shift=${start.toStringAsFixed(2)}',
      subName: sub == null ? null : _langName(sub.language) + (sub.forced ? tr(' (Forced)') : ''),
      subLang: sub == null ? null : (isLanguage('en', language: sub.language) ? 'en' : isLanguage('sv', language: sub.language) ? 'sv' : null),
    );
  }

  /// The TV went away (turned off, another app started on it).
  void _gone() {
    if (!Cast.connected && mounted && DateTime.now().difference(_loadedAt).inSeconds > 3) {
      _save();
      Navigator.of(context).maybePop();
    }
  }

  static String _langName(String? code) {
    for (final l in subtitleLanguages) {
      if (code != null && isLanguage(l.code, language: code)) return l.name;
    }
    return code?.toUpperCase() ?? tr('Subtitle');
  }

  void _status(CastPlay s) {
    if (!mounted) return;
    setState(() => _state = s);
    // Ended on the TV (not a restart we asked for): mark it watched.
    final fresh = DateTime.now().difference(_loadedAt).inSeconds < 5;
    if (!fresh && s == CastPlay.finished) {
      final len = item.lengthSecs;
      if (len == null || _position > len - 300) {
        _session.setWatchedFor(item.kind, item.id, true).catchError((_) {});
        _onToNext();
      }
    }
  }

  /// An episode ended on the TV: the next one goes to the TV straight
  /// away (unless the person turned that off), so a season plays on.
  Future<void> _onToNext() async {
    if (item.kind == MediaKind.episode && _session.autoplayNext) {
      try {
        final next = (await _session.episode(item.id)).next;
        if (next != null && mounted && Cast.connected) {
          await Navigator.of(context).pushReplacement(MaterialPageRoute<void>(
            builder: (_) => PlayerPage(item: Playable.episode(next), resume: true),
          ));
          return;
        }
      } catch (_) {}
    }
    if (mounted) Navigator.of(context).maybePop();
  }

  Future<void> _save() async {
    final pos = _position;
    if (pos < 5) return;
    try {
      await _session.saveProgressFor(item.kind, item.id, pos, item.lengthSecs);
    } catch (_) {}
  }

  Future<void> _seekTo(double secs) async {
    final len = item.lengthSecs;
    var to = secs < 0 ? 0.0 : secs;
    if (len != null && to > len - 5) to = len - 5;
    setState(() {
      _dragging = null;
      _state = CastPlay.loading;
    });
    await _load(to);
  }

  void _pickSubtitles() {
    showModalBottomSheet<void>(
      context: context,
      backgroundColor: const Color(0xF0141416),
      showDragHandle: true,
      builder: (sheet) => SafeArea(
        child: Column(mainAxisSize: MainAxisSize.min, children: [
          ListTile(
            leading: Icon(_sub == null ? Icons.check_rounded : null, color: Pal.amber),
            title: Text(tr('Off')),
            onTap: () {
              Navigator.of(sheet).pop();
              _useSub(null);
            },
          ),
          for (final s in _subs)
            ListTile(
              leading: Icon(_sub?.url == s.url ? Icons.check_rounded : null, color: Pal.amber),
              title: Text('${flagFor(language: s.language)} ${_langName(s.language)}${s.forced ? tr(' (Forced)') : ''}${s.burn == null ? '' : tr(' · picture')}'.trim()),
              onTap: () {
                Navigator.of(sheet).pop();
                _useSub(s);
              },
            ),
        ]),
      ),
    );
  }

  /// Cast can't add a subtitle to a playing stream, so it restarts here
  /// with the new one.
  void _useSub(SubtitleInfo? s) {
    final g = item.group;
    if (g != null) _session.setLastPick('sub', g, s?.language ?? 'off');
    _sub = s;
    _seekTo(_position);
  }

  @override
  void dispose() {
    _save();
    _saver?.cancel();
    Cast.changed.removeListener(_gone);
    for (final s in _listen) {
      s.cancel();
    }
    super.dispose();
  }

  static String _clock(double secs) {
    final s = secs.round();
    final h = s ~/ 3600, m = s ~/ 60 % 60, x = s % 60;
    String two(int v) => v.toString().padLeft(2, '0');
    return h > 0 ? '$h:${two(m)}:${two(x)}' : '$m:${two(x)}';
  }

  @override
  Widget build(BuildContext context) {
    final len = item.lengthSecs;
    final playing = _state == CastPlay.playing;
    final busy = !_ready || _state == CastPlay.loading;
    return Scaffold(
      backgroundColor: Colors.black,
      body: Stack(children: [
        if (item.image != null)
          Positioned.fill(
            child: Opacity(opacity: 0.22, child: netImage(item.image!, width: 480, fallback: const SizedBox.expand())),
          ),
        SafeArea(
          child: Padding(
            padding: const EdgeInsets.fromLTRB(16, 8, 16, 24),
            child: Column(children: [
              Row(children: [
                IconButton.filledTonal(
                  tooltip: tr('Back (keeps playing on the TV)'),
                  onPressed: () => Navigator.of(context).pop(),
                  style: IconButton.styleFrom(backgroundColor: Pal.glassHigh),
                  icon: const Icon(Icons.keyboard_arrow_down_rounded, color: Colors.white),
                ),
                const Spacer(),
                const CastButton(filled: true),
              ]),
              const Spacer(),
              if (item.image != null)
                ClipRRect(
                  borderRadius: BorderRadius.circular(18),
                  child: SizedBox(width: 200, child: netImage(item.image!, width: 400, fallback: const SizedBox(height: 120))),
                ),
              const SizedBox(height: 24),
              Text(item.title, textAlign: TextAlign.center, style: const TextStyle(fontSize: 24, fontWeight: FontWeight.w600)),
              if (item.subtitle != null)
                Padding(
                  padding: const EdgeInsets.only(top: 4),
                  child: Text(item.subtitle!, textAlign: TextAlign.center, style: const TextStyle(color: Colors.white70)),
                ),
              const SizedBox(height: 12),
              Row(mainAxisAlignment: MainAxisAlignment.center, children: [
                const Icon(Icons.cast_connected_rounded, size: 18, color: Pal.amber),
                const SizedBox(width: 8),
                Flexible(child: Text(tr('Playing on {0}', [Cast.deviceName]), style: const TextStyle(color: Pal.amber))),
              ]),
              if (_error != null)
                Padding(
                  padding: const EdgeInsets.only(top: 16),
                  child: Text(_error!, textAlign: TextAlign.center, style: const TextStyle(color: Colors.redAccent)),
                ),
              const Spacer(),
              if (len != null && len > 0) ...[
                Slider(
                  value: _position.clamp(0, len).toDouble(),
                  max: len,
                  activeColor: Pal.amber,
                  onChanged: _ready ? (v) => setState(() => _dragging = v) : null,
                  onChangeEnd: _ready ? _seekTo : null,
                ),
                Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 24),
                  child: Row(children: [
                    Text(_clock(_position), style: const TextStyle(color: Colors.white70)),
                    const Spacer(),
                    Text('-${_clock((len - _position).clamp(0, len).toDouble())}', style: const TextStyle(color: Colors.white70)),
                  ]),
                ),
              ] else
                Text(_clock(_position), style: const TextStyle(color: Colors.white70)),
              const SizedBox(height: 16),
              Row(mainAxisAlignment: MainAxisAlignment.spaceEvenly, children: [
                IconButton(
                  tooltip: tr('Subtitles'),
                  onPressed: _ready ? _pickSubtitles : null,
                  icon: Icon(Icons.subtitles_rounded, color: _sub == null ? Colors.white54 : Colors.white),
                ),
                IconButton(
                  tooltip: _session.nightMode ? tr('Night mode is on: quieter bangs, clearer voices') : tr('Night mode: quieter bangs, clearer voices'),
                  onPressed: _ready
                      ? () {
                          _session.nightMode = !_session.nightMode;
                          // The server makes the sound, so the stream starts again here.
                          _seekTo(_position);
                        }
                      : null,
                  icon: Icon(Icons.volume_down_rounded, color: _session.nightMode ? Colors.white : Colors.white54),
                ),
                IconButton(
                  tooltip: tr('Back 10 seconds'),
                  iconSize: 34,
                  onPressed: _ready ? () => _seekTo(_position - 10) : null,
                  icon: const Icon(Icons.replay_10_rounded),
                ),
                SizedBox(
                  width: 72,
                  height: 72,
                  child: busy
                      ? const Padding(padding: EdgeInsets.all(18), child: CircularProgressIndicator(strokeWidth: 3, color: Pal.amber))
                      : IconButton.filled(
                          style: IconButton.styleFrom(backgroundColor: Colors.white, foregroundColor: Colors.black),
                          tooltip: playing ? tr('Pause') : tr('Play'),
                          iconSize: 40,
                          // Stopped on the TV (or it gave up): the stream has to be opened again.
                          onPressed: () => playing
                              ? Cast.pause()
                              : _state == CastPlay.idle || _state == CastPlay.finished
                                  ? _seekTo(_position)
                                  : Cast.play(),
                          icon: Icon(playing ? Icons.pause_rounded : Icons.play_arrow_rounded),
                        ),
                ),
                IconButton(
                  tooltip: tr('Forward 30 seconds'),
                  iconSize: 34,
                  onPressed: _ready ? () => _seekTo(_position + 30) : null,
                  icon: const Icon(Icons.forward_30_rounded),
                ),
                IconButton(
                  tooltip: tr('Stop'),
                  onPressed: () async {
                    await _save();
                    await Cast.stop();
                    if (context.mounted) Navigator.of(context).pop();
                  },
                  icon: const Icon(Icons.stop_rounded),
                ),
              ]),
            ]),
          ),
        ),
      ]),
    );
  }
}
