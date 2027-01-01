import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:path_provider/path_provider.dart';
import 'package:safe_writing_mobile/app_controller.dart';
import 'package:safe_writing_mobile/core/app_pin_store.dart';
import 'package:safe_writing_mobile/core/credential_store.dart';
import 'package:safe_writing_mobile/core/document_codec.dart';
import 'package:safe_writing_mobile/core/file_store.dart';
import 'package:safe_writing_mobile/core/prefs_store.dart';
import 'package:safe_writing_mobile/core/protected_password_vault.dart';
import 'package:safe_writing_mobile/core/settings_store.dart';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();

  test('real hardware Keystore CryptoObject TEE + App PIN full positive unlock', () async {
    Socket? sig;
    try { sig = await Socket.connect('192.168.0.107', 47397, timeout: const Duration(seconds: 5)); } catch (_) {}
    void mark(String m) { sig?.writeln(m); }
    final prefs = InMemoryPrefsStore();
    final backend = KeystoreSecureStorageBackend();
    final creds = CredentialStore(backend, prefs);
    final pinStore = AppPinStore(backend, failureDelayMs: 10);
    final docs = await getApplicationDocumentsDirectory();
    final dir = Directory('${docs.path}/real_tee_probe');
    if (await dir.exists()) await dir.delete(recursive: true);
    final store = FileStore(baseDir: dir);

    await creds.deletePassword('真TEE本');
    await pinStore.clearPin();

    const filePw = '真TEE密码456';
    final cipher = encryptSafeDocument(
      SafeDocument.chat(messages: [ChatMsgData(id: 1, timestamp: 1700000000, content: '硬件密钥保护的消息')], nextId: 2),
      filePw,
    );
    await store.writeEncrypted('真TEE本', cipher);
    final origHash = await store.fileHash('真TEE本');

    await pinStore.setPin('482917');
    final app = AppController(
      fileStore: store,
      credentials: creds,
      settings: SettingsStore(InMemoryPrefsStore()),
      teeBridge: NativeTeeKeyBridge(),
      appPinStore: pinStore,
      pinVerifyDialog: (verify, {title, subtitle}) => verify('482917'),
    );

    try {
      mark('PROMPT_1_SAVE');
      await app.passwordVault.savePassword('真TEE本', filePw, '482917').timeout(const Duration(seconds: 80));
      mark('SAVE_DONE');
      expect(await creds.hasSavedPassword('真TEE本'), isTrue);
      expect((await creds.readProtectedRecord('真TEE本'))!.contains(filePw), isFalse);

      // Prompt 2: fingerprint with CryptoObject unlocks TEE share in TEE, then App PIN GCM decrypts password.
      mark('PROMPT_2_UNLOCK');
      final outcome = await app.unlockWithSavedCredential('真TEE本').timeout(const Duration(seconds: 80));
      mark('UNLOCK_DONE');
      expect(outcome.unlocked, isTrue, reason: outcome.errorMessage);
      expect(app.session, isNotNull);
      expect(app.session!.doc.messages.single.content, '硬件密钥保护的消息');

      // Reader read-only guarantee on real file.
      app.enterReaderMode();
      expect(app.session!.isReadOnly, isTrue);
      await app.lockNow().timeout(const Duration(seconds: 30));
      expect(await store.fileHash('真TEE本'), origHash);
    } finally {
      await app.lockNow();
      app.dispose();
      await creds.deletePassword('真TEE本');
      await pinStore.clearPin();
      if (await dir.exists()) await dir.delete(recursive: true);
      mark('FINALLY_DONE');
      await sig?.close();
    }
  }, timeout: const Timeout(Duration(seconds: 150)));
}
