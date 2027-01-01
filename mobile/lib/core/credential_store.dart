import 'dart:convert';

import 'package:flutter_secure_storage/flutter_secure_storage.dart';

import 'prefs_store.dart';
import 'safe_crypto.dart';

abstract class SecureStorageBackend {
  Future<void> write(String key, String value);
  Future<String?> read(String key);
  Future<void> delete(String key);
}

class KeystoreSecureStorageBackend implements SecureStorageBackend {
  final FlutterSecureStorage _storage;

  // Default AndroidOptions in v11: Android Keystore RSA-OAEP wrapped key + AES-GCM encrypted values.
  KeystoreSecureStorageBackend({FlutterSecureStorage? storage})
      : _storage = storage ?? const FlutterSecureStorage(aOptions: AndroidOptions());

  @override
  Future<void> write(String key, String value) => _storage.write(key: key, value: value);

  @override
  Future<String?> read(String key) => _storage.read(key: key);

  @override
  Future<void> delete(String key) => _storage.delete(key: key);
}

class InMemorySecureStorageBackend implements SecureStorageBackend {
  final Map<String, String> store = {};
  int deleteCalls = 0;

  @override
  Future<void> write(String key, String value) async {
    store[key] = value;
  }

  @override
  Future<String?> read(String key) async => store[key];

  @override
  Future<void> delete(String key) async {
    deleteCalls++;
    store.remove(key);
  }
}

class CredentialStore {
  static const _indexKey = 'saved_password_file_index';

  final SecureStorageBackend _backend;
  final PrefsStore _prefs;

  CredentialStore(this._backend, this._prefs);

  SecureStorageBackend get storageBackend => _backend;
  PrefsStore get prefsStore => _prefs;

  String _keyFor(String bareName) =>
      'sw_pw_${sha256Hex(utf8.encode(bareName)).substring(0, 32)}';

  /// Stores ciphertext envelope string only (never plaintext file password).
  Future<void> writeProtectedRecord(String bareName, String record) async {
    final key = _keyFor(bareName);
    await _backend.write(key, record);
    final readBack = await _backend.read(key);
    if (readBack != record) {
      throw StateError('密码密文包写入安全存储后校验失败');
    }
    final idx = (await _prefs.getStringList(_indexKey)) ?? <String>[];
    if (!idx.contains(bareName)) {
      idx.add(bareName);
      await _prefs.setStringList(_indexKey, idx);
    }
  }

  Future<String?> readProtectedRecord(String bareName) =>
      _backend.read(_keyFor(bareName));

  Future<bool> hasSavedPassword(String bareName) async {
    final idx = (await _prefs.getStringList(_indexKey)) ?? <String>[];
    return idx.contains(bareName);
  }

  /// Deletes password from Keystore-backed storage and verifies it is gone.
  Future<void> deletePassword(String bareName) async {
    final key = _keyFor(bareName);
    await _backend.delete(key);
    // Belt-and-suspenders second delete to clear any platform namespace copies.
    await _backend.delete(key);
    final after = await _backend.read(key);
    if (after != null) {
      throw StateError('从安全存储删除密码失败');
    }
    final idx = (await _prefs.getStringList(_indexKey)) ?? <String>[];
    if (idx.remove(bareName)) {
      await _prefs.setStringList(_indexKey, idx);
    }
  }

  Future<List<String>> savedFilesIndex() async {
    final idx = (await _prefs.getStringList(_indexKey)) ?? <String>[];
    return List<String>.from(idx);
  }
}
