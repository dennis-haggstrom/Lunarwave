import 'dart:async';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/device.dart';
import 'package:palantiri/src/mine.dart' show ServerError;
import 'package:palantiri/src/plain.dart';

void main() {
  test('Errors are said in words, never as technical text', () {
    expect(plain(const SocketException('Connection refused, errno = 111')), unreachable);
    expect(plain(const FileSystemException('Cannot rename file', 'x', OSError('used by another process', 32))), startsWith('A file on this device'));
    expect(plain(const FileSystemException('Cannot write', 'x', OSError('full', 28))), startsWith('There isn’t enough room'));
    expect(plain(TimeoutException('Future not completed')), startsWith('The server took too long'));
    expect(plain(ServerError(409, '{"error":"that name is taken"}')), 'That name is taken.');
    expect(plain(ServerError(502, '<html>Bad gateway</html>')), startsWith('The server isn’t answering'));
    expect(plain(Exception('This is only a preview.')), 'This is only a preview.');
    expect(plain(StateError('Bad state: no element')), 'Something went wrong. Try again.');
  });

  test('A device is called what its owner called it, and what it is', () {
    expect(Device.named("Dennis's Pixel", 'Google Pixel 11 Pro'), "Dennis's Pixel (Google Pixel 11 Pro)");
    expect(Device.named('GAMING', 'Windows PC'), 'GAMING (Windows PC)');
    expect(Device.named('Pixel 11 Pro', 'Google Pixel 11 Pro'), 'Google Pixel 11 Pro');
    expect(Device.named('', 'Windows PC'), 'Windows PC');
    expect(Device.named('x' * 80, 'Windows PC').length, lessThan(61));
  });
}
