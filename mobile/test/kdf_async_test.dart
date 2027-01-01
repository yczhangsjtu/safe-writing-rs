
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:safe_writing_mobile/core/safe_crypto.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  test('deriveKeyForSaltAsync returns native result when available and falls back identically', () async {
    const ch = MethodChannel('safe_writing/native');
    final expected = deriveKeyForSalt('135790', '0123456789abcdef', 20000, 16);
    final expectedHex = expected.map((b) => b.toRadixString(16).padLeft(2, '0')).join();

    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger.setMockMethodCallHandler(ch, (call) async {
      expect(call.method, 'pbkdf2Sha256');
      return {'success': true, 'key_hex': expectedHex};
    });
    final fromNative = await deriveKeyForSaltAsync('135790', '0123456789abcdef', 20000, 16);
    expect(fromNative, expected);

    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger.setMockMethodCallHandler(ch, (call) async {
      throw PlatformException(code: 'unavailable');
    });
    final fallback = await deriveKeyForSaltAsync('135790', '0123456789abcdef', 20000, 16);
    expect(fallback, expected);
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger.setMockMethodCallHandler(ch, null);
  });
}
