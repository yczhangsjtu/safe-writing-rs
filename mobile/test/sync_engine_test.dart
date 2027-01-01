import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:safe_writing_mobile/app_controller.dart';
import 'package:safe_writing_mobile/core/credential_store.dart';
import 'package:safe_writing_mobile/core/document_codec.dart';
import 'package:safe_writing_mobile/core/file_store.dart';
import 'package:safe_writing_mobile/core/prefs_store.dart';
import 'package:safe_writing_mobile/core/safe_crypto.dart';
import 'package:safe_writing_mobile/core/settings_store.dart';
import 'package:safe_writing_mobile/core/sync_engine.dart';

Future<void> pump(Duration d) => Future<void>.delayed(d);

Future<int> freeUdpPort() async {
  final s = await RawDatagramSocket.bind(InternetAddress.loopbackIPv4, 0);
  final p = s.port;
  s.close();
  return p;
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  test('classifyIncoming distinguishes new, clean update, and conflict', () {
    final v1 = 'cipher-version-1'.codeUnits;
    final h1 = sha256Hex(v1);
    final v2 = 'cipher-version-2'.codeUnits;

    final fresh = classifyIncoming(
      bareName: 'a',
      incomingBytes: v1,
      lastSentHash: null,
      existingHash: null,
    );
    expect(fresh.kind, IncomingKind.brandNew);

    // Receiver's local file hash matches sender's lastSentHash -> clean update.
    final clean = classifyIncoming(
      bareName: 'a',
      incomingBytes: v2,
      lastSentHash: h1,
      existingHash: h1,
    );
    expect(clean.kind, IncomingKind.cleanUpdate);

    // Receiver modified local file -> conflict.
    final conflict = classifyIncoming(
      bareName: 'a',
      incomingBytes: v2,
      lastSentHash: h1,
      existingHash: sha256Hex('local-edited'.codeUnits),
    );
    expect(conflict.kind, IncomingKind.conflict);
  });

  test('UDP auto-discovery finds peer with different TCP port and TCP transfer carries lastSentHash', () async {
    final discPort = await freeUdpPort();
    final prefsA = InMemoryPrefsStore();
    final prefsB = InMemoryPrefsStore();
    final settingsA = SettingsStore(prefsA);
    final settingsB = SettingsStore(prefsB);

    final engineA = SyncEngine(
      tcpPort: 0,
      discoveryPort: discPort,
      deviceName: '测试设备A',
      deviceId: 'device-a-001',
      settings: settingsA,
    );
    final engineB = SyncEngine(
      tcpPort: 0,
      discoveryPort: discPort,
      deviceName: '测试设备B',
      deviceId: 'device-b-002',
      settings: settingsB,
    );

    addTearDown(() async {
      await engineA.dispose();
      await engineB.dispose();
    });

    await engineA.start();
    await engineB.start();

    // Pump beacons to allow discovery to converge.
    for (var i = 0; i < 15; i++) {
      engineA.sendBeacon();
      engineB.sendBeacon();
      await pump(const Duration(milliseconds: 80));
      if (engineA.currentPeers.any((p) => p.id == 'device-b-002') &&
          engineB.currentPeers.any((p) => p.id == 'device-a-001')) {
        break;
      }
    }

    final foundB = engineA.currentPeers.where((p) => p.id == 'device-b-002').toList();
    expect(foundB, isNotEmpty, reason: 'Engine A should discover Engine B over UDP beacon');
    expect(foundB.first.port, engineB.boundTcpPort);
    expect(foundB.first.name, '测试设备B');

    final incomingSub = <IncomingTransfer>[];
    final subB = engineB.incomingStream.listen(incomingSub.add);

    final tmpA = await Directory.systemTemp.createTemp('sw-sync-a');
    final tmpB = await Directory.systemTemp.createTemp('sw-sync-b');
    addTearDown(() async {
      if (await tmpA.exists()) await tmpA.delete(recursive: true);
      if (await tmpB.exists()) await tmpB.delete(recursive: true);
    });
    final storeB = FileStore(baseDir: tmpB);

    // First send of file "小说一" -> lastSentHash null on receiver.
    final bytes1 = 'article ciphertext v1'.codeUnits;
    final err1 = await engineA.sendToPeer('小说一', bytes1, foundB.first);
    expect(err1, isNull);

    for (var i = 0; i < 30 && incomingSub.isEmpty; i++) {
      await pump(const Duration(milliseconds: 50));
    }
    expect(incomingSub.length, 1);
    expect(incomingSub[0].bareName, '小说一');
    expect(incomingSub[0].lastSentHash, isNull);
    expect(String.fromCharCodes(incomingSub[0].bytes), 'article ciphertext v1');
    expect(incomingSub[0].peerName, '测试设备A');

    await storeB.writeRawBytes(incomingSub[0].bareName, incomingSub[0].bytes);
    final hash1 = await storeB.fileHash('小说一');

    // Second send: sender remembers H1 and attaches it -> receiver classifies cleanUpdate.
    final bytes2 = 'article ciphertext v2 (updated)'.codeUnits;
    final err2 = await engineA.sendToPeer('小说一', bytes2, foundB.first);
    expect(err2, isNull);
    for (var i = 0; i < 30 && incomingSub.length < 2; i++) {
      await pump(const Duration(milliseconds: 50));
    }
    expect(incomingSub.length, 2);
    expect(incomingSub[1].lastSentHash, hash1);

    final existingHash = await storeB.fileHash('小说一');
    final cls = classifyIncoming(
      bareName: incomingSub[1].bareName,
      incomingBytes: incomingSub[1].bytes,
      lastSentHash: incomingSub[1].lastSentHash,
      existingHash: existingHash,
    );
    expect(cls.kind, IncomingKind.cleanUpdate);

    // Also verify persisted last sent hash in sender's SettingsStore.
    expect(await settingsA.getLastSentHash('小说一'), sha256Hex(bytes2));

    await subB.cancel();
  });

  test('TCP framing handles fragmented tiny-chunk socket writes', () async {
    final engine = SyncEngine(
      tcpPort: 0,
      discoveryPort: await freeUdpPort(),
      deviceName: 'receiver',
      deviceId: 'rx-test',
      settings: SettingsStore(InMemoryPrefsStore()),
      enableLoopbackBeacon: false,
    );
    addTearDown(engine.dispose);
    await engine.start();

    final receivedFuture = engine.incomingStream.first;
    final socket = await Socket.connect(InternetAddress.loopbackIPv4, engine.boundTcpPort);
    final payload = Uint8List.fromList(List<int>.generate(5000, (i) => i % 251));
    final hash = sha256Hex(payload);
    final header = Uint8List.fromList(utf8.encode(jsonSafeFrame('分片文件', payload.length, hash)));
    final frame = BytesBuilder()
      ..add((ByteData(4)..setUint32(0, header.length, Endian.big)).buffer.asUint8List())
      ..add(header)
      ..add(payload);
    final allBytes = frame.toBytes();

    // Send in 37-byte fragments.
    for (var i = 0; i < allBytes.length; i += 37) {
      final end = (i + 37 < allBytes.length) ? i + 37 : allBytes.length;
      socket.add(allBytes.sublist(i, end));
      await socket.flush();
      await Future<void>.delayed(const Duration(milliseconds: 1));
    }
    await socket.close();

    final transfer = await receivedFuture.timeout(const Duration(seconds: 5));
    expect(transfer.bareName, '分片文件');
    expect(transfer.bytes.length, payload.length);
    expect(transfer.fileHash, hash);
  });

  test('received file hash is remembered and attached when sent back over real TCP (reply flow)', () async {
    final tmpB = await Directory.systemTemp.createTemp('sw-reply-b-');
    addTearDown(() async {
      if (await tmpB.exists()) await tmpB.delete(recursive: true);
    });

    final storeB = FileStore(baseDir: tmpB);
    final settingsB = SettingsStore(InMemoryPrefsStore());
    final appB = AppController(
      fileStore: storeB,
      credentials: CredentialStore(InMemorySecureStorageBackend(), InMemoryPrefsStore()),
      settings: settingsB,
    );
    addTearDown(appB.dispose);

    final v1 = encryptSafeDocument(SafeDocument.chat(), 'pw1');
    final v1Bytes = utf8.encode(v1);
    final v1Hash = sha256Hex(v1Bytes);

    await appB.handleIncomingNow(IncomingTransfer(
      id: 1,
      bareName: '往返本',
      bytes: Uint8List.fromList(v1Bytes),
      fileHash: v1Hash,
      lastSentHash: null,
      peerName: 'A',
      fromIp: '127.0.0.1',
    ));
    for (var i = 0; i < 30 && !(await storeB.exists('往返本')); i++) {
      await pump(const Duration(milliseconds: 30));
    }
    expect(await storeB.exists('往返本'), isTrue);
    expect(await settingsB.getLastSentHash('往返本'), v1Hash,
        reason: 'receiver must remember received hash');

    await storeB.writeEncrypted(
        '往返本',
        encryptSafeDocument(
          SafeDocument.chat(messages: [ChatMsgData(id: 1, timestamp: 1700000001, content: 'B改后回发')]),
          'pw1',
        ));
    final v2Bytes = await storeB.readEncryptedBytes('往返本');

    final engineA = SyncEngine(
      tcpPort: 0,
      discoveryPort: await freeUdpPort(),
      deviceName: 'A',
      deviceId: 'eng-a',
      settings: SettingsStore(InMemoryPrefsStore()),
      enableLoopbackBeacon: false,
    );
    final engineB = SyncEngine(
      tcpPort: 0,
      discoveryPort: await freeUdpPort(),
      deviceName: 'B',
      deviceId: 'eng-b',
      settings: settingsB,
      enableLoopbackBeacon: false,
    );
    addTearDown(engineA.dispose);
    addTearDown(engineB.dispose);
    await engineA.start();
    await engineB.start();

    final aIncoming = engineA.incomingStream.take(1).first;
    final err = await engineB.sendFile('往返本', v2Bytes,
        host: '127.0.0.1', port: engineA.boundTcpPort);
    expect(err, isNull);
    final received = await aIncoming;
    expect(received.lastSentHash, v1Hash,
        reason: 'sender must attach remembered received hash on reply');
    final clsClean = classifyIncoming(
      bareName: '往返本',
      incomingBytes: received.bytes,
      lastSentHash: received.lastSentHash,
      existingHash: v1Hash,
    );
    expect(clsClean.kind, IncomingKind.cleanUpdate);
  });
}

String jsonSafeFrame(String name, int size, String hash) =>
    '{"magic":"${SyncEngine.fileMagic}","filename":"$name","size":$size,"file_hash":"$hash","last_sent_hash":null}';
