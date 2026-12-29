import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/session.dart';
import 'package:palantiri/src/signed.dart';

// Made with openssl and a key only for this test.
final _modulus = BigInt.parse('B24B3145EBE440BDC0188ECDBF88DF607AEB6376A97FD1B98921519BC38009003693E14298891437C85ECFCDFA41CAB60D3B68B744185EF7514BF0C53B1B7EA62D18612DCD67B34DAFEC9E0DC819F6E925D072F0C8DBB2476F459EC6F6D000CEF6379C11715F57865485501383B2296360B7AB6D8844105F025CB8860C2FB0CBA5C24160947C32075FC2D92CA7B947B6FBE26A1512D982408A9628319D45BF1F7FF156E186145775233FDF066BA0EC240F25A7F219EBCBDB765BC31D033F92342421022DBD1FBA1666ED09ED3C4863DF2C931D72A91D43968AE7411BF706DF0587D3E049C7B3F0CC110B9075678621924CA41E674B24C132AEAE00C6C4E58F8B', radix: 16);
const _sum = '5ae2bdc36c52ea6b874a1750cbbe96eb141428c84c0c12dc7319b39346de6eef';
const _signature = 'p7cXbI6pZjJtTEeODg1IaiNkPQ0rcJMLoohq+C6jBxAOzTdxpUgZw3Ez/WWk/aii5hq46ABUKBxk/9x0BU7PQ5Xu8ycsU/Et3DYR2+gw6NzRkC/oAS1eJcYqDSCcnDksKLQsZnA2A9zYvETN0P2YFJZYSX/jL4rG1PEuPC1cE0TNtLOnMYgP/iGC+F/hnNmAbiVV4uGLoAi1EChw4heNysPaOTIIBr2z4lHuqrFKg5sVUjVYI16XyeHuZNx+L6d1RiYnXAmphu4A4FSBCN9wqm9mJm6NJL5Rav03DJsMeroB2joO8hEYi7yMJw5o3JC1WNgidJ/lbx2z6DOKUAyFsg==';

void main() {
  bool right(int build, String sum, String sig) => rightSignature(signedText(build, sum), sig, modulus: _modulus);

  test('a signature by openssl', () {
    expect(right(200, _sum, _signature), isTrue);
    expect(right(200, _sum, '$_signature\n'), isTrue);
  });

  test('anything else is refused', () {
    expect(right(201, _sum, _signature), isFalse);
    expect(right(200, _sum.replaceFirst('5', '6'), _signature), isFalse);
    expect(right(200, _sum, _signature.replaceFirst('A', 'B')), isFalse);
    expect(right(200, _sum, ''), isFalse);
    expect(right(200, _sum, 'not base64!'), isFalse);
    // Another system's app.
    expect(rightSignature(signedText(200, _sum, system: 'linux'), _signature, modulus: _modulus), isFalse);
    // Made with another key than ours.
    expect(rightSignature(signedText(200, _sum), _signature), isFalse);
  });

  test('the key is the one next to the app', () {
    final pem = File('release-key.pub.pem').readAsStringSync();
    expect(pem, contains('BEGIN PUBLIC KEY'));
    expect(ourModulusHex, hasLength(1024));
    expect(pemHex(pem), contains(ourModulusHex));
  });

  test('plain http only at home', () {
    for (final u in ['http://192.168.1.10:8420', 'http://tower:8420', 'http://10.0.0.2', 'http://100.70.1.2:8420', 'http://nas.local', 'http://[fd00::1]:8420', 'http://box.tail1.ts.net']) {
      expect(Session.encrypted(u), u);
    }
    expect(Session.encrypted('http://81.2.3.4:8420'), 'https://81.2.3.4:8420');
    expect(Session.normalise('http://media.example.com'), 'https://media.example.com');
    expect(Session.normalise('81.2.3.4'), 'https://81.2.3.4');
    expect(Session.normalise('192.168.1.10'), 'http://192.168.1.10:8420');
  });
}
