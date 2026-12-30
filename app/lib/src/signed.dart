import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:crypto/crypto.dart';

/// Checks that a Windows or Ubuntu update was made by Lunarwave's own build. Android
/// does this by itself for the APKs; the zip and the .deb are signed with that
/// same key (ci/sign-app.sh), and this is the public half
/// (app/release-key.pub.pem, 4096-bit RSA). It can't be changed without
/// cutting off every app out there from updates.
final BigInt _modulus = BigInt.parse(
    'de1c85cce7c38ffcd5b78ef53a064613e79544a5b09c85d8e9bdb9a09acf0f92d5cc39cd7c16a33adb1aab3958ca1f4b'
    '66324af832bbdf7f44d7d848c37f3e4765a7a52989eba170af7af84760cc41959377982ac25ab45b6f0d9843d3715b96'
    'b3849ca663a856627d946ef5d474af48f67b8f88e948e3c4201ab53005ed86ba45c89a4dea981e1267a9b88659bdd64a'
    '9dddd93e320e915faacd0f2a2f333be41561fcff0447d32ab78638f89e02eb32985ce73bb15e9581d7b6eef144dd3446'
    '02c1e73a186e472d8427d1609a12e47c94d143b593e1fede32d028afb209482528deb6712bfa055f49886e4b8775fd02'
    '0bc15bc0df89c1c84b88bf6b7493331e4bb4d5ca93e02639b1d9ca7cff29b952efc6a8f290b856f7b6b6aa5eea679ea6'
    '884999db197005d283af985bae5139e7888ff2f7e015fed84f207a5c19584ce1bf32fcdffae087618382808a3baebdab'
    '61440837156ef3b368417aa0027f6cca4aaa7613f9657f46a9b7f798c915db9d3d8eabf059d8cdf374a391b0b9fe4eec'
    'c9d1a683c6c46df34ec1b7bef16a24cddc76576197c5c0b6543a33bf10f52ae48499a3bea41fa5f2547eec1e5eb6a9ef'
    '7ad2466ef9034ccf67072e634578430b724e684829c45b30abda81ddb41f7723e5bc730b7a874b2d36253338120219ff'
    '1c389b3833298099682d384a493d2e7a47d3a39ac5ea2015bd22ed2e58a177bf'
    ,
    radix: 16);
final BigInt _exponent = BigInt.from(65537);

/// What is signed: which app, which build (so an old one can't be passed off
/// as new) and the file's own checksum. [system]: windows or linux.
String signedText(int build, String sha256Hex, {String system = 'windows'}) => 'palantiri $system $build $sha256Hex\n';

/// RSA PKCS #1 v1.5 with SHA-256. The expected block is built whole and
/// compared, so nothing in it is read loosely.
bool rightSignature(String text, String signatureBase64, {BigInt? modulus}) {
  final n = modulus ?? _modulus;
  final size = (n.bitLength + 7) ~/ 8;
  final Uint8List sig;
  try {
    sig = base64.decode(signatureBase64.replaceAll(RegExp(r'\s'), ''));
  } on FormatException {
    return false;
  }
  if (sig.length != size) return false;
  final s = _number(sig);
  if (s >= n) return false;
  const sha256Info = [0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05, 0x00, 0x04, 0x20];
  final tail = [...sha256Info, ...sha256.convert(utf8.encode(text)).bytes];
  final want = [0, 1, ...List.filled(size - tail.length - 3, 0xff), 0, ...tail];
  return s.modPow(_exponent, n) == _number(want);
}

BigInt _number(List<int> bytes) =>
    BigInt.parse(bytes.map((b) => b.toRadixString(16).padLeft(2, '0')).join(), radix: 16);

/// Is [file] build [build] of the app, as signed?
Future<bool> isOurs(File file, int build, String? signature, {String system = 'windows'}) async {
  if (signature == null) return false;
  final sum = await sha256.bind(file.openRead()).first;
  return rightSignature(signedText(build, sum.toString(), system: system), signature);
}

/// For the test that both copies of the public key are the same.
String get ourModulusHex => _modulus.toRadixString(16);
String pemHex(String pem) => base64
    .decode(pem.split('\n').where((l) => !l.startsWith('-')).join())
    .map((b) => b.toRadixString(16).padLeft(2, '0'))
    .join();
