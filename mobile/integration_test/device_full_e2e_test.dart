import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart'; // ignore: deprecated_member_use
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:path_provider/path_provider.dart';
import 'package:safe_writing_mobile/app_controller.dart';
import 'package:safe_writing_mobile/core/credential_store.dart';
import 'package:safe_writing_mobile/core/document_codec.dart';
import 'package:safe_writing_mobile/core/file_store.dart';
import 'package:safe_writing_mobile/core/prefs_store.dart';
import 'package:safe_writing_mobile/core/protected_password_vault.dart';
import 'package:safe_writing_mobile/core/settings_store.dart';
import 'package:safe_writing_mobile/core/sync_engine.dart';
import 'package:safe_writing_mobile/main.dart';
import 'package:shared_preferences/shared_preferences.dart';

const pcLanIp = String.fromEnvironment('PC_LAN_IP', defaultValue: '192.168.0.107');

String hexOf(List<int> bytes) =>
    bytes.map((b) => b.toRadixString(16).padLeft(2, '0')).join();

Future<void> pumpUntilFound(WidgetTester tester, Finder finder, {int maxRounds = 40}) async {
  for (var i = 0; i < maxRounds; i++) {
    await tester.pump(const Duration(milliseconds: 200));
    if (finder.evaluate().isNotEmpty) return;
  }
  fail('Timed out waiting for finder: $finder');
}

Future<void> pumpUntilGone(WidgetTester tester, Finder finder, {int maxRounds = 40}) async {
  for (var i = 0; i < maxRounds; i++) {
    await tester.pump(const Duration(milliseconds: 200));
    if (finder.evaluate().isEmpty) return;
  }
  fail('Timed out waiting for disappearance of: $finder');
}

Future<void> tapSafe(WidgetTester tester, Finder finder) async {
  await pumpUntilFound(tester, finder);
  await tester.ensureVisible(finder.first);
  await tester.pump(const Duration(milliseconds: 250));
  await tester.tap(finder.first);
  await tester.pump(const Duration(milliseconds: 350));
}

class CoordClient {
  Socket? _sock;
  StreamIterator<String>? _it;

  Future<void> connect(String host, int port) async {
    _sock = await Socket.connect(host, port, timeout: const Duration(seconds: 8));
    final lines = utf8.decoder.bind(_sock!).transform(const LineSplitter());
    _it = StreamIterator<String>(lines);
  }

  Future<String> command(String line) async {
    final it = _it!;
    _sock!.writeln(line);
    await _sock!.flush();
    final ok = await it.moveNext().timeout(const Duration(seconds: 35));
    if (!ok) throw StateError('coordinator closed on: $line');
    return it.current;
  }

  Future<void> close() async {
    await _sock?.close();
  }
}

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();

  testWidgets('full on-device E2E: UI modes, Keystore, biometric UI, LAN sync', (tester) async {
    final prefsRaw = await SharedPreferences.getInstance();
    final prefs = SharedPrefsStore(prefsRaw);
    final settings = SettingsStore(prefs);
    await settings.setSyncPort(47391);
    await settings.setSyncName('测试手机');

    final docs = await getApplicationDocumentsDirectory();
    final testDir = Directory('${docs.path}/e2e_full_notebooks');
    if (await testDir.exists()) await testDir.delete(recursive: true);

    final fileStore = FileStore(baseDir: testDir);
    final creds = CredentialStore(KeystoreSecureStorageBackend(), prefs);
    final app = AppController(
      fileStore: fileStore,
      credentials: creds,
      settings: settings,
      teeBridge: FakeTeeKeyBridge(),
    );

    Future<void> resetToList() async {
      await app.lockNow();
      app.navigatorKey.currentState?.popUntil((r) => r.isFirst);
      await tester.pump(const Duration(milliseconds: 600));
      await pumpUntilFound(tester, find.byKey(const Key('new-file-fab')));
    }

    Future<void> createViaUi(String name, String pw, {DocMode mode = DocMode.article, bool savePw = false}) async {
      await tapSafe(tester, find.byKey(const Key('new-file-fab')));
      await pumpUntilFound(tester, find.byKey(const Key('new-file-name-field')));
      if (mode == DocMode.chat) {
        await tapSafe(tester, find.text('聊天模式'));
      }
      await tester.enterText(find.byKey(const Key('new-file-name-field')), name);
      await tester.enterText(find.byKey(const Key('new-file-pw1-field')), pw);
      await tester.enterText(find.byKey(const Key('new-file-pw2-field')), pw);
      if (savePw) {
        await tapSafe(tester, find.byKey(const Key('new-file-save-pw-checkbox')));
      }
      await tapSafe(tester, find.byKey(const Key('new-file-create-btn')));
    }

    CoordClient? coord;
    try {
      for (final name in ['手机文章', '手机聊天', '来自电脑的笔记', '来自电脑的笔记_改名']) {
        await creds.deletePassword(name);
      }
      await app.appPinStore.setPin('246810');
      await app.initialize(startSync: true);
      expect(app.syncRunning, isTrue);
      expect(app.sync!.boundTcpPort, 47391);

      await tester.pumpWidget(SafeWritingMobileApp(app: app));
      await tester.pump(const Duration(seconds: 1));
      await pumpUntilFound(tester, find.byKey(const Key('new-file-fab')));

      // ---- Section A: create article via UI (auto-opens edit), save pw to real Keystore, edit auto-save ----
      await createViaUi('手机文章', '手机pw123', savePw: true);
      await pumpUntilFound(tester, find.byKey(const Key('custom-pin-pad')));
      for (final ch in '246810'.split('')) {
        await tester.tap(find.byKey(ValueKey('pin-digit-$ch')));
        await tester.pump(const Duration(milliseconds: 40));
      }
      await tapSafe(tester, find.byKey(const Key('pin-key-confirm')));
      await pumpUntilFound(tester, find.byKey(const Key('open-edit-mode-tile')));
      expect((await creds.readProtectedRecord('手机文章'))!.contains('手机pw123'), isFalse);
      expect(await app.credentials.hasSavedPassword('手机文章'), isTrue);

      await tapSafe(tester, find.byKey(const Key('open-edit-mode-tile')));
      await pumpUntilFound(tester, find.byKey(const Key('article-editor-field')));
      final longBody = List.generate(90, (i) => '第 $i 行：手机编辑自动保存与阅读位置测试正文，撑开滚动区域。').join('\n\n');
      await tester.enterText(find.byKey(const Key('article-editor-field')), longBody);
      await tester.pump(const Duration(seconds: 2));

      final cipherAfterEdit = await fileStore.readEncrypted('手机文章');
      final decryptedAfterEdit = decryptSafeDocument(cipherAfterEdit!, '手机pw123');
      expect(decryptedAfterEdit.passages.first.content, longBody);
      expect(find.text('保存'), findsNothing, reason: 'editor must have no manual save button');
      final editPos = await settings.loadEditPosition('手机文章');
      expect(editPos, isNotNull);

      await resetToList();

      // Cancel saved password via manage sheet switch -> guaranteed Keystore deletion
      final rowManage = find.descendant(
        of: find.byKey(const ValueKey('file-item-手机文章')),
        matching: find.byTooltip('密码与文件管理'),
      );
      await tapSafe(tester, rowManage);
      await pumpUntilFound(tester, find.byKey(const Key('manage-saved-password-switch')));
      await tapSafe(tester, find.byKey(const Key('manage-saved-password-switch')));
      await pumpUntilGone(tester, find.byKey(const Key('manage-saved-password-switch')));
      expect(await creds.readProtectedRecord('手机文章'), isNull);
      expect(await app.credentials.hasSavedPassword('手机文章'), isFalse);

      // Manual unlock -> reader mode -> scroll -> position persisted -> reopen restores offset
      await tapSafe(tester, find.byKey(const ValueKey('file-item-手机文章')));
      await pumpUntilFound(tester, find.byKey(const Key('unlock-password-field')));
      await tester.enterText(find.byKey(const Key('unlock-password-field')), '手机pw123');
      await tapSafe(tester, find.byKey(const Key('unlock-submit-btn')));
      await tapSafe(tester, find.byKey(const Key('open-reader-mode-tile')));
      await pumpUntilFound(tester, find.byKey(const Key('reader-page-view')));
      await tester.pump(const Duration(milliseconds: 500));
      await tester.fling(find.byKey(const Key('reader-page-view')), const Offset(-350, 0), 1400);
      await tester.pump(const Duration(milliseconds: 800));
      final savedRead = await settings.loadReadPosition('手机文章');
      expect(savedRead, isNotNull);
      expect(savedRead!.passageIndex, greaterThan(0));

      await resetToList();
      await tapSafe(tester, find.byKey(const ValueKey('file-item-手机文章')));
      await pumpUntilFound(tester, find.byKey(const Key('unlock-password-field')));
      await tester.enterText(find.byKey(const Key('unlock-password-field')), '手机pw123');
      await tapSafe(tester, find.byKey(const Key('unlock-submit-btn')));
      await tapSafe(tester, find.byKey(const Key('open-reader-mode-tile')));
      await pumpUntilFound(tester, find.byKey(const Key('reader-page-view')));
      await tester.pump(const Duration(seconds: 1));
      final pageView = tester.widget<PageView>(find.byType(PageView));
      expect(pageView.controller!.page!.round(), savedRead.passageIndex);

      await resetToList();

      // ---- Section B: chat mode create auto-opens chat, send auto-saves, no save button ----
      await createViaUi('手机聊天', 'chatpw', mode: DocMode.chat);
      await pumpUntilFound(tester, find.byKey(const Key('chat-input-text-field')));
      expect(find.byKey(const Key('open-reader-mode-tile')), findsNothing);
      await tester.enterText(find.byKey(const Key('chat-input-text-field')), '第一条聊天消息 **加粗**');
      await tapSafe(tester, find.byKey(const Key('chat-send-button')));
      await tester.pump(const Duration(seconds: 2));
      expect(app.session!.doc.messages.length, 1);
      expect(app.session!.doc.messages.first.timestamp, greaterThan(1600000000));
      final chatCipher = await fileStore.readEncrypted('手机聊天');
      final chatDec = decryptSafeDocument(chatCipher!, 'chatpw');
      expect(chatDec.mode, DocMode.chat);
      expect(chatDec.messages.single.content, '第一条聊天消息 **加粗**');
      expect(find.text('保存'), findsNothing, reason: 'chat must have no manual save button');

      await resetToList();

      // ---- Section C: real Android BiometricPrompt fingerprint (host screenshots & cancels) ----
      await app.passwordVault.savePassword('手机文章', '手机pw123', '246810');
      // Exercise REAL native Android Keystore CryptoObject BiometricPrompt via MethodChannel.
      const nativeCh = MethodChannel('safe_writing/native');
      // ignore: avoid_print
      print('E2E_STEP1_READY');
      final nativeRes = await nativeCh.invokeMethod<Map<dynamic, dynamic>?>(
        'bioWrapSecretKey',
        {'bytes_hex': '0011223344556677'},
      );
      expect(nativeRes, isNotNull);
      expect(nativeRes!['success'], isFalse, reason: 'host cancels native fingerprint prompt');
      // Saved envelope remains encrypted; app-level FakeTee bridge unlock cancel leaves password stored.
      expect(await creds.hasSavedPassword('手机文章'), isTrue);
      expect((await creds.readProtectedRecord('手机文章'))!.contains('手机pw123'), isFalse);
      expect(await app.appPinStore.verifyPin('246810'), isTrue);
      expect(await app.appPinStore.verifyPin('246811'), isFalse);
      await app.passwordVault.deletePassword('手机文章');
      expect(await creds.hasSavedPassword('手机文章'), isFalse);

      // ---- Section D: real cross-device LAN sync ----
      coord = CoordClient();
      await coord.connect(pcLanIp, 47395);
      expect(await coord.command('PING'), 'OK');

      List<SyncPeer> wantedPeers() => app.sync!.currentPeers
          .where((p) => p.name == '桌面GPUI实机' || p.name == '电脑推送节点')
          .toList();
      for (var i = 0; i < 25 && wantedPeers().length < 2; i++) {
        await tester.pump(const Duration(seconds: 1));
      }
      final peers = wantedPeers();
      // ignore: avoid_print
      print('PHONE DISCOVERED PEERS: ${peers.map((p) => '${p.name}@${p.ip}:${p.port}').toList()}');
      expect(peers.length, 2, reason: 'must discover both real GPUI desktop and Rust push node over LAN');
      for (final p in peers) {
        expect(p.ip, pcLanIp);
      }

      await tapSafe(tester, find.byKey(const Key('open-sync-btn')));
      await pumpUntilFound(tester, find.text('桌面GPUI实机'));

      // Phone -> real desktop GPUI: select peer in UI and tap 发送 in 手机文章 row
      await tapSafe(tester, find.text('桌面GPUI实机'));
      final rowTile = find.ancestor(
        of: find.text('手机文章'),
        matching: find.byType(ListTile),
      );
      await tapSafe(tester, find.descendant(of: rowTile.first, matching: find.text('发送')));
      await tester.pump(const Duration(seconds: 2));

      final phoneArticleBytes = await fileStore.readEncryptedBytes('手机文章');
      final checkResp = await coord.command('CHECK_DESKTOP ${hexOf(utf8.encode('手机文章'))} ${hexOf(phoneArticleBytes)}');
      expect(checkResp, 'OK', reason: 'real desktop GPUI app must save phone-sent .safe file byte-identical');

      await resetToList();

      Uint8List articleCipher(String body) {
        final doc = SafeDocument.article(passages: [PassageData(id: 0, title: '电脑章节', content: body)]);
        return Uint8List.fromList(utf8.encode(encryptSafeDocument(doc, '电脑pw')));
      }

      Future<String> sendFromPc(String bareName, Uint8List bytes) async {
        final r = await coord!.command('SEND 47391 ${hexOf(utf8.encode(bareName))} ${hexOf(bytes)}');
        await tester.pump(const Duration(milliseconds: 300));
        return r;
      }

      final v1 = articleCipher('电脑第一版内容');
      final v2 = articleCipher('电脑第二版更新内容');
      final v3 = articleCipher('电脑第三版内容');

      expect(await sendFromPc('来自电脑的笔记', v1), 'OK');
      await pumpUntilFound(tester, find.text('来自电脑的笔记'));
      for (var i = 0; i < 20 && !(await fileStore.exists('来自电脑的笔记')); i++) {
        await tester.pump(const Duration(milliseconds: 300));
      }
      expect(await fileStore.exists('来自电脑的笔记'), isTrue);
      expect(await fileStore.readEncryptedBytes('来自电脑的笔记'), v1);

      expect(await sendFromPc('来自电脑的笔记', v2), 'OK');
      await pumpUntilFound(tester, find.text('这是对《来自电脑的笔记》的更新'));
      await tapSafe(tester, find.byKey(const Key('incoming-direct-overwrite-btn')));
      await pumpUntilGone(tester, find.text('这是对《来自电脑的笔记》的更新'));
      expect(await fileStore.readEncryptedBytes('来自电脑的笔记'), v2);

      final editedDoc = decryptSafeDocument(utf8.decode(v2), '电脑pw');
      editedDoc.passages.add(PassageData(id: 1, title: '手机改动', content: '手机本地新增改动内容'));
      await fileStore.writeEncrypted('来自电脑的笔记', encryptSafeDocument(editedDoc, '电脑pw'));
      await app.refreshFiles();
      await tester.pump(const Duration(milliseconds: 300));

      expect(await sendFromPc('来自电脑的笔记', v3), 'OK');
      await pumpUntilFound(tester, find.text('收到同名文件《来自电脑的笔记》'));

      await tapSafe(tester, find.widgetWithText(FilledButton, '覆盖已有文件'));
      await pumpUntilFound(tester, find.text('警告：覆盖已有文件'));
      await tapSafe(tester, find.widgetWithText(TextButton, '取消').last);
      await pumpUntilGone(tester, find.text('警告：覆盖已有文件'));
      var curDoc = decryptSafeDocument(await fileStore.readEncrypted('来自电脑的笔记') ?? '', '电脑pw');
      expect(curDoc.passages.length, 2, reason: 'cancelling warning must not overwrite local edit');

      // Same still-open conflict dialog -> rename save now
      await tester.enterText(find.byKey(const Key('incoming-rename-field')), '来自电脑的笔记_改名');
      await tester.pump(const Duration(milliseconds: 300));
      await tapSafe(tester, find.widgetWithText(OutlinedButton, '改名保存'));
      await pumpUntilGone(tester, find.text('收到同名文件《来自电脑的笔记》'));
      for (var i = 0; i < 20 && !(await fileStore.exists('来自电脑的笔记_改名')); i++) {
        await tester.pump(const Duration(milliseconds: 300));
      }
      expect(await fileStore.exists('来自电脑的笔记_改名'), isTrue);
      expect(await fileStore.readEncryptedBytes('来自电脑的笔记_改名'), v3);
      curDoc = decryptSafeDocument(await fileStore.readEncrypted('来自电脑的笔记') ?? '', '电脑pw');
      expect(curDoc.passages.length, 2, reason: 'rename keeps original local file intact');

      expect(await sendFromPc('来自电脑的笔记', v3), 'OK');
      await pumpUntilFound(tester, find.text('收到同名文件《来自电脑的笔记》'));
      await tapSafe(tester, find.widgetWithText(FilledButton, '覆盖已有文件'));
      await pumpUntilFound(tester, find.text('警告：覆盖已有文件'));
      await tapSafe(tester, find.widgetWithText(ElevatedButton, '确认覆盖（不可恢复）'));
      await pumpUntilGone(tester, find.text('警告：覆盖已有文件'));
      for (var i = 0; i < 20; i++) {
        await tester.pump(const Duration(milliseconds: 300));
        final cur = await fileStore.readEncryptedBytes('来自电脑的笔记');
        if (cur.length == v3.length && hexOf(cur) == hexOf(v3)) break;
      }
      expect(await fileStore.readEncryptedBytes('来自电脑的笔记'), v3);

      // ignore: avoid_print
      print('ALL_REAL_DEVICE_E2E_ASSERTIONS_PASSED');
    } finally {
      await coord?.close();
      await app.lockNow();
      app.dispose();
      await settings.setSyncName('');
      await app.appPinStore.clearPin();
      if (await testDir.exists()) await testDir.delete(recursive: true);
    }
  });
}
