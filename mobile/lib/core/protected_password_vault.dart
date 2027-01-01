// ignore_for_file: prefer_initializing_formals
import 'dart:convert';
import 'dart:math';

import 'package:crypto/crypto.dart' as crypto;
import 'package:flutter/services.dart';
import 'package:pointycastle/export.dart';

import 'credential_store.dart';
import 'safe_crypto.dart';

class TeeBridgeException implements Exception {
  final String code;
  final String message;
  TeeBridgeException(this.code, this.message);

  @override
  String toString() => 'TeeBridgeException($code): $message';
}

class TeeCipherBlob {
  final String cipherHex;
  final String ivHex;
  const TeeCipherBlob({required this.cipherHex, required this.ivHex});
}

/// Hardware Keystore key bridge: wrapping/unwrapping the random TEE share requires
/// system BiometricPrompt with CryptoObject on the device. Returned data is never the file password.
abstract class TeeKeyBridge {
  Future<TeeCipherBlob?> wrapKey(Uint8List keyBytes);
  Future<Uint8List?> unwrapKey(String cipherHex, String ivHex);
}

class NativeTeeKeyBridge implements TeeKeyBridge {
  static const MethodChannel _channel = MethodChannel('safe_writing/native');

  @override
  Future<TeeCipherBlob?> wrapKey(Uint8List keyBytes) async {
    final res = await _channel.invokeMethod<Map<dynamic, dynamic>?>(
      'bioWrapSecretKey',
      {'bytes_hex': bytesToHex(keyBytes)},
    );
    if (res == null) return null;
    final err = res['error'] as String?;
    if (res['success'] == true) {
      return TeeCipherBlob(
        cipherHex: res['cipher_hex'] as String,
        ivHex: res['iv_hex'] as String,
      );
    }
    if (err == 'cancelled') return null;
    throw TeeBridgeException(err ?? 'bio_wrap_failed', res['detail']?.toString() ?? '');
  }

  @override
  Future<Uint8List?> unwrapKey(String cipherHex, String ivHex) async {
    final res = await _channel.invokeMethod<Map<dynamic, dynamic>?>(
      'bioUnwrapSecretKey',
      {'cipher_hex': cipherHex, 'iv_hex': ivHex},
    );
    if (res == null) return null;
    final err = res['error'] as String?;
    if (res['success'] == true) {
      return hexToBytes(res['key_hex'] as String);
    }
    if (err == 'cancelled') return null;
    throw TeeBridgeException(err ?? 'bio_unwrap_failed', res['detail']?.toString() ?? '');
  }
}

/// Test-only bridge mimicking the biometric gate around a hardware-wrapped key.
class FakeTeeKeyBridge implements TeeKeyBridge {
  bool allowFingerprint;
  int fingerprintCalls = 0;
  bool throwUnavailable = false;

  FakeTeeKeyBridge({this.allowFingerprint = true, this.throwUnavailable = false});

  static final Uint8List _testMask = Uint8List.fromList(
    List<int>.generate(32, (i) => (i * 37 + 11) & 0xff),
  );

  @override
  Future<TeeCipherBlob?> wrapKey(Uint8List keyBytes) async {
    fingerprintCalls++;
    if (throwUnavailable) throw TeeBridgeException('not_available', 'no fingerprint');
    if (!allowFingerprint) return null;
    final masked = Uint8List.fromList(List<int>.generate(keyBytes.length, (i) => keyBytes[i] ^ _testMask[i]));
    return TeeCipherBlob(cipherHex: bytesToHex(masked), ivHex: bytesToHex(Uint8List.fromList([1, 2, 3])));
  }

  @override
  Future<Uint8List?> unwrapKey(String cipherHex, String ivHex) async {
    fingerprintCalls++;
    if (throwUnavailable) throw TeeBridgeException('not_available', 'no fingerprint');
    if (!allowFingerprint) return null;
    final masked = hexToBytes(cipherHex);
    return Uint8List.fromList(List<int>.generate(masked.length, (i) => masked[i] ^ _testMask[i]));
  }
}

class PinLockedOutException implements Exception {}

class PinTryResult {
  final bool ok;
  final bool lockedOut;
  const PinTryResult._({required this.ok, required this.lockedOut});
  factory PinTryResult.success() => const PinTryResult._(ok: true, lockedOut: false);
  factory PinTryResult.wrong() => const PinTryResult._(ok: false, lockedOut: false);
  factory PinTryResult.exhausted() => const PinTryResult._(ok: false, lockedOut: true);
}

/// Holds ONLY the random TEE key share after system fingerprint auth.
/// File password plaintext never exists in this object until PIN-derived GCM key decrypts C_pw.
class PendingPasswordUnlock {
  Uint8List? _sTee;
  final Uint8List _pwCipher;
  final String _saltHex;
  final KdfAsyncFn _kdf;
  int _attempts = 0;
  static const int maxAttempts = 5;

  PendingPasswordUnlock({
    required Uint8List sTee,
    required Uint8List pwCipher,
    required String saltHex,
    required KdfAsyncFn kdf,
  })  : _sTee = sTee,
        _pwCipher = pwCipher,
        _saltHex = saltHex,
        _kdf = kdf;

  bool get isDisposed => _sTee == null;

  void _wipeS(int bytesLen) {
    _sTee?.fillRange(0, bytesLen, 0);
  }

  Future<PinTryResult> tryPin(String pin) async {
    final keyBytes = _sTee;
    if (keyBytes == null) return PinTryResult.exhausted();
    final pinKey = await _kdf(pin, _saltHex, 50000, 32);
    final combined = _combinedKey(keyBytes, pinKey);
    try {
      final plain = _aesGcm(false, combined, _pwCipher);
      pinKey.fillRange(0, pinKey.length, 0);
      combined.fillRange(0, combined.length, 0);
      // Verify UTF-8 decode succeeds; otherwise treat as wrong PIN.
      final pw = utf8.decode(plain);
      plain.fillRange(0, plain.length, 0);
      _wipeS(keyBytes.length);
      _sTee = null;
      _unlockedPassword = pw;
      return PinTryResult.success();
    } on InvalidCipherTextException {
      pinKey.fillRange(0, pinKey.length, 0);
      combined.fillRange(0, combined.length, 0);
    } on FormatException {
      pinKey.fillRange(0, pinKey.length, 0);
      combined.fillRange(0, combined.length, 0);
    }
    _attempts++;
    if (_attempts >= maxAttempts) {
      _wipeS(keyBytes.length);
      _sTee = null;
      return PinTryResult.exhausted();
    }
    return PinTryResult.wrong();
  }

  String? _unlockedPassword;

  String? takePassword() {
    final p = _unlockedPassword;
    _unlockedPassword = null;
    return p;
  }

  void dispose() {
    final k = _sTee;
    if (k != null) k.fillRange(0, k.length, 0);
    _sTee = null;
    _unlockedPassword = null;
  }
}

Uint8List _combinedKey(Uint8List sTee, Uint8List pinKey) {
  final both = Uint8List(sTee.length + pinKey.length)
    ..setRange(0, sTee.length, sTee)
    ..setRange(sTee.length, sTee.length + pinKey.length, pinKey);
  return Uint8List.fromList(crypto.sha256.convert(both).bytes);
}

Uint8List _aesGcm(bool encrypt, Uint8List key, Uint8List input) {
  if (encrypt) {
    final iv = randomBytes(12);
    final cipher = GCMBlockCipher(AESEngine())
      ..init(true, AEADParameters(KeyParameter(key), 128, iv, Uint8List(0)));
    final out = Uint8List(input.length + 32);
    var off = cipher.processBytes(input, 0, input.length, out, 0);
    off += cipher.doFinal(out, off);
    return Uint8List.fromList([...iv, ...out.sublist(0, off)]);
  } else {
    if (input.length < 29) throw const FormatException('ciphertext too short');
    final iv = Uint8List.sublistView(input, 0, 12);
    final body = Uint8List.sublistView(input, 12);
    final cipher = GCMBlockCipher(AESEngine())
      ..init(false, AEADParameters(KeyParameter(key), 128, iv, Uint8List(0)));
    final out = Uint8List(body.length + 32);
    var off = cipher.processBytes(body, 0, body.length, out, 0);
    off += cipher.doFinal(out, off);
    return Uint8List.fromList(out.sublist(0, off));
  }
}

Uint8List randomBytes(int n) {
  final rng = Random.secure();
  return Uint8List.fromList(List<int>.generate(n, (_) => rng.nextInt(256)));
}

String bytesToHex(List<int> bytes) =>
    bytes.map((b) => b.toRadixString(16).padLeft(2, '0')).join();

Uint8List hexToBytes(String s) {
  final out = Uint8List(s.length ~/ 2);
  for (var i = 0; i < out.length; i++) {
    out[i] = int.parse(s.substring(i * 2, i * 2 + 2), radix: 16);
  }
  return out;
}

/// Stores ONLY an encrypted envelope in secure storage: no plaintext password on disk ever.
class ProtectedPasswordVault {
  final CredentialStore credentials;
  final TeeKeyBridge bridge;
  final KdfAsyncFn _kdf;

  ProtectedPasswordVault({
    required this.credentials,
    required this.bridge,
    KdfAsyncFn? kdf,
  }) : _kdf = kdf ?? deriveKeyForSaltAsync;

  Future<void> savePassword(String bareName, String password, String appPin) async {
    final sTee = randomBytes(32);
    final saltBytes = randomBytes(16);
    final saltHex = bytesToHex(saltBytes);
    final pinKey = await _kdf(appPin, saltHex, 50000, 32);
    Uint8List? combined;
    try {
      final blob = await bridge.wrapKey(sTee);
      if (blob == null) {
        throw StateError('指纹验证取消，未保存密码');
      }
      combined = _combinedKey(sTee, pinKey);
      final pwCipher = _aesGcm(true, combined, Uint8List.fromList(utf8.encode(password)));
      final env = jsonEncode({
        'v': 2,
        'tc': blob.cipherHex,
        'tiv': blob.ivHex,
        'pc': base64Encode(pwCipher),
        'salt': saltHex,
      });
      await credentials.writeProtectedRecord(bareName, env);
    } finally {
      pinKey.fillRange(0, pinKey.length, 0);
      sTee.fillRange(0, sTee.length, 0);
      combined?.fillRange(0, combined.length, 0);
    }
  }

  Future<PendingPasswordUnlock?> startUnlock(String bareName) async {
    final raw = await credentials.readProtectedRecord(bareName);
    if (raw == null) throw StateError('未找到已保存密码（可能已被删除）');
    final env = jsonDecode(raw) as Map<String, dynamic>;
    if (env['v'] != 2) throw StateError('已存密码格式过旧，请删除后重新保存');
    final sTee = await bridge.unwrapKey(env['tc'] as String, env['tiv'] as String);
    if (sTee == null) return null;
    return PendingPasswordUnlock(
      sTee: sTee,
      pwCipher: Uint8List.fromList(base64Decode(env['pc'] as String)),
      saltHex: env['salt'] as String,
      kdf: _kdf,
    );
  }

  Future<bool> hasPassword(String bareName) => credentials.hasSavedPassword(bareName);

  Future<void> deletePassword(String bareName) => credentials.deletePassword(bareName);

  Future<void> clearAllPasswords() async {
    final names = await credentials.savedFilesIndex();
    for (final n in names) {
      await credentials.deletePassword(n);
    }
  }
}
