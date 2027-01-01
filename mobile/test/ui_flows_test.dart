import 'dart:convert';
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
import 'package:safe_writing_mobile/core/sync_engine.dart';
import 'package:safe_writing_mobile/main.dart';
import 'package:safe_writing_mobile/screens/chat_screen.dart';
import 'package:safe_writing_mobile/screens/editor_screen.dart';
import 'package:safe_writing_mobile/screens/reader_screen.dart';

/// Pure in-memory byte store so testWidgets runs entirely in FakeAsync microtasks
/// with zero real dart:io IO hangs.
class FakeFileStore extends FileStore {
  final Map<String, List<int>> bytes = {};

  @override
  Future<List<String>> listFiles() async => bytes.keys.toList()..sort();

  @override
  Future<bool> exists(String bareName) async => bytes.containsKey(validateBareFileName(bareName));

  @override
  Future<String?> readEncrypted(String bareName) async {
    final b = bytes[validateBareFileName(bareName)];
    return b == null ? null : utf8.decode(b);
  }

  @override
  Future<List<int>> readEncryptedBytes(String bareName) async =>
      bytes[validateBareFileName(bareName)] ?? <int>[];

  @override
  Future<String?> fileHash(String bareName) async {
    final b = bytes[validateBareFileName(bareName)];
    return b == null ? null : sha256Hex(b);
  }

  @override
  Future<void> writeEncrypted(String bareName, String content) async {
    bytes[validateBareFileName(bareName)] = Uint8List.fromList(utf8.encode(content));
  }

  @override
  Future<void> writeRawBytes(String bareName, List<int> raw) async {
    bytes[validateBareFileName(bareName)] = Uint8List.fromList(raw);
  }

  @override
  Future<void> deleteFile(String bareName) async {
    bytes.remove(validateBareFileName(bareName));
  }

  @override
  Future<String> uniqueAlternativeName(String bareName) async {
    final clean = validateBareFileName(bareName);
    if (!bytes.containsKey(clean)) return clean;
    var i = 1;
    while (bytes.containsKey('$clean ($i)')) {
      i++;
    }
    return '$clean ($i)';
  }
}

void main() {
  late InMemorySecureStorageBackend secureBackend;
  late CredentialStore credStore;
  late SettingsStore settingsStore;
  late FakeFileStore fileStore;
  late AppController app;

  setUp(() {
    secureBackend = InMemorySecureStorageBackend();
    final prefs = InMemoryPrefsStore();
    credStore = CredentialStore(secureBackend, prefs);
    settingsStore = SettingsStore(prefs);
    fileStore = FakeFileStore();
    app = AppController(
      fileStore: fileStore,
      credentials: credStore,
      settings: settingsStore,
      teeBridge: FakeTeeKeyBridge(),
    );
  });

  tearDown(() {
    app.dispose();
  });

  Future<void> pumpFrames(WidgetTester tester, {int count = 22, int ms = 50}) async {
    for (var i = 0; i < count; i++) {
      await tester.pump(Duration(milliseconds: ms));
    }
  }

  Future<void> pumpApp(WidgetTester tester) async {
    await tester.runAsync(() => app.initialize(startSync: false));
    await tester.pumpWidget(SafeWritingMobileApp(app: app));
    await pumpFrames(tester);
  }

  testWidgets('opens to file list; chat opens chat directly; cancel-save deletes stored password',
      (tester) async {
    final chatDoc = SafeDocument.chat(
      messages: [ChatMsgData(id: 1, timestamp: 1700000000, content: '**第一条 Markdown**')],
      nextId: 2,
    );
    await tester.runAsync(() => fileStore.writeEncrypted('聊天文件', encryptSafeDocument(chatDoc, 'pw123')));
    await pumpApp(tester);

    expect(find.byKey(const Key('file-list-view')), findsOneWidget);
    expect(find.text('聊天文件'), findsOneWidget);

    await tester.tap(find.text('聊天文件'));
    await pumpFrames(tester);
    expect(find.byKey(const Key('unlock-password-field')), findsOneWidget);

    await tester.enterText(find.byKey(const Key('unlock-password-field')), 'wrongpw');
    await tester.tap(find.byKey(const Key('unlock-submit-btn')));
    await pumpFrames(tester);
    expect(find.textContaining('密码错误'), findsOneWidget);
    expect(await credStore.hasSavedPassword('聊天文件'), isFalse);

    final guardErr = await tester.runAsync(() => app.saveOrClearPasswordPreference('聊天文件', 'pw123', savePassword: true));
    expect(guardErr, contains('应用 PIN'));
    expect(await tester.runAsync(() => credStore.hasSavedPassword('聊天文件')), isFalse);

    // Set App PIN then save via UI checkbox.
    await tester.runAsync(() => app.appPinStore.setPin('246810'));
    await tester.tap(find.byKey(const Key('save-password-checkbox')));
    await tester.pump();
    await tester.enterText(find.byKey(const Key('unlock-password-field')), 'pw123');
    await tester.tap(find.byKey(const Key('unlock-submit-btn')));
    await pumpFrames(tester);
    // Confirm App PIN dialog appears for sealing envelope.
    await pumpFrames(tester);
    expect(find.byKey(const Key('app-pin-input-field')), findsOneWidget);
    await tester.enterText(find.byKey(const Key('app-pin-input-field')), '246810');
    await tester.tap(find.byKey(const Key('app-pin-submit-btn')));
    await pumpFrames(tester, count: 30, ms: 60);

    expect(await credStore.hasSavedPassword('聊天文件'), isTrue);
    expect(secureBackend.store.values.join('\n').contains('pw123'), isFalse);
    expect(find.byType(ChatScreen), findsOneWidget);
    expect(find.byKey(const Key('open-reader-mode-tile')), findsNothing);
    expect(find.byKey(const Key('open-edit-mode-tile')), findsNothing);

    await tester.binding.handlePopRoute();
    await pumpFrames(tester);
    expect(find.byType(ChatScreen), findsNothing);
    expect(await credStore.hasSavedPassword('聊天文件'), isTrue);

    final moreBtn = find.descendant(
      of: find.byKey(const ValueKey('file-item-聊天文件')),
      matching: find.byType(IconButton),
    );
    await tester.tap(moreBtn);
    await pumpFrames(tester);
    await tester.tap(find.byKey(const Key('manage-saved-password-switch')));
    await pumpFrames(tester);
    expect(await tester.runAsync(() => credStore.readProtectedRecord('聊天文件')), isNull);
    expect(secureBackend.store.keys.where((k) => k.startsWith('sw_pw_')), isEmpty);
    await tester.runAsync(() => app.appPinStore.clearPin());
    expect(secureBackend.store, isEmpty);
  });

  testWidgets('article open mode choice: reader remembers position, edit remembers chapter & auto-saves',
      (tester) async {
    final longText = List.generate(60, (i) => '第 $i 行正文内容 **粗体** 段落文字').join('\n\n');
    final artDoc = SafeDocument(
      mode: DocMode.article,
      nextId: 3,
      passages: [
        PassageData(id: 0, title: '第一章', content: longText),
        PassageData(id: 1, title: '第二章', content: '第二章正文起点\n第二行字\n第三行'),
      ],
    );
    await tester.runAsync(() => fileStore.writeEncrypted('小说', encryptSafeDocument(artDoc, 'pwbook')));
    await pumpApp(tester);

    await tester.tap(find.text('小说'));
    await pumpFrames(tester);
    await tester.enterText(find.byKey(const Key('unlock-password-field')), 'pwbook');
    await tester.tap(find.byKey(const Key('unlock-submit-btn')));
    await pumpFrames(tester);

    expect(find.byKey(const Key('open-reader-mode-tile')), findsOneWidget);
    expect(find.byKey(const Key('open-edit-mode-tile')), findsOneWidget);
    await tester.tap(find.byKey(const Key('open-reader-mode-tile')));
    await pumpFrames(tester);
    expect(find.byType(ReaderScreen), findsOneWidget);
    expect(find.byKey(const Key('reader-page-view')), findsOneWidget);

    // Vertical swipe must not scroll; horizontal swipe turns page forward.
    await tester.drag(find.byKey(const Key('reader-page-view')), const Offset(0, -300));
    await pumpFrames(tester, count: 30, ms: 60);
    final posAfterVertical = await tester.runAsync(() => settingsStore.loadReadPosition('小说'));
    final vIdx = posAfterVertical?.passageIndex ?? 0;

    await tester.fling(find.byKey(const Key('reader-page-view')), const Offset(-350, 0), 1400);
    await pumpFrames(tester, count: 30, ms: 60);
    final pos = await tester.runAsync(() => settingsStore.loadReadPosition('小说'));
    expect(pos, isNotNull);
    expect(pos!.passageIndex, greaterThan(vIdx), reason: 'horizontal swipe must flip to next page');
    final savedPage = pos.passageIndex;

    await tester.binding.handlePopRoute();
    await pumpFrames(tester);
    // Reopen reader -> restores saved page index.
    await tester.tap(find.text('小说'));
    await pumpFrames(tester);
    await tester.enterText(find.byKey(const Key('unlock-password-field')), 'pwbook');
    await tester.tap(find.byKey(const Key('unlock-submit-btn')));
    await pumpFrames(tester);
    await tester.tap(find.byKey(const Key('open-reader-mode-tile')));
    await pumpFrames(tester);
    final pv = tester.widget<PageView>(find.byType(PageView));
    expect(pv.controller!.page!.round(), savedPage);
    await tester.binding.handlePopRoute();
    await pumpFrames(tester);
    await tester.tap(find.text('小说'));
    await pumpFrames(tester);
    await tester.enterText(find.byKey(const Key('unlock-password-field')), 'pwbook');
    await tester.tap(find.byKey(const Key('unlock-submit-btn')));
    await pumpFrames(tester);
    await tester.tap(find.byKey(const Key('open-edit-mode-tile')));
    await pumpFrames(tester);
    expect(find.byType(EditorScreen), findsOneWidget);
    expect(find.text('保存'), findsNothing, reason: 'edit mode must not have manual Save button');

    final field = find.byKey(const Key('article-editor-field'));
    await tester.enterText(field, '手机上自动保存的章节正文内容\n光标后面');
    await tester.pump(const Duration(seconds: 1)); // fire 600ms debounce in fake clock
    await pumpFrames(tester);
    final diskDoc = decryptSafeDocument((await fileStore.readEncrypted('小说'))!, 'pwbook');
    expect(diskDoc.passages[0].content, contains('手机上自动保存的章节正文内容'));
  });

  testWidgets('editor remembers last edited passage and cursor on next open', (tester) async {
    final artDoc = SafeDocument(
      mode: DocMode.article,
      nextId: 3,
      passages: [
        PassageData(id: 0, title: '第一章', content: '第一章内容第一行\n第一章第二行'),
        PassageData(id: 1, title: '第二章', content: '第二章第一行\n第二章第二行可定位'),
      ],
    );
    await tester.runAsync(() => fileStore.writeEncrypted('章节记忆本', encryptSafeDocument(artDoc, 'pw')));
    await tester.runAsync(() => app.unlockManually('章节记忆本', 'pw', savePassword: false));

    // 1. Open on chapter 1, change cursor -> position saved to settings.
    await tester.pumpWidget(MaterialApp(
      home: EditorScreen(session: app.session!, settings: settingsStore),
    ));
    await pumpFrames(tester);
    final fieldFinder = find.byKey(const Key('article-editor-field'));
    final ctrl = tester.widget<TextField>(fieldFinder).controller!;
    ctrl.selection = const TextSelection.collapsed(offset: 4);
    await tester.pump(const Duration(milliseconds: 500));
    final savedPos = await tester.runAsync(() => settingsStore.loadEditPosition('章节记忆本'));
    expect(savedPos, isNotNull);
    expect(savedPos!.passageIndex, 0);
    expect(savedPos.selectionStart, 4);

    // 2. Leave editor (dispose saves final cursor), then simulate last session ended on chapter 2 cursor 7.
    await tester.pumpWidget(const SizedBox());
    await pumpFrames(tester);
    await tester.runAsync(() => settingsStore.saveEditPosition(
          '章节记忆本',
          EditPosition(passageIndex: 1, selectionStart: 7, selectionEnd: 7),
        ));
    await tester.runAsync(() => app.lockNow());
    await pumpFrames(tester);
    await tester.runAsync(() => app.unlockManually('章节记忆本', 'pw', savePassword: false));
    await tester.pumpWidget(MaterialApp(
      home: EditorScreen(session: app.session!, settings: settingsStore),
    ));
    await pumpFrames(tester);

    final tf2 = tester.widget<TextField>(fieldFinder);
    expect(tf2.controller!.text, contains('第二章第一行'));
    expect(tf2.controller!.selection.start, 7);
  });

  testWidgets('screen-off lifecycle locks, wipes memory, pops to list, persists snapshot', (tester) async {
    final chatDoc = SafeDocument.chat(messages: [
      ChatMsgData(id: 5, timestamp: 1700000100, content: '息屏前的秘密消息'),
    ], nextId: 6);
    await tester.runAsync(() => fileStore.writeEncrypted('锁测试聊天', encryptSafeDocument(chatDoc, 'pw-lock')));
    await pumpApp(tester);

    await tester.runAsync(() => app.unlockManually('锁测试聊天', 'pw-lock', savePassword: false));
    await tester.pump();
    app.navigatorKey.currentState!.push(
      MaterialPageRoute(builder: (_) => ChatScreen(session: app.session!)),
    );
    await pumpFrames(tester);
    expect(find.byType(ChatScreen), findsOneWidget);

    final oldSession = app.session!;
    await tester.runAsync(() => oldSession.addChatMessage('锁定快照也应包含这条'));
    await tester.runAsync(() => app.handleLifecycleState(AppLifecycleState.paused));
    await pumpFrames(tester);

    expect(app.session, isNull);
    expect(find.byType(ChatScreen), findsNothing);
    expect(oldSession.doc.messages, isEmpty, reason: 'plaintext wiped from memory on lock');
    final rawEnc = await tester.runAsync<String>(() async => (await fileStore.readEncrypted('锁测试聊天')) ?? '');
    final onDisk = decryptSafeDocument(rawEnc ?? '', 'pw-lock');
    expect(onDisk.messages.length, 2);
    expect(onDisk.messages.last.content, '锁定快照也应包含这条');
  });
  testWidgets('incoming clean update one-click overwrite & conflict warning flow', (tester) async {
    await tester.runAsync(() => fileStore.writeEncrypted('已存在', 'local-encrypted-content'));
    await pumpApp(tester);

    await tester.runAsync(() async {
      Future<void> settleUi() async {
        for (var i = 0; i < 8; i++) {
          await Future<void>.delayed(const Duration(milliseconds: 60));
          await tester.pump(const Duration(milliseconds: 60));
        }
      }

      final localBytes = (await fileStore.readEncryptedBytes('已存在'));
      final localHash = sha256Hex(localBytes);
      final cleanBytes = 'incoming-clean-update-cipher'.codeUnits;
      await app.handleIncomingNow(IncomingTransfer(
        id: 1,
        bareName: '已存在',
        bytes: Uint8List.fromList(cleanBytes),
        fileHash: sha256Hex(cleanBytes),
        lastSentHash: localHash,
        peerName: '电脑桌面',
        fromIp: '127.0.0.1',
      ));
      await settleUi();
      expect(find.text('这是对《已存在》的更新'), findsOneWidget);
      await tester.tap(find.byKey(const Key('incoming-direct-overwrite-btn')));
      await settleUi();
      expect(find.text('这是对《已存在》的更新'), findsNothing);
      expect(
        String.fromCharCodes((await fileStore.readEncryptedBytes('已存在'))),
        String.fromCharCodes(cleanBytes),
      );

      final conflictBytes = 'conflict-remote-cipher'.codeUnits;
      await app.handleIncomingNow(IncomingTransfer(
        id: 3,
        bareName: '已存在',
        bytes: Uint8List.fromList(conflictBytes),
        fileHash: sha256Hex(conflictBytes),
        lastSentHash: sha256Hex('different-history'.codeUnits),
        peerName: '电脑桌面',
        fromIp: '127.0.0.1',
      ));
      await settleUi();
      expect(find.text('收到同名文件《已存在》'), findsOneWidget);

      await tester.tap(find.text('覆盖已有文件'));
      await settleUi();
      expect(find.text('警告：覆盖已有文件'), findsOneWidget);
      await tester.tap(find.text('取消').last);
      await settleUi();
      expect(
        String.fromCharCodes((await fileStore.readEncryptedBytes('已存在'))),
        String.fromCharCodes(cleanBytes),
      );

      await tester.tap(find.text('覆盖已有文件'));
      await settleUi();
      await tester.tap(find.text('确认覆盖（不可恢复）'));
      await settleUi();
      expect(
        String.fromCharCodes((await fileStore.readEncryptedBytes('已存在'))),
        String.fromCharCodes(conflictBytes),
      );
    });
  });
  testWidgets('editor has left slide-out chapter drawer instead of top dropdown', (tester) async {
    final doc = SafeDocument.article(passages: [
      PassageData(id: 0, title: '章一', content: '第一章正文'),
      PassageData(id: 1, title: '章二', content: '第二章正文'),
    ]);
    await tester.runAsync(() => fileStore.writeEncrypted('抽屉本', encryptSafeDocument(doc, 'pw')));
    await tester.runAsync(() => app.unlockManually('抽屉本', 'pw', savePassword: false));
    await tester.pumpWidget(MaterialApp(
      home: EditorScreen(session: app.session!, settings: settingsStore),
    ));
    await pumpFrames(tester);
    expect(find.byType(DropdownButton), findsNothing);
    expect(find.byKey(const Key('article-editor-field')), findsOneWidget);

    await tester.tap(find.byKey(const Key('editor-open-drawer-btn')));
    await pumpFrames(tester);
    expect(find.byKey(const Key('editor-chapter-drawer')), findsOneWidget);
    expect(find.byKey(const ValueKey('chapter-drawer-item-1')), findsOneWidget);
    await tester.runAsync(() async {
      await tester.tap(find.byKey(const ValueKey('chapter-drawer-item-1')));
      for (var i = 0; i < 12; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 40));
        await tester.pump(const Duration(milliseconds: 40));
      }
    });
    await pumpFrames(tester);
    final ctrl = tester.widget<TextField>(find.byKey(const Key('article-editor-field'))).controller!;
    expect(ctrl.text, '第二章正文');
    expect(find.byKey(const Key('editor-chapter-drawer')), findsNothing);
    final ep = await tester.runAsync(() => settingsStore.loadEditPosition('抽屉本'));
    expect(ep!.passageIndex, 1);
  });

  testWidgets('App PIN settings UI setup and fingerprint->App PIN two-step unlock with wrong-PIN retry',
      (tester) async {
    final doc = SafeDocument.article(
      passages: [PassageData(id: 0, title: '正文', content: '独立 PIN 测试内容')],
    );
    await tester.runAsync(() =>
        fileStore.writeEncrypted('独立PIN本', encryptSafeDocument(doc, 'pw-seed')));
    await pumpApp(tester);

    // 1. Set App PIN through real settings sheet UI.
    await tester.tap(find.byKey(const Key('open-app-pin-settings-btn')));
    await pumpFrames(tester);
    expect(find.byKey(const Key('app-pin-status-text')), findsOneWidget);
    await tester.tap(find.byKey(const Key('setup-app-pin-btn')));
    await pumpFrames(tester);
    await tester.enterText(find.byKey(const Key('new-app-pin-field')), '246810');
    await tester.enterText(find.byKey(const Key('confirm-app-pin-field')), '246810');
    await tester.tap(find.byKey(const Key('new-app-pin-submit-btn')));
    await pumpFrames(tester);
    expect(find.text('状态：已设置应用 PIN'), findsOneWidget);
    expect(secureBackend.store.values.join('\n').contains('246810'), isFalse);
    await tester.binding.handlePopRoute();
    await pumpFrames(tester);

    // 2. Save file password now that App PIN exists (real confirm-PIN dialog runs), then lock session.
    final saveFuture = app.unlockManually('独立PIN本', 'pw-seed', savePassword: true);
    for (var i = 0; i < 30 && find.byKey(const Key('app-pin-input-field')).evaluate().isEmpty; i++) {
      await pumpFrames(tester, count: 2, ms: 60);
    }
    await tester.enterText(find.byKey(const Key('app-pin-input-field')), '246810');
    await tester.tap(find.byKey(const Key('app-pin-submit-btn')));
    await pumpFrames(tester, count: 30, ms: 60);
    await tester.runAsync(() => saveFuture);
    await pumpFrames(tester);
    expect(await credStore.hasSavedPassword('独立PIN本'), isTrue);
    await tester.runAsync(() => app.lockNow());
    await pumpFrames(tester);
    await tester.pumpWidget(SafeWritingMobileApp(app: app));
    await pumpFrames(tester);

    // 3. Tap saved-password file -> Fake fingerprint true -> real App PIN dialog step 2.
    await tester.tap(find.byKey(const ValueKey('file-item-独立PIN本')));
    await pumpFrames(tester);
    expect(find.byKey(const Key('app-pin-input-field')), findsOneWidget);
    expect(find.textContaining('第 2 步 / 共 2 步'), findsOneWidget);
    expect(app.isUnlocked, isFalse);

    // Wrong PIN -> error shown inside same dialog, stays locked, never unlocks.
    await tester.enterText(find.byKey(const Key('app-pin-input-field')), '111111');
    await tester.tap(find.byKey(const Key('app-pin-submit-btn')));
    await pumpFrames(tester, count: 30, ms: 60);
    expect(find.text('应用 PIN 不正确，请重新输入'), findsOneWidget);
    expect(app.isUnlocked, isFalse);

    // Correct App PIN -> decrypts and opens mode chooser.
    await tester.enterText(find.byKey(const Key('app-pin-input-field')), '246810');
    await tester.tap(find.byKey(const Key('app-pin-submit-btn')));
    await pumpFrames(tester, count: 40, ms: 60);
    expect(find.byKey(const Key('app-pin-input-field')), findsNothing);
    expect(app.isUnlocked, isTrue);
    expect(find.text('打开方式'), findsOneWidget);

    await app.lockNow();
    await pumpFrames(tester);
    // 4. Change PIN requires old PIN verification.
    expect(await tester.runAsync(() => app.appPinStore.verifyPin('765432')), isFalse);
    expect(await tester.runAsync(() => app.appPinStore.verifyPin('246810')), isTrue);
    await tester.runAsync(() => app.appPinStore.clearPin());
    await tester.runAsync(() => credStore.deletePassword('独立PIN本'));
  });
  testWidgets('reader clears password, forbids save, preserves file hash, no mode switch buttons', (tester) async {
    final doc = SafeDocument.article(passages: [
      PassageData(id: 0, title: '阅读章', content: List.filled(30, '沉浸式阅读测试正文内容。').join()),
    ]);
    await tester.runAsync(() => fileStore.writeEncrypted('阅读保护本', encryptSafeDocument(doc, 'readpw')));
    final origHash = await tester.runAsync(() => fileStore.fileHash('阅读保护本'));
    await tester.runAsync(() => app.unlockManually('阅读保护本', 'readpw', savePassword: false));

    // Reader entry via controller/read-only session clears password and forbids writes.
    app.enterReaderMode();
    expect(app.session!.isReadOnly, isTrue);
    expect(() => app.session!.updatePassageContent(0, '尝试修改'), throwsStateError);
    await tester.runAsync(() => app.session!.saveNow());

    await tester.pumpWidget(MaterialApp(
      home: ReaderScreen(session: app.session!, settings: settingsStore),
    ));
    await pumpFrames(tester);
    expect(find.byKey(const Key('reader-switch-to-edit-btn')), findsNothing);

    // Lock on screen-off while reading -> must NOT re-encrypt or rewrite file.
    await tester.runAsync(() => app.lockNow());
    await pumpFrames(tester);
    final afterHash = await tester.runAsync(() => fileStore.fileHash('阅读保护本'));
    expect(afterHash, origHash, reason: 'reading session must never rewrite .safe file');

    // Editor also has no switch-to-reader button.
    await tester.runAsync(() => app.unlockManually('阅读保护本', 'readpw', savePassword: false));
    await tester.pumpWidget(MaterialApp(
      home: EditorScreen(session: app.session!, settings: settingsStore),
    ));
    await pumpFrames(tester);
    expect(find.widgetWithIcon(IconButton, Icons.menu_book_outlined), findsNothing);
    await tester.runAsync(() => app.lockNow());
  });
}
