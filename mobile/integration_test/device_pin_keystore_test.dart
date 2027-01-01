import 'dart:io';

import 'package:flutter/material.dart'; // ignore: deprecated_member_use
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
import 'package:safe_writing_mobile/main.dart';
import 'package:safe_writing_mobile/screens/chat_screen.dart';
import 'package:shared_preferences/shared_preferences.dart';

Future<void> enterPadPin(WidgetTester tester, String pin) async {
  for (final ch in pin.split('')) {
    await tester.tap(find.byKey(ValueKey('pin-digit-$ch')));
    await tester.pump(const Duration(milliseconds: 40));
  }
  await tester.tap(find.byKey(const Key('pin-key-confirm')));
  await tester.pump(const Duration(milliseconds: 80));
}

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();

  testWidgets('real Keystore App PIN + saved password two-step dialog on device', (tester) async {
    final prefs = SharedPrefsStore(await SharedPreferences.getInstance());
    final backend = KeystoreSecureStorageBackend();
    final creds = CredentialStore(backend, prefs);
    final pinStore = AppPinStore(backend, failureDelayMs: 20);

    final docs = await getApplicationDocumentsDirectory();
    final testDir = Directory('${docs.path}/app_pin_device_probe');
    if (await testDir.exists()) await testDir.delete(recursive: true);
    final fileStore = FileStore(baseDir: testDir);

    await creds.deletePassword('双因子真机本');
    await pinStore.clearPin();

    final chatDoc = SafeDocument.chat(
      messages: [ChatMsgData(id: 1, timestamp: 1700000000, content: '真实 Keystore 双因子消息')],
      nextId: 2,
    );
    await fileStore.writeEncrypted('双因子真机本', encryptSafeDocument(chatDoc, 'pw-device-1'));

    await pinStore.setPin('482917');
    final app = AppController(
      fileStore: fileStore,
      credentials: creds,
      settings: SettingsStore(prefs),
      teeBridge: FakeTeeKeyBridge(),
      appPinStore: pinStore,
    );
    await app.passwordVault.savePassword('双因子真机本', 'pw-device-1', '482917');
    expect((await creds.readProtectedRecord('双因子真机本'))!.contains('pw-device-1'), isFalse);

    try {
      await app.initialize(startSync: false);
      await tester.pumpWidget(SafeWritingMobileApp(app: app));
      await tester.pump(const Duration(seconds: 1));

      for (var i = 0; i < 30 && find.byKey(const ValueKey('file-item-双因子真机本')).evaluate().isEmpty; i++) {
        await tester.pump(const Duration(milliseconds: 200));
      }
      await tester.tap(find.byKey(const ValueKey('file-item-双因子真机本')));
      for (var i = 0; i < 30 && find.byKey(const Key('custom-pin-pad')).evaluate().isEmpty; i++) {
        await tester.pump(const Duration(milliseconds: 200));
      }
      expect(find.byKey(const Key('custom-pin-pad')), findsOneWidget);
      expect(find.byType(TextField), findsNothing, reason: 'PIN dialog must not use TextField on home list');
      expect(find.textContaining('第 2 步 / 共 2 步'), findsOneWidget);
      expect(app.isUnlocked, isFalse);

      // Wrong PIN -> stays locked, session null.
      await enterPadPin(tester, '000000');
      for (var i = 0; i < 30 && find.text('应用 PIN 不正确，请重新输入').evaluate().isEmpty; i++) {
        await tester.pump(const Duration(milliseconds: 100));
      }
      expect(find.text('应用 PIN 不正确，请重新输入'), findsOneWidget);
      expect(app.isUnlocked, isFalse);
      expect(app.session, isNull);

      // Correct App PIN -> reads real Keystore password and decrypts file.
      await enterPadPin(tester, '482917');
      for (var i = 0; i < 40 && app.session == null; i++) {
        await tester.pump(const Duration(milliseconds: 100));
      }
      expect(app.isUnlocked, isTrue);
      expect(app.session!.doc.mode, DocMode.chat);
      expect(app.session!.doc.messages.single.content, '真实 Keystore 双因子消息');
      await tester.pump(const Duration(seconds: 1));
      expect(find.byType(ChatScreen), findsOneWidget);

      // Cancel saved-password deletion from real Keystore.
      await app.passwordVault.deletePassword('双因子真机本');
      expect(await creds.hasSavedPassword('双因子真机本'), isFalse);
      expect(await backend.read('safe_writing_app_pin_verifier_v1'), isNot(contains('482917')));
    } finally {
      await app.lockNow();
      app.dispose();
      await app.passwordVault.deletePassword('双因子真机本');
      await pinStore.clearPin();
      if (await testDir.exists()) await testDir.delete(recursive: true);
    }
  });
}
