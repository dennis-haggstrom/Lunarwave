import 'dart:convert';
import 'dart:io' as io;

import 'package:cached_network_image/cached_network_image.dart';
import 'package:file/file.dart';
import 'package:file/local.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter_cache_manager/flutter_cache_manager.dart' hide FileSystem;
import 'package:path_provider/path_provider.dart';

/// Windows: a virus scanner or the search index opens new files for a
/// moment, and until it lets go they can't be renamed, deleted or replaced.
bool inUse(io.FileSystemException e) =>
    io.Platform.isWindows &&
    // Access denied (folders say this), sharing violation, lock violation,
    // folder not empty (a file in it is still being deleted).
    const {5, 32, 33, 145}.contains(e.osError?.errorCode);

/// Does [act], again and again for a while when something else has the file.
Future<T> whenFree<T>(
  Future<T> Function() act, {
  int tries = 40,
  Duration pause = const Duration(milliseconds: 250),
  bool Function(io.FileSystemException) busy = inUse,
}) async {
  for (var i = 1;; i++) {
    try {
      return await act();
    } on io.FileSystemException catch (e) {
      if (i >= tries || !busy(e)) rethrow;
      await Future<void>.delayed(pause);
    }
  }
}

/// Windows: the list of saved posters is written with the patience above.
/// The package itself gives up at once, and reports it as an app error.
Future<void> patientPictures() async {
  if (!io.Platform.isWindows) return;
  try {
    final dir = await getApplicationSupportDirectory();
    CachedNetworkImageProvider.defaultCacheManager =
        _Pictures(PatientFiles().file('${dir.path}${io.Platform.pathSeparator}${DefaultCacheManager.key}.json'));
  } catch (_) {} // The package's own way, then.
}

class _Pictures extends CacheManager with ImageCacheManager {
  _Pictures(File list) : super(Config(DefaultCacheManager.key, repo: JsonCacheInfoRepository.withFile(list)));
}

@visibleForTesting
class PatientFiles extends ForwardingFileSystem {
  final bool Function(io.FileSystemException) busy;
  final int tries;
  final Duration pause;
  PatientFiles({
    FileSystem on = const LocalFileSystem(),
    this.busy = inUse,
    this.tries = 20,
    this.pause = const Duration(milliseconds: 100),
  }) : super(on);

  @override
  File file(dynamic path) => _PatientFile(this, delegate.file(path));
}

class _PatientFile extends ForwardingFileSystemEntity<File, io.File> with ForwardingFile {
  @override
  final PatientFiles fileSystem;
  @override
  final io.File delegate;
  _PatientFile(this.fileSystem, this.delegate);

  @override
  File wrapFile(io.File delegate) => _PatientFile(fileSystem, delegate);
  @override
  Directory wrapDirectory(io.Directory delegate) => fileSystem.directory(delegate.path);
  @override
  Link wrapLink(io.Link delegate) => fileSystem.link(delegate.path);

  // What it holds is not what was meant to be written, so it must not take
  // the place of the list.
  bool _unwritten = false;

  /// Still in use after all that: this time the list isn't saved. The next
  /// poster writes all of it again, and at worst some are fetched once more.
  Future<File> _try(Future<io.File> Function() act) async {
    try {
      return wrapFile(await whenFree(act, tries: fileSystem.tries, pause: fileSystem.pause, busy: fileSystem.busy));
    } on io.FileSystemException catch (e) {
      if (!fileSystem.busy(e)) rethrow;
      _unwritten = true;
      return this;
    }
  }

  @override
  Future<File> rename(String newPath) async => _unwritten ? this : await _try(() => delegate.rename(newPath));

  @override
  Future<File> writeAsString(String contents, {io.FileMode mode = io.FileMode.write, Encoding encoding = utf8, bool flush = false}) =>
      _try(() => delegate.writeAsString(contents, mode: mode, encoding: encoding, flush: flush));
}
