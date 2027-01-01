import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:path_provider/path_provider.dart';
import 'package:safe_writing_mobile/app_controller.dart';
import 'package:safe_writing_mobile/core/credential_store.dart';
import 'package:safe_writing_mobile/core/document_codec.dart';
import 'package:safe_writing_mobile/core/file_store.dart';
import 'package:safe_writing_mobile/core/prefs_store.dart';
import 'package:safe_writing_mobile/core/settings_store.dart';
import 'package:shared_preferences/shared_preferences.dart';

class _Relay extends WidgetsBindingObserver {
  _Relay(this.app);
  final AppController app;
  final List<AppLifecycleState> seen = <AppLifecycleState>[];

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    seen.add(state);
    app.handleLifecycleState(state);
  }
}

const pcLanIp = String.fromEnvironment('PC_LAN_IP', defaultValue: '192.168.0.107');

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();

  test('real hardware power-key screen off delivers lifecycle lock and persists', () async {
    final prefs = SharedPrefsStore(await SharedPreferences.getInstance());
    final creds = CredentialStore(KeystoreSecureStorageBackend(), prefs);
    final docs = await getApplicationDocumentsDirectory();
    final testDir = Directory('${docs.path}/screen_off_probe');
    if (await testDir.exists()) await testDir.delete(recursive: true);
    final fileStore = FileStore(baseDir: testDir);
    final app = AppController(
      fileStore: fileStore,
      credentials: creds,
      settings: SettingsStore(prefs),
    );
    final relay = _Relay(app);
    WidgetsBinding.instance.addObserver(relay);
    Socket? sock;

    try {
      await app.initialize(startSync: false);
      final initial = SafeDocument.article(passages: [PassageData(id: 0, title: '第一节', content: '原始内容')]);
      await fileStore.writeEncrypted('息屏测试本', encryptSafeDocument(initial, '息屏密码pw'));
      expect(await app.unlockManually('息屏测试本', '息屏密码pw', savePassword: false), isNull);
      app.session!.updatePassageContent(0, '息屏前刚输入且尚未到防抖保存时间的改动内容');

      sock = await Socket.connect(pcLanIp, 47396, timeout: const Duration(seconds: 10));
      sock.writeln('WAKE_ME');
      await sock.flush();

      final reader = utf8.decoder.bind(sock).transform(const LineSplitter());
      final goIt = StreamIterator<String>(reader);
      expect(await goIt.moveNext().timeout(const Duration(seconds: 15)), isTrue);
      expect(goIt.current, 'GO');

      for (var i = 0; i < 50 && app.isUnlocked; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 200));
      }
      expect(app.isUnlocked, isFalse, reason: 'hardware screen-off must auto-lock (seen: ${relay.seen})');
      expect(app.session, isNull);

      final persisted = await fileStore.readEncrypted('息屏测试本');
      final dec = decryptSafeDocument(persisted ?? '', '息屏密码pw');
      expect(dec.passages.first.content, '息屏前刚输入且尚未到防抖保存时间的改动内容');
    } finally {
      await app.lockNow();
      WidgetsBinding.instance.removeObserver(relay);
      await sock?.close();
      app.dispose();
      if (await testDir.exists()) await testDir.delete(recursive: true);
    }
  });
}
