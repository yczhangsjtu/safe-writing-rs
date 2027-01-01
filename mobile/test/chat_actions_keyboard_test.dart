import 'dart:io';

import 'package:flutter/material.dart'; // ignore: deprecated_member_use
import 'package:flutter_test/flutter_test.dart';
import 'package:safe_writing_mobile/core/document_codec.dart';
import 'package:safe_writing_mobile/core/file_store.dart';
import 'package:safe_writing_mobile/screens/chat_screen.dart';
import 'package:safe_writing_mobile/session/vault_session.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  VaultSession makeChatSession(List<ChatMsgData> messages) {
    final tmpDir = Directory.systemTemp.createTempSync('sw-chat-menu-test-');
    return VaultSession(
      bareName: '聊天测试',
      fileStore: FileStore(baseDir: tmpDir),
      password: 'pw',
      doc: SafeDocument.chat(messages: messages, nextId: messages.length + 1),
    );
  }

  Future<void> pumpFrames(
    WidgetTester tester, {
    int count = 8,
    int ms = 50,
  }) async {
    for (var i = 0; i < count; i++) {
      await tester.pump(Duration(milliseconds: ms));
    }
  }

  testWidgets(
    'no inline edit/delete buttons; long-press menu edits and deletes',
    (tester) async {
      tester.view.physicalSize = const Size(400, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.reset);

      final session = makeChatSession([
        ChatMsgData(id: 1, timestamp: 1700000001, content: '第一条内容'),
        ChatMsgData(id: 2, timestamp: 1700000002, content: '第二条内容'),
        ChatMsgData(id: 3, timestamp: 1700000003, content: '第三条内容'),
      ]);
      addTearDown(session.dispose);

      await tester.pumpWidget(MaterialApp(home: ChatScreen(session: session)));
      await pumpFrames(tester, count: 6);

      expect(find.text('编辑'), findsNothing);
      expect(find.text('删除'), findsNothing);
      expect(find.byKey(const ValueKey('chat-edit-1')), findsNothing);
      expect(find.byKey(const ValueKey('chat-delete-1')), findsNothing);

      // Long press middle card opens menu with Edit and Delete.
      await tester.longPress(find.byKey(const ValueKey('chat-msg-card-2')));
      await pumpFrames(tester, count: 6);
      expect(find.byKey(const Key('chat-menu-edit')), findsOneWidget);
      expect(find.byKey(const Key('chat-menu-delete')), findsOneWidget);

      await tester.tap(find.byKey(const Key('chat-menu-edit')));
      await pumpFrames(tester, count: 6);
      expect(find.byKey(const ValueKey('chat-edit-field-2')), findsOneWidget);

      // While editing, long press does not open the action menu.
      await tester.longPress(find.byKey(const ValueKey('chat-edit-field-2')));
      await pumpFrames(tester, count: 4);
      expect(find.byKey(const Key('chat-menu-edit')), findsNothing);
      await tester.tap(find.text('取消'));
      await pumpFrames(tester, count: 4);
      expect(find.byKey(const ValueKey('chat-edit-field-2')), findsNothing);

      // Delete via long-press menu + confirmation dialog.
      await tester.longPress(find.byKey(const ValueKey('chat-msg-card-2')));
      await pumpFrames(tester, count: 6);
      await tester.tap(find.byKey(const Key('chat-menu-delete')));
      await pumpFrames(tester, count: 6);
      expect(find.text('删除这条消息？'), findsOneWidget);
      await tester.tap(find.widgetWithText(FilledButton, '删除'));
      await pumpFrames(tester, count: 8);
      expect(session.doc.messages.map((m) => m.id).toList(), [1, 3]);
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets(
    'keyboard opening keeps chat at bottom when already at bottom, but not when scrolled up',
    (tester) async {
      tester.view.physicalSize = const Size(360, 640);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.reset);
      addTearDown(tester.view.resetViewInsets);

      final messages = List.generate(
        30,
        (i) => ChatMsgData(
          id: i + 1,
          timestamp: 1700000000 + i * 60,
          content: '第 $i 条聊天消息，用来撑出多屏滚动距离。内容内容内容内容内容。',
        ),
      );
      final session = makeChatSession(messages);
      addTearDown(session.dispose);

      await tester.pumpWidget(MaterialApp(home: ChatScreen(session: session)));
      await pumpFrames(tester, count: 10, ms: 50);

      final listFinder = find.byKey(const Key('chat-message-list'));
      final ctrl = tester.widget<ListView>(listFinder).controller!;
      expect(ctrl.position.pixels, greaterThan(100));
      expect(
        (ctrl.position.pixels - ctrl.position.maxScrollExtent).abs(),
        lessThan(1.0),
        reason: 'initial chat position should start at bottom',
      );

      // Animate keyboard opening progressively and verify it stays pinned to bottom.
      for (final inset in [80.0, 160.0, 240.0, 320.0]) {
        tester.view.viewInsets = FakeViewPadding(bottom: inset);
        await tester.pump(const Duration(milliseconds: 16));
        await tester.pump(const Duration(milliseconds: 16));
        expect(
          (ctrl.position.pixels - ctrl.position.maxScrollExtent).abs(),
          lessThan(1.5),
          reason: 'must stay at bottom during keyboard inset $inset',
        );
      }

      // User scrolls up away from bottom; keyboard height change must not pull to bottom.
      final scrolledUpOffset = ctrl.position.maxScrollExtent - 220;
      ctrl.jumpTo(scrolledUpOffset);
      await pumpFrames(tester, count: 4, ms: 20);
      expect(
        ctrl.position.pixels,
        lessThan(ctrl.position.maxScrollExtent - 150),
      );

      tester.view.viewInsets = const FakeViewPadding(bottom: 380);
      await pumpFrames(tester, count: 12, ms: 30);
      expect(
        (ctrl.position.pixels - scrolledUpOffset).abs(),
        lessThan(15.0),
        reason: 'scrolled-up user position must not be yanked to bottom by keyboard',
      );
      expect(tester.takeException(), isNull);
    },
  );
}
