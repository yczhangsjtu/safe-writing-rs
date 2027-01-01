import 'dart:convert';
import 'dart:io';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:path_provider/path_provider.dart';
import 'package:safe_writing_mobile/core/app_pin_store.dart';
import 'package:safe_writing_mobile/core/credential_store.dart';
import 'package:safe_writing_mobile/core/protected_password_vault.dart';
import 'package:safe_writing_mobile/core/document_codec.dart';
import 'package:safe_writing_mobile/core/file_store.dart';
import 'package:safe_writing_mobile/core/prefs_store.dart';
import 'package:shared_preferences/shared_preferences.dart';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();

  testWidgets('real Android Keystore save/read/delete and FileStore roundtrip', (tester) async {
    final prefs = await SharedPreferences.getInstance();
    final prefStore = SharedPrefsStore(prefs);
    final backend = KeystoreSecureStorageBackend();
    final creds = CredentialStore(backend, prefStore);
    const testFile = 'keystore-integration-probe';
    final pw = 'Keystore真机测试密码-${DateTime.now().millisecondsSinceEpoch}';

    final vault = ProtectedPasswordVault(credentials: creds, bridge: FakeTeeKeyBridge());
    await vault.savePassword(testFile, pw, '739251');
    expect(await creds.hasSavedPassword(testFile), isTrue);
    final storedEnv = await creds.readProtectedRecord(testFile);
    expect(storedEnv, isNotNull);
    expect(storedEnv!.contains(pw), isFalse, reason: 'Keystore storage must hold ciphertext envelope only');

    await vault.deletePassword(testFile);
    expect(await creds.hasSavedPassword(testFile), isFalse);
    expect(await creds.readProtectedRecord(testFile), isNull);

    final pinStore = AppPinStore(backend, failureDelayMs: 10);
    await pinStore.setPin('739251');
    expect(await pinStore.hasPin(), isTrue);
    expect(await pinStore.verifyPin('739251'), isTrue);
    expect(await pinStore.verifyPin('739250'), isFalse);
    final rawValues = await backend.read('safe_writing_app_pin_verifier_v1');
    expect(rawValues, isNot(contains('739251')));
    await pinStore.clearPin();
    expect(await pinStore.hasPin(), isFalse);
  });

  testWidgets('real FileStore on device encrypt/decrypt article and chat', (tester) async {
    final docs = await getApplicationDocumentsDirectory();
    final dir = Directory('${docs.path}/integration_probe');
    if (await dir.exists()) await dir.delete(recursive: true);
    final store = FileStore(baseDir: dir);
    addTearDown(() async {
      if (await dir.exists()) await dir.delete(recursive: true);
    });

    final articleDoc = SafeDocument.article(passages: [
      PassageData(id: 0, title: '第一章', content: '正文测试 **加粗**'),
      PassageData(id: 1, title: '第二章', content: '第二段内容'),
    ]);
    final cipherA = encryptSafeDocument(articleDoc, 'pw-A');
    await store.writeEncrypted('probe-article', cipherA);
    final readA = utf8.decode(await store.readEncryptedBytes('probe-article'));
    final decryptedA = decryptSafeDocument(readA, 'pw-A');
    expect(decryptedA.mode, DocMode.article);
    expect(decryptedA.passages.length, 2);

    final chatDoc = SafeDocument.chat(
      messages: [ChatMsgData(id: 1, timestamp: 1700000000, content: '# 消息\n聊天正文')],
      nextId: 2,
    );
    final cipherC = encryptSafeDocument(chatDoc, 'pw-C');
    await store.writeEncrypted('probe-chat', cipherC);
    final readC = utf8.decode(await store.readEncryptedBytes('probe-chat'));
    final decryptedC = decryptSafeDocument(readC, 'pw-C');
    expect(decryptedC.mode, DocMode.chat);
    expect(decryptedC.messages.first.content, '# 消息\n聊天正文');
  });

  testWidgets('native MethodChannel bridge responds with device model', (tester) async {
    const channel = MethodChannel('safe_writing/native');
    final model = await channel.invokeMethod<String>('getDeviceModel');
    expect(model, isNotNull);
    expect(model!.isNotEmpty, isTrue);
    // Uninitialized Keystore TEE key must return key_invalidated map (not crash, not plaintext).
    final r = await channel.invokeMethod<Map<dynamic, dynamic>?>('bioUnwrapSecretKey', {
      'cipher_hex': '00112233445566778899aabbccddeeff00112233',
      'iv_hex': '000102030405060708090a0b',
    });
    expect(r, isNotNull);
    expect(r!['success'], isFalse);
  });
}
