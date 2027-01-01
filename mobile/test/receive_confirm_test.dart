import 'dart:async';
import 'dart:typed_data';

import 'package:flutter/material.dart'; // ignore: deprecated_member_use
import 'package:flutter_test/flutter_test.dart';
import 'package:safe_writing_mobile/core/prefs_store.dart';
import 'package:safe_writing_mobile/core/settings_store.dart';
import 'package:safe_writing_mobile/core/sync_engine.dart';
import 'package:safe_writing_mobile/ui/receive_request_dialog.dart';

import 'dart:io';

Future<int> freeUdpPort() async {
  final s = await RawDatagramSocket.bind(InternetAddress.loopbackIPv4, 0);
  final p = s.port;
  s.close();
  return p;
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  test('confirmReceive blocks bytes until approved, rejects cleanly, and runtime toggle applies', () async {
    final prefsA = InMemoryPrefsStore();
    final prefsB = InMemoryPrefsStore();
    final settingsA = SettingsStore(prefsA);
    final settingsB = SettingsStore(prefsB);

    final discPort = await freeUdpPort();
    final engineA = SyncEngine(
      tcpPort: 0,
      discoveryPort: discPort,
      deviceName: '发送端',
      deviceId: 'send-node',
      settings: settingsA,
      enableLoopbackBeacon: false,
      extraBeaconTargets: const [],
    );
    final engineB = SyncEngine(
      tcpPort: 0,
      discoveryPort: discPort,
      deviceName: '接收端',
      deviceId: 'recv-node',
      settings: settingsB,
      enableLoopbackBeacon: false,
      extraBeaconTargets: const [],
      confirmReceive: true,
    );

    addTearDown(() async {
      await engineA.dispose();
      await engineB.dispose();
    });

    await engineA.start();
    await engineB.start();

    final received = <IncomingTransfer>[];
    final incomingSub = engineB.incomingStream.listen(received.add);
    addTearDown(() => incomingSub.cancel());

    // 1) Reject flow
    final reqFuture1 = engineB.receiveRequestStream.first.timeout(
      const Duration(seconds: 5),
    );
    final payload1 = Uint8List.fromList(
      List<int>.generate(4096, (i) => i % 251),
    );
    var send1Done = false;
    final send1 = engineA
        .sendFile(
          '被拒文件',
          payload1,
          host: '127.0.0.1',
          port: engineB.boundTcpPort,
        )
        .then((r) {
          send1Done = true;
          return r;
        });

    final req1 = await reqFuture1;
    expect(req1.bareName, '被拒文件');
    expect(req1.size, payload1.length);
    await Future<void>.delayed(const Duration(milliseconds: 200));
    expect(
      send1Done,
      isFalse,
      reason: 'sender must not finish before approval',
    );
    expect(
      received,
      isEmpty,
      reason: 'receiver must not emit file before approval',
    );

    req1.answer(false);
    final err1 = await send1;
    expect(err1, isNotNull);
    expect(err1, contains('拒绝'));
    expect(await settingsA.getLastSentHash('被拒文件'), isNull);
    await Future<void>.delayed(const Duration(milliseconds: 150));
    expect(received, isEmpty);

    // 2) Approve flow
    final reqFuture2 = engineB.receiveRequestStream.first.timeout(
      const Duration(seconds: 5),
    );
    final payload2 = Uint8List.fromList(
      List<int>.generate(8192, (i) => (i * 7) % 256),
    );
    final send2 = engineA.sendFile(
      '通过文件',
      payload2,
      host: '127.0.0.1',
      port: engineB.boundTcpPort,
    );
    final req2 = await reqFuture2;
    expect(req2.peerName, isNotEmpty);
    req2.answer(true);
    expect(await send2, isNull);
    await Future<void>.delayed(const Duration(milliseconds: 150));
    expect(received.length, 1);
    expect(received.first.bareName, '通过文件');
    expect(received.first.bytes, orderedEquals(payload2));

    // 3) Runtime disable -> no request, immediate receive
    engineB.confirmReceive = false;
    var promptedAgain = false;
    final reqSub3 = engineB.receiveRequestStream.listen(
      (_) => promptedAgain = true,
    );
    addTearDown(() => reqSub3.cancel());
    final payload3 = Uint8List.fromList('auto-ok'.codeUnits);
    final err3 = await engineA.sendFile(
      '免确认',
      payload3,
      host: '127.0.0.1',
      port: engineB.boundTcpPort,
    );
    await Future<void>.delayed(const Duration(milliseconds: 100));
    expect(err3, isNull);
    expect(promptedAgain, isFalse);
    expect(received.length, 2);

    // 4) Settings persistence roundtrip
    await settingsB.setConfirmReceiveFiles(true);
    expect(await settingsB.getConfirmReceiveFiles(), isTrue);
    await settingsB.setConfirmReceiveFiles(false);
    expect(await settingsB.getConfirmReceiveFiles(), isFalse);
  });

  testWidgets(
    'ReceiveRequestDialog buttons answer and external completion auto closes',
    (tester) async {
      final req = IncomingReceiveRequest(
        id: 1,
        bareName: '测试文件',
        size: 2048,
        peerName: '晨曦',
        fromIp: '192.168.0.9',
        fileHash: 'hash',
      );
      bool? answeredValue;
      await tester.pumpWidget(
        MaterialApp(
          home: Builder(
            builder: (ctx) => Scaffold(
              body: ElevatedButton(
                onPressed: () {
                  showDialog<void>(
                    context: ctx,
                    barrierDismissible: false,
                    builder: (_) => ReceiveRequestDialog(req: req),
                  );
                },
                child: const Text('open'),
              ),
            ),
          ),
        ),
      );
      await tester.tap(find.text('open'));
      await tester.pumpAndSettle();
      expect(find.text('收到文件传输请求'), findsOneWidget);

      await tester.tap(find.byKey(const Key('receive-confirm-btn')));
      await tester.pumpAndSettle();
      expect(req.isAnswered, isTrue);
      expect(await req.finished, isTrue);
      expect(find.text('收到文件传输请求'), findsNothing);

      final req2 = IncomingReceiveRequest(
        id: 2,
        bareName: '超时文件',
        size: 100,
        peerName: '夜风',
        fromIp: '192.168.0.10',
        fileHash: 'h2',
      );
      final builderCtx = tester.element(find.text('open'));
      unawaited(
        showDialog<void>(
          context: builderCtx,
          barrierDismissible: false,
          builder: (_) => ReceiveRequestDialog(req: req2),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.text('收到文件传输请求'), findsOneWidget);
      req2.answer(false);
      await tester.pumpAndSettle();
      expect(find.text('收到文件传输请求'), findsNothing);
      answeredValue = await req2.finished;
      expect(answeredValue, isFalse);
    },
  );
}
