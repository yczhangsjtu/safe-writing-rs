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
import 'package:safe_writing_mobile/core/sync_engine.dart';
import 'package:safe_writing_mobile/main.dart';
import 'package:safe_writing_mobile/screens/chat_screen.dart';
import 'package:safe_writing_mobile/screens/editor_screen.dart';
import 'package:safe_writing_mobile/screens/reader_screen.dart';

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

Future<void> tapPinDigits(WidgetTester tester, String pin, {bool confirm = true}) async {
  for (final ch in pin.split('')) {
    await tester.tap(find.byKey(ValueKey('pin-digit-$ch')));
    await tester.pump(const Duration(milliseconds: 30));
  }
  if (confirm) {
    await tester.tap(find.byKey(const Key('pin-key-confirm')));
    await tester.pump(const Duration(milliseconds: 50));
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
      kdf: (pw, s, it, l) async => deriveKeyForSalt(pw, s, it, l),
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

  testWidgets('opens to file list; chat opens chat directly; cancel-save deletes stored password', (tester) async {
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

    final guardErr = await tester.runAsync(() =>
        app.saveOrClearPasswordPreference('聊天文件', 'pw123', savePassword: true));
    expect(guardErr, contains('应用 PIN'));
    expect(await tester.runAsync(() => credStore.hasSavedPassword('聊天文件')), isFalse);

    await tester.runAsync(() => app.appPinStore.setPin('246810'));
    await tester.tap(find.byKey(const Key('save-password-checkbox')));
    await tester.pump();
    await tester.enterText(find.byKey(const Key('unlock-password-field')), 'pw123');
    await tester.tap(find.byKey(const Key('unlock-submit-btn')));
    await pumpFrames(tester);

    expect(find.byKey(const Key('custom-pin-pad')), findsOneWidget);
    expect(find.descendant(of: find.byKey(const Key('custom-pin-dialog')), matching: find.byType(TextField)), findsNothing);
    await tapPinDigits(tester, '246810');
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

  testWidgets('article open mode choice: reader pages and remembers page, edit auto-saves', (tester) async {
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

    await tester.drag(find.byKey(const Key('reader-page-view')), const Offset(0, -300));
    await pumpFrames(tester, count: 30, ms: 60);
    final posAfterVertical = await tester.runAsync(() => settingsStore.loadReadPosition('小说'));
    final vIdx = posAfterVertical?.passageIndex ?? 0;

    await tester.fling(find.byKey(const Key('reader-page-view')), const Offset(-350, 0), 1400);
    await pumpFrames(tester, count: 30, ms: 60);
    final pos = await tester.runAsync(() => settingsStore.loadReadPosition('小说'));
    expect(pos, isNotNull);
    expect(pos!.passageIndex, greaterThan(vIdx));
    final savedPage = pos.passageIndex;

    await tester.binding.handlePopRoute();
    await pumpFrames(tester);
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
    expect(find.text('保存'), findsNothing);

    final field = find.byKey(const Key('article-editor-field'));
    await tester.enterText(field, '手机上自动保存的章节正文内容\n光标后面');
    await tester.pump(const Duration(seconds: 1));
    await pumpFrames(tester);
    final diskDoc = decryptSafeDocument((await fileStore.readEncrypted('小说'))!, 'pwbook');
    expect(diskDoc.passages[0].content, contains('手机上自动保存的章节正文内容'));
  });

  testWidgets('editor remembers last edited passage and cursor on next open', (tester) async {
    final artDoc = SafeDocument.article(passages: [
      PassageData(id: 0, title: '第一章', content: '第一章内容第一行\n第一章第二行'),
      PassageData(id: 1, title: '第二章', content: '第二章第一行\n第二章第二行可定位'),
    ]);
    await tester.runAsync(() => fileStore.writeEncrypted('章节记忆本', encryptSafeDocument(artDoc, 'pw')));
    await tester.runAsync(() => app.unlockManually('章节记忆本', 'pw', savePassword: false));

    await tester.pumpWidget(MaterialApp(
      key: const ValueKey('ed1'),
      home: EditorScreen(key: const ValueKey('edw1'), session: app.session!, settings: settingsStore),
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
      key: const ValueKey('ed2'),
      home: EditorScreen(key: const ValueKey('edw2'), session: app.session!, settings: settingsStore),
    ));
    await pumpFrames(tester);
    final ctrl2 = tester.widget<TextField>(find.byKey(const Key('article-editor-field'))).controller!;
    expect(ctrl2.text, '第二章第一行\n第二章第二行可定位');
    expect(ctrl2.selection.start, 7);
    await tester.runAsync(() => app.lockNow());
  });

  testWidgets('screen-off lifecycle locks, wipes memory, pops to list, persists snapshot', (tester) async {
    final doc = SafeDocument.article(passages: [PassageData(id: 0, title: '一', content: '初始内容')]);
    await tester.runAsync(() => fileStore.writeEncrypted('锁屏本', encryptSafeDocument(doc, 'pw')));
    await tester.runAsync(() => app.unlockManually('锁屏本', 'pw', savePassword: false));
    await tester.pumpWidget(SafeWritingMobileApp(app: app));
    await pumpFrames(tester);
    app.session!.updatePassageContent(0, '锁屏前尚未防抖落盘的改动');
    await tester.runAsync(() => app.handleLifecycleState(AppLifecycleState.paused));
    await pumpFrames(tester);
    expect(app.isUnlocked, isFalse);
    expect(app.session, isNull);
    expect(find.byKey(const Key('file-list-view')), findsOneWidget);
    final onDisk = decryptSafeDocument((await fileStore.readEncrypted('锁屏本'))!, 'pw');
    expect(onDisk.passages.first.content, '锁屏前尚未防抖落盘的改动');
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
      expect(await fileStore.readEncryptedBytes('已存在'), cleanBytes);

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
      expect(await fileStore.readEncryptedBytes('已存在'), cleanBytes);

      await tester.tap(find.text('覆盖已有文件'));
      await settleUi();
      await tester.tap(find.text('确认覆盖（不可恢复）'));
      await settleUi();
      expect(await fileStore.readEncryptedBytes('已存在'), conflictBytes);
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
    await tester.runAsync(() => app.lockNow());
  });

  testWidgets('Custom shuffled PIN pad has no TextField/IME/no digit count leak and two-pass setup', (tester) async {
    final doc = SafeDocument.article(
      passages: [PassageData(id: 0, title: '正文', content: '独立 PIN 测试内容')],
    );
    await tester.runAsync(() => fileStore.writeEncrypted('独立PIN本', encryptSafeDocument(doc, 'pw-seed')));
    await pumpApp(tester);

    await tester.tap(find.byKey(const Key('open-app-pin-settings-btn')));
    await pumpFrames(tester);
    await tester.tap(find.byKey(const Key('setup-app-pin-btn')));
    await pumpFrames(tester);
    expect(find.byKey(const Key('custom-pin-pad')), findsOneWidget);
    expect(find.descendant(of: find.byKey(const Key('custom-pin-dialog')), matching: find.byType(TextField)), findsNothing);
    expect(tester.view.viewInsets.bottom, 0);
    for (var d = 0; d < 10; d++) {
      expect(find.byKey(ValueKey('pin-digit-$d')), findsOneWidget);
    }

    await tapPinDigits(tester, '24', confirm: false);
    final textsAt2 = tester.widgetList<Text>(find.byType(Text)).map((t) => t.data ?? '').toList()..sort();
    await tapPinDigits(tester, '6810', confirm: false);
    final textsAt6 = tester.widgetList<Text>(find.byType(Text)).map((t) => t.data ?? '').toList()..sort();
    expect(textsAt6, textsAt2);
    expect(find.textContaining('●'), findsNothing);

    await tapPinDigits(tester, '0', confirm: true);
    await pumpFrames(tester);
    expect(find.text('再次输入新 PIN 确认'), findsOneWidget);
    await tapPinDigits(tester, '246811');
    await pumpFrames(tester);
    expect(find.byKey(const Key('pin-pad-error')), findsOneWidget);
    expect(find.text('输入新 PIN（4–12 位数字）'), findsOneWidget);

    await tapPinDigits(tester, '246810');
    await pumpFrames(tester);
    await tapPinDigits(tester, '246810');
    await pumpFrames(tester);
    expect(find.text('状态：已设置应用 PIN'), findsOneWidget);
    expect(secureBackend.store.values.join('\n').contains('246810'), isFalse);
    await tester.binding.handlePopRoute();
    await pumpFrames(tester);

    final saveFuture = app.unlockManually('独立PIN本', 'pw-seed', savePassword: true);
    for (var i = 0; i < 30 && find.byKey(const Key('custom-pin-pad')).evaluate().isEmpty; i++) {
      await pumpFrames(tester, count: 2, ms: 60);
    }
    await tapPinDigits(tester, '246810');
    await pumpFrames(tester, count: 30, ms: 60);
    await tester.runAsync(() => saveFuture);
    await pumpFrames(tester);
    expect(await credStore.hasSavedPassword('独立PIN本'), isTrue);

    await tester.runAsync(() => app.lockNow());
    await pumpFrames(tester);
    await tester.pumpWidget(SafeWritingMobileApp(app: app));
    await pumpFrames(tester);

    await tester.tap(find.byKey(const ValueKey('file-item-独立PIN本')));
    await pumpFrames(tester);
    expect(find.byKey(const Key('custom-pin-pad')), findsOneWidget);
    expect(find.textContaining('第 2 步 / 共 2 步'), findsOneWidget);

    await tapPinDigits(tester, '111111');
    await pumpFrames(tester, count: 30, ms: 60);
    expect(find.text('应用 PIN 不正确，请重新输入'), findsOneWidget);
    expect(app.isUnlocked, isFalse);

    await tapPinDigits(tester, '246810');
    await pumpFrames(tester, count: 40, ms: 60);
    expect(find.byKey(const Key('custom-pin-pad')), findsNothing);
    expect(app.isUnlocked, isTrue);
    expect(find.text('打开方式'), findsOneWidget);

    await app.lockNow();
    await pumpFrames(tester);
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

    app.enterReaderMode();
    expect(app.session!.isReadOnly, isTrue);
    expect(() => app.session!.updatePassageContent(0, '尝试修改'), throwsStateError);
    await tester.runAsync(() => app.session!.saveNow());

    await tester.pumpWidget(MaterialApp(
      home: ReaderScreen(session: app.session!, settings: settingsStore),
    ));
    await pumpFrames(tester);
    expect(find.byKey(const Key('reader-switch-to-edit-btn')), findsNothing);

    await tester.runAsync(() => app.lockNow());
    await pumpFrames(tester);
    final afterHash = await tester.runAsync(() => fileStore.fileHash('阅读保护本'));
    expect(afterHash, origHash);

    await tester.runAsync(() => app.unlockManually('阅读保护本', 'readpw', savePassword: false));
    await tester.pumpWidget(MaterialApp(
      home: EditorScreen(session: app.session!, settings: settingsStore),
    ));
    await pumpFrames(tester);
    expect(find.widgetWithIcon(IconButton, Icons.menu_book_outlined), findsNothing);
    await tester.runAsync(() => app.lockNow());
  });

  testWidgets('rename chapter via drawer confirm button, Enter action, and cancel without errors', (tester) async {
    Future<void> settleReal() => tester.runAsync(() async {
      for (var i = 0; i < 15; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 40));
        await tester.pump(const Duration(milliseconds: 40));
      }
    });
    final doc = SafeDocument.article(passages: [
      PassageData(id: 0, title: '旧第一章', content: '正文一'),
      PassageData(id: 1, title: '旧第二章', content: '正文二'),
    ]);
    await tester.runAsync(() => fileStore.writeEncrypted('改名本', encryptSafeDocument(doc, 'pw')));
    await tester.runAsync(() => app.unlockManually('改名本', 'pw', savePassword: false));
    await tester.pumpWidget(MaterialApp(
      home: EditorScreen(session: app.session!, settings: settingsStore),
    ));
    await pumpFrames(tester);

    await tester.tap(find.byKey(const Key('editor-open-drawer-btn')));
    await pumpFrames(tester);
    await tester.tap(find.byKey(const ValueKey('chapter-rename-0')));
    await pumpFrames(tester);
    expect(find.byKey(const Key('chapter-rename-field')), findsOneWidget);
    await tester.enterText(find.byKey(const Key('chapter-rename-field')), '全新第一章');
    await tester.tap(find.byKey(const Key('chapter-rename-confirm')));
    await settleReal();
    expect(tester.takeException(), isNull);
    expect(app.session!.doc.passages[0].title, '全新第一章');

    await tester.tap(find.byKey(const ValueKey('chapter-rename-1')));
    await pumpFrames(tester);
    await tester.enterText(find.byKey(const Key('chapter-rename-field')), '全新第二章');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await settleReal();
    expect(tester.takeException(), isNull);
    expect(app.session!.doc.passages[1].title, '全新第二章');

    await tester.tap(find.byKey(const ValueKey('chapter-rename-1')));
    await pumpFrames(tester);
    await tester.enterText(find.byKey(const Key('chapter-rename-field')), '不应生效');
    await tester.tap(find.byKey(const Key('chapter-rename-cancel')));
    await settleReal();
    expect(tester.takeException(), isNull);
    expect(app.session!.doc.passages[1].title, '全新第二章');

    final saved = decryptSafeDocument((await fileStore.readEncrypted('改名本'))!, 'pw');
    expect(saved.passages[0].title, '全新第一章');
    expect(saved.passages[1].title, '全新第二章');
    await tester.runAsync(() => app.lockNow());
  });


  testWidgets('receive confirmation setting prompts dialog and only transfers body after confirm', (tester) async {
    await settingsStore.setSyncPort(0);
    await tester.runAsync(() => app.ensureSyncStarted());
    expect(app.confirmReceive, isFalse);
    await pumpApp(tester);

    await tester.runAsync(() async {
      await app.setConfirmReceiveFiles(true);
      expect(app.sync!.confirmReceive, isTrue);
      expect(await settingsStore.getConfirmReceiveFiles(), isTrue);

      final senderSettings = SettingsStore(InMemoryPrefsStore());
      final udpProbe = await RawDatagramSocket.bind(InternetAddress.loopbackIPv4, 0);
      final discPort = udpProbe.port;
      udpProbe.close();
      final sender = SyncEngine(
        tcpPort: 0,
        discoveryPort: discPort,
        deviceName: '发送电脑',
        deviceId: 'desktop-sender-e2e',
        settings: senderSettings,
        enableLoopbackBeacon: false,
        extraBeaconTargets: const [],
      );
      await sender.start();
      try {
        final port = app.sync!.boundTcpPort;
        final reqFuture = app.sync!.receiveRequestStream.first;
        final payload = List<int>.generate(2048, (i) => i % 127);
        final sendF = sender.sendFile('手机确认收稿', payload, host: '127.0.0.1', port: port);
        final req = await reqFuture;
        await Future<void>.delayed(const Duration(milliseconds: 150));
        expect(fileStore.bytes.containsKey('手机确认收稿'), isFalse);

        await tester.pump();
        expect(find.byKey(const Key('receive-request-dialog')), findsOneWidget);
        await tester.tap(find.byKey(const Key('receive-confirm-btn')));
        await tester.pump();
        expect(await req.finished, isTrue);
        expect(await sendF, isNull);
        for (var i = 0; i < 20 && !fileStore.bytes.containsKey('手机确认收稿'); i++) {
          await Future<void>.delayed(const Duration(milliseconds: 50));
          await tester.pump();
        }
        expect(fileStore.bytes['手机确认收稿'], orderedEquals(payload));
      } finally {
        await sender.dispose();
      }
    });
  });

}
