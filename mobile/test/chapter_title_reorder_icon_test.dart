import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/material.dart'; // ignore: deprecated_member_use
import 'package:flutter_test/flutter_test.dart';
import 'package:safe_writing_mobile/app_controller.dart';
import 'package:safe_writing_mobile/core/credential_store.dart';
import 'package:safe_writing_mobile/core/document_codec.dart';
import 'package:safe_writing_mobile/core/file_store.dart';
import 'package:safe_writing_mobile/core/prefs_store.dart';
import 'package:safe_writing_mobile/core/protected_password_vault.dart';
import 'package:safe_writing_mobile/core/safe_crypto.dart';
import 'package:safe_writing_mobile/core/settings_store.dart';
import 'package:safe_writing_mobile/main.dart';
import 'package:safe_writing_mobile/screens/editor_screen.dart';
import 'package:safe_writing_mobile/session/vault_session.dart';

void main() {
  test('timestampPassageTitle matches desktop yyyy-MM-dd HH:mm:ss format', () {
    final d = DateTime(2027, 3, 5, 9, 8, 7);
    expect(timestampPassageTitle(d), '2027-03-05 09:08:07');
    expect(timestampPassageTitle(), matches(RegExp(r'^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}$')));
  });

  test('hasSavedPassword uses prefs index without touching slow Keystore backend reads', () async {
    final backend = _CountingStorage();
    final prefs = InMemoryPrefsStore();
    final creds = CredentialStore(backend, prefs);
    await creds.writeProtectedRecord('A', '{"v":2}');
    expect(await creds.hasSavedPassword('A'), isTrue);
    backend.readCalls = 0;
    for (var i = 0; i < 20; i++) {
      expect(await creds.hasSavedPassword('A'), isTrue);
    }
    expect(backend.readCalls, 0, reason: 'saved check must read cached prefs index only');
    await creds.deletePassword('A');
    expect(await creds.hasSavedPassword('A'), isFalse);
  });

  test('VaultSession.reorderPassages uses adjusted newIndex and persists list order', () async {
    final tmp = await Directory.systemTemp.createTemp('sw-reorder-unit-');
    addTearDown(() async {
      if (await tmp.exists()) await tmp.delete(recursive: true);
    });
    final store = FileStore(baseDir: tmp);
    final doc = SafeDocument.article(passages: [
      PassageData(id: 0, title: 'A', content: '1'),
      PassageData(id: 1, title: 'B', content: '2'),
      PassageData(id: 2, title: 'C', content: '3'),
    ]);
    final s = VaultSession(bareName: '排章', fileStore: store, password: 'pw', doc: doc);
    s.reorderPassages(0, 2);
    expect(s.doc.passages.map((p) => p.title).toList(), ['B', 'C', 'A']);
    await s.saveNow();
    final onDisk = decryptSafeDocument((await store.readEncrypted('排章'))!, 'pw');
    expect(onDisk.passages.map((p) => p.title).toList(), ['B', 'C', 'A']);
    s.dispose();
  });

  testWidgets('drawer drag handle reorders chapters and keeps current chapter open', (tester) async {
    final tmp = Directory.systemTemp.createTempSync('sw-reorder-widget-');
    addTearDown(() {
      if (tmp.existsSync()) tmp.deleteSync(recursive: true);
    });
    final store = FileStore(baseDir: tmp);
    final doc = SafeDocument.article(passages: [
      PassageData(id: 0, title: '第一章A', content: '内容A'),
      PassageData(id: 1, title: '第二章B', content: '内容B'),
      PassageData(id: 2, title: '第三章C', content: '内容C'),
    ]);
    final session = VaultSession(bareName: '拖动本', fileStore: store, password: 'pw', doc: doc);

    await tester.pumpWidget(MaterialApp(
      home: EditorScreen(session: session, settings: SettingsStore(InMemoryPrefsStore())),
    ));
    for (var i = 0; i < 30; i++) {
      await tester.pump(const Duration(milliseconds: 50));
    }
    await tester.tap(find.byKey(const Key('editor-open-drawer-btn')));
    for (var i = 0; i < 30; i++) {
      await tester.pump(const Duration(milliseconds: 50));
    }
    expect(find.byKey(const ValueKey('chapter-drag-handle-0')), findsOneWidget);

    final rlv = tester.widget<ReorderableListView>(find.byType(ReorderableListView));
    await tester.runAsync(() async {
      rlv.onReorderItem!(0, 1);
      await Future<void>.delayed(const Duration(milliseconds: 100));
    });
    for (var i = 0; i < 20; i++) {
      await tester.pump(const Duration(milliseconds: 30));
    }
    expect(session.doc.passages.first.title, '第二章B', reason: 'onReorderItem(0,1) moves first chapter after second');
    expect(session.doc.passages.length, 3);
    expect(session.doc.passages.map((p) => p.title).toList(), ['第二章B', '第一章A', '第三章C']);
    expect(session.isReadOnly, isFalse);

    await tester.runAsync(() => session.saveNow());
    final rawCipher = await tester.runAsync<String?>(() => store.readEncrypted('拖动本'));
    final disk = decryptSafeDocument(rawCipher ?? '', 'pw');
    expect(disk.passages.map((p) => p.title).toList(), session.doc.passages.map((p) => p.title).toList());
    session.dispose();
  });

  testWidgets('list icons match saved-password state uniformly and refresh after returning', (tester) async {
    final backend = InMemorySecureStorageBackend();
    final prefs = InMemoryPrefsStore();
    final creds = CredentialStore(backend, prefs);
    final store = _MemStore();
    final settings = SettingsStore(prefs);
    await settings.setSyncPort(0);
    final app = AppController(
      fileStore: store,
      credentials: creds,
      settings: settings,
      teeBridge: FakeTeeKeyBridge(),
      kdf: (pw, s, it, l) async => deriveKeyForSalt(pw, s, it, l),
    );
    await app.appPinStore.setPin('123456');
    final doc = SafeDocument.chat(messages: []);
    final cipher = encryptSafeDocument(doc, 'pw1');
    await store.writeEncrypted('已存A', cipher);
    await store.writeEncrypted('已存B', cipher);
    await store.writeEncrypted('未存C', cipher);
    await app.passwordVault.savePassword('已存A', 'pw1', '123456');
    await app.passwordVault.savePassword('已存B', 'pw1', '123456');
    await app.initialize(startSync: false);

    await app.initialize(startSync: false);
    await tester.pumpWidget(SafeWritingMobileApp(app: app));
    for (var i = 0; i < 30; i++) {
      await tester.pump(const Duration(milliseconds: 50));
    }

    for (final name in ['已存A', '已存B']) {
      final icon = find.descendant(
        of: find.byKey(ValueKey('file-item-$name')),
        matching: find.byIcon(Icons.lock_rounded),
      );
      expect(icon, findsOneWidget, reason: '$name saved password must show lock icon');
    }
    final unsavedIcon = find.descendant(
      of: find.byKey(const ValueKey('file-item-未存C')),
      matching: find.byIcon(Icons.description_outlined),
    );
    expect(unsavedIcon, findsOneWidget);
    await app.lockNow();
    app.dispose();
    await app.appPinStore.clearPin();
  });

  testWidgets('new file dialog fits above soft keyboard with full filename label visible', (tester) async {
    tester.view.physicalSize = const Size(1080, 2340);
    tester.view.devicePixelRatio = 3.0;
    tester.view.viewInsets = const FakeViewPadding(bottom: 880);
    addTearDown(tester.view.reset);

    final app = AppController(
      fileStore: _MemStore(),
      credentials: CredentialStore(InMemorySecureStorageBackend(), InMemoryPrefsStore()),
      settings: SettingsStore(InMemoryPrefsStore()),
      teeBridge: FakeTeeKeyBridge(),
      kdf: (pw, s, it, l) async => deriveKeyForSalt(pw, s, it, l),
    );
    await app.initialize(startSync: false);
    await tester.pumpWidget(SafeWritingMobileApp(app: app));
    for (var i = 0; i < 15; i++) {
      await tester.pump(const Duration(milliseconds: 50));
    }
    await tester.tap(find.byKey(const Key('new-file-fab')));
    for (var i = 0; i < 20; i++) {
      await tester.pump(const Duration(milliseconds: 50));
    }
    expect(tester.takeException(), isNull);

    final labelFinder = find.text('文件名');
    for (final modeLabel in ['文章模式', '聊天模式']) {
      final labelCx = tester.getCenter(find.text(modeLabel)).dx;
      final btnCx = tester.getCenter(find.ancestor(of: find.text(modeLabel), matching: find.byType(InkWell)).first).dx;
      expect((labelCx - btnCx).abs(), lessThan(1.0), reason: '$modeLabel text must be centered in its button');
    }
    expect(labelFinder, findsOneWidget);
    final labelRect = tester.getRect(labelFinder);
    final fieldRect = tester.getRect(find.byKey(const Key('new-file-name-field')));
    final pw2Rect = tester.getRect(find.byKey(const Key('new-file-pw2-field')));
    final screenH = 2340 / 3.0;
    final keyboardTop = screenH - (880 / 3.0);
    expect(labelRect.top, greaterThanOrEqualTo(fieldRect.top - 8));
    expect(labelRect.height, greaterThan(8));
    expect(pw2Rect.bottom, lessThanOrEqualTo(keyboardTop + 2),
        reason: 'confirm password field must not be cut in half by keyboard (${pw2Rect.bottom} vs $keyboardTop)');
    final cbRect = tester.getRect(find.byKey(const Key('new-file-save-pw-checkbox')));
    expect(cbRect.bottom, lessThanOrEqualTo(keyboardTop + 2),
        reason: 'save-password checkbox must also fit above keyboard');
    final scroller = tester.widget<SingleChildScrollView>(find.byKey(const Key('new-file-scroll')));
    final offset = scroller.controller?.offset ?? 0;
    expect(offset.abs(), lessThan(1.0), reason: 'form must fit without scrolling so label is never clipped');
    app.dispose();
  });
}

class _CountingStorage extends InMemorySecureStorageBackend {
  int readCalls = 0;
  @override
  Future<String?> read(String key) async {
    readCalls++;
    return super.read(key);
  }
}

class _MemStore extends FileStore {
  final Map<String, List<int>> data = {};
  @override
  Future<List<String>> listFiles() async => data.keys.toList()..sort();
  @override
  Future<void> writeEncrypted(String bareName, String content) async {
    data[bareName] = Uint8List.fromList(utf8.encode(content));
  }
  @override
  Future<String?> readEncrypted(String bareName) async {
    final b = data[bareName];
    return b == null ? null : utf8.decode(b);
  }
  @override
  Future<bool> exists(String bareName) async => data.containsKey(bareName);
}
