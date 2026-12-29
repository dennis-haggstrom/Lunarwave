import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/updates.dart';

/// What the new app does when it takes the old one's place. Tried with files
/// in temporary folders; real apps on Windows and Android are tried in CI.
void main() {
  late Directory box;
  final temp = Directory.systemTemp.path;
  File left(String end) => File('$temp/palantiri-update.$end');

  setUp(() {
    box = Directory.systemTemp.createTempSync('self-update');
    for (final (path, text) in [
      ('new/app', 'two'),
      ('new/data/code', 'two'),
      ('new/data/more', 'two'),
      ('home/app', 'one'),
      ('home/data/code', 'one'),
      ('home/notes', 'mine'),
    ]) {
      File('${box.path}/$path')
        ..parent.createSync(recursive: true)
        ..writeAsStringSync(text);
    }
    for (final e in ['log', 'busy', 'reopen']) {
      if (left(e).existsSync()) left(e).deleteSync();
    }
  });
  tearDown(() => box.deleteSync(recursive: true));

  Future<void> finish() => finishWindowsUpdate(
        ['--finish-update', '1', '${box.path}/new', '${box.path}/home', 'app', 'quietly'],
        pause: const Duration(milliseconds: 5),
      );
  String home(String f) => File('${box.path}/home/$f').readAsStringSync();

  test('puts every file in place and leaves the rest', () async {
    await finish();
    expect([home('app'), home('data/code'), home('data/more'), home('notes')], ['two', 'two', 'two', 'mine']);
    expect(Directory('${box.path}/home').listSync(recursive: true).where((f) => f.path.endsWith('.new')), isEmpty);
    expect(left('log').readAsStringSync(), contains('DONE (3 files)'));
    expect(left('busy').existsSync(), isFalse);
    expect(lastWindowsUpdateFailure(), isNull);
  });

  test('an app that is still open is left whole', () async {
    // A program that runs can't be written to.
    File('/bin/bash').copySync('${box.path}/home/data/code');
    Process.runSync('chmod', ['+x', '${box.path}/home/data/code']);
    final app = await Process.start('${box.path}/home/data/code', ['-c', 'echo up; read x']);
    await app.stdout.first; // It runs.
    await finish();
    app.kill();
    expect(home('app'), 'one');
    expect(File('${box.path}/home/data/more').existsSync(), isFalse);
    expect(left('log').readAsStringSync(), contains('LATER'));
    expect(left('log').readAsStringSync(), isNot(contains('FAILED')));
  });

  test('what a broken update left does not keep the app from starting', () async {
    expect(await startsLater(), isFalse);
    left('busy').writeAsStringSync('');
    expect(await startsLater(), isFalse);
    expect(left('busy').existsSync(), isFalse);
    expect(left('reopen').existsSync(), isFalse);
  });

  test('an app opened in the middle steps aside', () async {
    // Locks count between programs, so another one holds it.
    left('busy').writeAsStringSync('');
    final other = await Process.start('python3', [
      '-c',
      'import fcntl,sys;f=open(sys.argv[1],"a");fcntl.lockf(f,fcntl.LOCK_EX);print("held",flush=True);sys.stdin.read()',
      left('busy').path,
    ]);
    await other.stdout.first;
    expect(await startsLater(), isTrue);
    expect(left('reopen').existsSync(), isTrue);
    other.kill();
    await other.exitCode;
    left('busy').deleteSync();
    left('reopen').deleteSync();
  });

  test('what is said after installing on Ubuntu', () {
    expect(debMessage(0, 'a warning'), isNull);
    expect(debMessage(126, ''), contains('password'));
    expect(debMessage(127, ''), contains('password'));
    expect(debMessage(3, '1\n2\n3\n4\nnot signed by Lunarwave\n'), endsWith('2\n3\n4\nnot signed by Lunarwave'));
  });
}
