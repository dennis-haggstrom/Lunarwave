import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';

import 'mine.dart';
import 'rust/api/palantiri.dart';
import 'session.dart';
import 'words.dart';

/// The rows on Home: which ones this person wants and in what order. Kept on
/// the server, so it is the same on their phone and their TV.
class HomeRows extends ChangeNotifier {
  HomeRows._();
  static final instance = HomeRows._();

  /// Every row, in the order they come when nobody has changed anything.
  static const all = ['continue', 'nextup', 'mylist', 'downloads', 'like1', 'recent', 'newshows', 'because', 'like2', 'tonight', 'collections', 'rated', 'decade'];

  List<String> _order = const [];
  Set<String> _hidden = const {};
  int? _user;

  bool shows(String id) => !_hidden.contains(id);
  bool get changed => _order.isNotEmpty || _hidden.isNotEmpty;

  /// All rows in this person's order.
  List<String> get order => arrange(_order);

  /// [chosen] first; a row it doesn't name (a new one) comes after the one
  /// it usually follows.
  static List<String> arrange(List<String> chosen) {
    final out = [for (final id in chosen.toSet()) if (all.contains(id)) id];
    for (final (i, id) in all.indexed) {
      if (out.contains(id)) continue;
      out.insert(i == 0 ? 0 : out.indexOf(all[i - 1]) + 1, id);
    }
    return out;
  }

  void _fill(Object? r) {
    if (r is! Map) return;
    _order = [for (final x in r['order'] as List? ?? const []) '$x'];
    _hidden = {for (final x in r['hidden'] as List? ?? const []) '$x'};
  }

  Map<String, Object> get _asJson => {'order': _order, 'hidden': _hidden.toList()};

  Future<void> load(Session s) async {
    final u = s.user?.id;
    if (u == null || s.token == null || _user == u) return;
    _user = u;
    _order = const [];
    _hidden = const {};
    // As it was last time, until the server has answered.
    try {
      if (s.savedHomeRows case final saved?) _fill(jsonDecode(saved));
    } catch (_) {}
    try {
      _fill(await callServer(s, 'GET', '/api/me/home'));
      s.savedHomeRows = jsonEncode(_asJson);
      notifyListeners();
    } catch (_) {
      _user = null; // try again next time
    }
  }

  Future<void> save(Session s, {List<String>? order, Set<String>? hidden}) async {
    _order = order ?? _order;
    _hidden = hidden ?? _hidden;
    notifyListeners();
    s.savedHomeRows = jsonEncode(_asJson);
    await callServer(s, 'PUT', '/api/me/home', body: _asJson);
  }

  Future<void> show(Session s, String id, bool on) => save(s, hidden: on ? ({..._hidden}..remove(id)) : {..._hidden, id});

  Future<void> reset(Session s) => save(s, order: const [], hidden: const {});

  /// What the server called its own rows last ("Because you like thrillers").
  static final _titles = <String, String>{};
  static void named(List<Shelf> shelves) {
    _titles
      ..clear()
      ..addAll({for (final x in shelves) x.id: x.title});
  }

  static String title(String id) => switch (id) {
        'continue' => tr('Continue watching'),
        'nextup' => tr('Next up'),
        'mylist' => tr('My list'),
        'downloads' => tr('On this phone'),
        'recent' => tr('Recently added films'),
        'newshows' => tr('New shows'),
        'collections' => tr('Collections'),
        _ => _titles[id] ??
            switch (id) {
              'because' => tr('Like the last film you watched'),
              'like1' => tr('The kind of film you watch the most'),
              'like2' => tr('Another kind of film you like'),
              'tonight' => tr('For a short evening'),
              'rated' => tr('Best rated'),
              _ => tr('From one decade'),
            },
      };
}
