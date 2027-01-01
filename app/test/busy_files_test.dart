import 'dart:convert';
import 'dart:io' as io;

import 'package:file/memory.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter_cache_manager/flutter_cache_manager.dart' hide FileSystem;
import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/busy_files.dart';

const _held = io.FileSystemException('Cannot rename', 'x', io.OSError('used by another process', 32));
bool _busy(io.FileSystemException e) => e.osError?.errorCode == 32;
const _soon = Duration(milliseconds: 1);

void main() {
  test('A file someone else has is tried again until it is free', () async {
    var n = 0;
    expect(await whenFree(() async => ++n < 4 ? throw _held : n, pause: _soon, busy: _busy), 4);
    n = 0;
    await expectLater(whenFree(() async => throw (n++, _held).$2, tries: 3, pause: _soon, busy: _busy), throwsA(_held));
    expect(n, 3);
    n = 0;
    const full = io.FileSystemException('Cannot write', 'x', io.OSError('disk full', 112));
    await expectLater(whenFree(() async => throw (n++, full).$2, pause: _soon, busy: _busy), throwsA(full));
    expect(n, 1);
  });

  for (final (name, held) in [('for a moment', 3), ('all the time', 1 << 30)]) {
    test('The list of posters, held $name', () async {
      var left = held;
      final disk = MemoryFileSystem(opHandle: (path, op) {
        if (path.endsWith('.tmp') && op == FileSystemOp.write && left-- > 0) throw _held;
      });
      final errors = <Object>[];
      final before = FlutterError.onError;
      FlutterError.onError = (d) => errors.add(d.exception);
      addTearDown(() => FlutterError.onError = before);
      final repo = JsonCacheInfoRepository.withFile(PatientFiles(on: disk, busy: _busy, tries: 5, pause: _soon).file('/list.json'));
      disk.file('/list.json').writeAsStringSync('[]');
      await repo.open();
      for (var i = 0; i < 5; i++) {
        await repo.insert(CacheObject('http://a/$i', relativePath: '$i.jpg', validTill: DateTime(2030)));
      }
      expect(errors, isEmpty);
      final saved = disk.file('/list.json');
      if (held < 10) {
        expect(jsonDecode(saved.readAsStringSync()), hasLength(5));
      } else {
        expect(saved.readAsStringSync(), '[]'); // As it was, not emptied.
      }
      expect(await repo.getAllObjects(), hasLength(5));
    });
  }
}
