import 'dart:math';
import 'dart:typed_data';

import 'credential_store.dart';
import 'safe_crypto.dart';

class AppPinStore {
  static const _verifierKey = 'safe_writing_app_pin_verifier_v1';
  static const int _iterations = 20000;

  final SecureStorageBackend _backend;
  final int failureDelayMs;
  final KdfAsyncFn _kdf;

  AppPinStore(this._backend, {this.failureDelayMs = 250, KdfAsyncFn? kdf})
      : _kdf = kdf ?? deriveKeyForSaltAsync;

  static bool isValidPinFormat(String pin) =>
      RegExp(r'^\d{4,12}$').hasMatch(pin);

  Future<bool> hasPin() async {
    final v = await _backend.read(_verifierKey);
    return v != null && v.startsWith('pbkdf2_sha256\$');
  }

  Future<void> setPin(String pin) async {
    if (!isValidPinFormat(pin)) {
      throw ArgumentError('应用 PIN 需为 4–12 位纯数字');
    }
    final salt = _randomHex(16);
    final hash = await _hashHex(pin, salt, _iterations);
    final record = 'pbkdf2_sha256\$$_iterations\$$salt\$$hash';
    await _backend.write(_verifierKey, record);
    final readBack = await _backend.read(_verifierKey);
    if (readBack != record) {
      throw StateError('应用 PIN 校验值写入安全存储后验证失败');
    }
  }

  Future<void> clearPin() async {
    await _backend.delete(_verifierKey);
    await _backend.delete(_verifierKey);
    final after = await _backend.read(_verifierKey);
    if (after != null) throw StateError('删除应用 PIN 失败');
  }

  Future<bool> verifyPin(String pin) async {
    final record = await _backend.read(_verifierKey);
    if (record == null || !record.startsWith('pbkdf2_sha256\$')) return false;
    final parts = record.split('\$');
    if (parts.length != 4) return false;
    final iterations = int.tryParse(parts[1]) ?? 0;
    final salt = parts[2];
    final expected = parts[3];
    if (iterations <= 0 || salt.isEmpty || expected.isEmpty) return false;

    final actual = await _hashHex(pin, salt, iterations);
    final ok = _constantTimeEquals(actual.codeUnits, expected.codeUnits);
    if (!ok && failureDelayMs > 0) {
      await Future<void>.delayed(Duration(milliseconds: failureDelayMs));
    }
    return ok;
  }

  Future<String> _hashHex(String pin, String salt, int iterations) async {
    final bytes = await _kdf(pin, salt, iterations, 16);
    return bytes.map((b) => b.toRadixString(16).padLeft(2, '0')).join();
  }

  static bool _constantTimeEquals(List<int> a, List<int> b) {
    if (a.length != b.length) return false;
    var diff = 0;
    for (var i = 0; i < a.length; i++) {
      diff |= a[i] ^ b[i];
    }
    return diff == 0;
  }

  static String _randomHex(int len) {
    final rng = Random.secure();
    final bytes = Uint8List.fromList(List<int>.generate(len, (_) => rng.nextInt(256)));
    return bytes.map((b) => b.toRadixString(16).padLeft(2, '0')).join();
  }
}
