import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter/material.dart'; // ignore: deprecated_member_use
import 'package:flutter_test/flutter_test.dart';
import 'package:safe_writing_mobile/app_controller.dart';
import 'package:safe_writing_mobile/core/credential_store.dart';
import 'package:safe_writing_mobile/core/device_nickname.dart';
import 'package:safe_writing_mobile/core/file_store.dart';
import 'package:safe_writing_mobile/core/prefs_store.dart';
import 'package:safe_writing_mobile/core/protected_password_vault.dart';
import 'package:safe_writing_mobile/core/settings_store.dart';
import 'package:safe_writing_mobile/core/safe_crypto.dart';
import 'package:safe_writing_mobile/core/sync_engine.dart';
import 'package:safe_writing_mobile/main.dart';
import 'package:safe_writing_mobile/screens/sync_screen.dart';

void main() {
  test('nickname pools are unique and combine into a very large space of LocalSend-style names', () {
    expect(kNicknameAdjectives.toSet().length, kNicknameAdjectives.length);
    expect(kNicknameNouns.toSet().length, kNicknameNouns.length);
    expect(kNicknameAdjectives.length, greaterThanOrEqualTo(150));
    expect(kNicknameNouns.length, greaterThanOrEqualTo(150));
    final combos = kNicknameAdjectives.length * kNicknameNouns.length;
    expect(combos, greaterThanOrEqualTo(30000));

    final samples = <String>{};
    for (var i = 0; i < 30; i++) {
      final name = randomDeviceNickname();
      expect(name, contains('的'));
      expect(name.length, lessThanOrEqualTo(14));
      samples.add(name);
    }
    expect(samples.length, greaterThan(5));
  });

  test('SettingsStore generates once, persists, upgrades legacy long hex name, keeps custom name', () async {
    final prefs = InMemoryPrefsStore();
    final store = SettingsStore(prefs);

    final first = await store.getOrCreateSyncName();
    expect(first, isNot(startsWith('设备 ')));
    expect(first, contains('的'));
    expect(await store.getOrCreateSyncName(), first, reason: 'generated nickname persists');

    final legacyPrefs = InMemoryPrefsStore();
    await legacyPrefs.setString('sync_name', '设备 0123456789abcdef0123456789abcdef');
    final legacyStore = SettingsStore(legacyPrefs);
    final upgraded = await legacyStore.getOrCreateSyncName();
    expect(upgraded.contains('的'), isTrue);
    expect(RegExp(r'^设备 ').hasMatch(upgraded), isFalse);
    expect(await legacyStore.getSyncName(), upgraded);

    final customPrefs = InMemoryPrefsStore();
    await customPrefs.setString('sync_name', '我的手机');
    expect(await SettingsStore(customPrefs).getOrCreateSyncName(), '我的手机');
  });

  testWidgets('file menu has send option which opens discovered-device picker to send', (tester) async {
    final prefs = InMemoryPrefsStore();
    final settings = SettingsStore(prefs);
    final store = _MemFileStore();
    await store.writeEncrypted('要发送的笔记', 'encrypted-cipher-placeholder');
    final app = AppController(
      fileStore: store,
      credentials: CredentialStore(InMemorySecureStorageBackend(), prefs),
      settings: settings,
      teeBridge: FakeTeeKeyBridge(),
      kdf: (p, s, i, l) async => deriveKeyForSalt(p, s, i, l),
    );
    await app.initialize(startSync: false);
    await tester.pumpWidget(SafeWritingMobileApp(app: app));
    await tester.pump(const Duration(milliseconds: 300));

    // Tap file row three-dot menu.
    await tester.tap(find.descendant(
      of: find.byKey(const ValueKey('file-item-要发送的笔记')),
      matching: find.byType(IconButton),
    ));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('file-menu-send-btn')), findsOneWidget);

    // Seed two discovered peers on a non-started SyncEngine (no sockets bound).


    final fakeEngine = SyncEngine(
      tcpPort: 0,
      discoveryPort: 0,
      deviceName: '本机',
      deviceId: 'self-id',
      settings: settings,
    );
    fakeEngine.debugSeedPeersForTest([
      SyncPeer(id: 'peer-1', name: '宁静的灯塔', ip: '192.168.0.50', port: 47391, lastSeen: DateTime.now()),
      SyncPeer(id: 'peer-2', name: '灵敏的雪豹', ip: '127.0.0.1', port: 1, lastSeen: DateTime.now()),
    ]);
    app.debugAttachSyncEngineForTest(fakeEngine);
    await tester.ensureVisible(find.byKey(const Key('file-menu-send-btn')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('file-menu-send-btn')));
    await tester.pumpAndSettle();

    expect(find.text('发送到设备'), findsOneWidget);
    expect(find.text('宁静的灯塔'), findsOneWidget);
    expect(find.text('灵敏的雪豹'), findsOneWidget);
    expect(find.byKey(const ValueKey('send-peer-item-peer-1')), findsOneWidget);

    // Tap second device -> sheet closes and send path is invoked (TCP fails to fake IP, toast shown cleanly).
    await tester.runAsync(() async {
    await tester.tap(find.byKey(const ValueKey('send-peer-item-peer-2')));
      await Future<void>.delayed(const Duration(milliseconds: 300));
      await tester.pump(const Duration(milliseconds: 200));
    });
    await tester.pump(const Duration(milliseconds: 300));
    expect(find.text('发送到设备'), findsNothing, reason: 'device picker closes after choosing device');
    await tester.pumpWidget(const SizedBox());
    fakeEngine.dispose();
    app.dispose();
  });

  testWidgets('sync screen no longer uses peer-first file send list and offers name shuffle', (tester) async {
    final prefs = InMemoryPrefsStore();
    final settings = SettingsStore(prefs);
    final app = AppController(
      fileStore: _MemFileStore(),
      credentials: CredentialStore(InMemorySecureStorageBackend(), prefs),
      settings: settings,
      teeBridge: FakeTeeKeyBridge(),
    );
    await tester.pumpWidget(MaterialApp(home: SyncScreen(app: app)));
    await tester.pump(const Duration(milliseconds: 300));

    expect(find.text('发送文件'), findsNothing, reason: 'SyncScreen must not contain file send list');
    expect(find.byKey(const Key('sync-name-shuffle-btn')), findsOneWidget);
    await tester.pump(const Duration(milliseconds: 100));
    final before = tester.widget<TextField>(find.byKey(const Key('sync-name-field'))).controller!.text;
    expect(before, isNotEmpty);
    await tester.tap(find.byKey(const Key('sync-name-shuffle-btn')));
    await tester.pump(const Duration(milliseconds: 100));
    final after = tester.widget<TextField>(find.byKey(const Key('sync-name-field'))).controller!.text;
    expect(after, isNotEmpty);
    app.dispose();
  });
}

class _MemFileStore extends FileStore {
  final Map<String, List<int>> data = {};
  @override
  Future<List<String>> listFiles() async => data.keys.toList()..sort();
  @override
  Future<void> writeEncrypted(String bareName, String content) async {
    data[bareName] = utf8.encode(content);
  }
  @override
  Future<String?> readEncrypted(String bareName) async {
    final b = data[bareName];
    return b == null ? null : utf8.decode(b);
  }
  @override
  Future<List<int>> readEncryptedBytes(String bareName) async =>
      Uint8List.fromList(data[bareName] ?? const <int>[]);
  @override
  Future<bool> exists(String bareName) async => data.containsKey(bareName);
}
