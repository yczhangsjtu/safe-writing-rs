import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:safe_writing_mobile/core/prefs_store.dart';
import 'package:safe_writing_mobile/core/safe_crypto.dart';
import 'package:safe_writing_mobile/core/settings_store.dart';
import 'package:safe_writing_mobile/core/sync_engine.dart';

String hexOf(List<int> bytes) =>
    bytes.map((b) => b.toRadixString(16).padLeft(2, '0')).join();

List<int> unhex(String s) {
  final out = <int>[];
  for (var i = 0; i + 1 < s.length; i += 2) {
    out.add(int.parse(s.substring(i, i + 2), radix: 16));
  }
  return out;
}

Future<void> sleepMs(int ms) => Future<void>.delayed(Duration(milliseconds: ms));

void main() {
  test('real Dart SyncEngine interoperates with real Rust SyncEngine process over UDP/TCP', () async {
    final rustBin = File('../target/debug/examples/sync_peer');
    expect(rustBin.existsSync(), isTrue, reason: 'Build example first: cargo build -p safe-writing-core --example sync_peer');

    // Free UDP discovery port shared by both processes.
    final tmpSock = await RawDatagramSocket.bind(InternetAddress.loopbackIPv4, 0);
    final discPort = tmpSock.port;
    tmpSock.close();

    final stateFile = File('${Directory.systemTemp.path}/sw-rust-peer-state-${DateTime.now().microsecondsSinceEpoch}.json');
    final rustProc = await Process.start(
      rustBin.path,
      [
        '--port', '0',
        '--disc', '$discPort',
        '--name', 'Rust桌面节点',
        '--id', 'rust-process-id-1',
        '--state', stateFile.path,
      ],
    );
    addTearDown(() async {
      try {
        rustProc.stdin.writeln('quit');
        await rustProc.stdin.flush();
      } catch (_) {}
      rustProc.kill(ProcessSignal.sigkill);
      if (await stateFile.exists()) await stateFile.delete();
    });

    final rustEvents = <Map<String, dynamic>>[];
    final sub = utf8.decoder.bind(rustProc.stdout).transform(const LineSplitter()).listen((line) {
      if (line.trim().isNotEmpty) {
        rustEvents.add(jsonDecode(line) as Map<String, dynamic>);
      }
    });

    final settings = SettingsStore(InMemoryPrefsStore());
    final dartEngine = SyncEngine(
      tcpPort: 0,
      discoveryPort: discPort,
      deviceName: 'Flutter手机模拟节点',
      deviceId: 'dart-flutter-node-1',
      settings: settings,
    );
    addTearDown(dartEngine.dispose);
    await dartEngine.start();

    int? rustTcpPort;
    for (var i = 0; i < 50 && rustTcpPort == null; i++) {
      await sleepMs(50);
      final started = rustEvents.where((e) => e['event'] == 'started').toList();
      if (started.isNotEmpty) rustTcpPort = (started.first['tcp_port'] as num).toInt();
    }
    expect(rustTcpPort, isNotNull);

    // Auto-discovery both ways.
    bool discovered = false;
    for (var i = 0; i < 40; i++) {
      dartEngine.sendBeacon();
      rustProc.stdin.writeln('beacon');
      await sleepMs(80);
      final rustSeesDart = rustEvents.any((e) =>
          e['event'] == 'peers' &&
          (e['peers'] as List).any((p) => p['id'] == 'dart-flutter-node-1'));
      final dartSeesRust = dartEngine.currentPeers.any((p) => p.id == 'rust-process-id-1');
      if (rustSeesDart && dartSeesRust) {
        discovered = true;
        break;
      }
    }
    expect(discovered, isTrue, reason: 'UDP auto-discovery between Dart and real Rust process failed');

    final rustPeer = dartEngine.currentPeers.firstWhere((p) => p.id == 'rust-process-id-1');

    // 1. Dart -> Rust first send (last_sent null on wire).
    final bytes1 = Uint8List.fromList(utf8.encode('桌面与手机互传加密字节v1-🙂'));
    final err1 = await dartEngine.sendFile('互传文件', bytes1, host: rustPeer.ip, port: rustPeer.port);
    expect(err1, isNull);

    Map<String, dynamic>? inc1;
    for (var i = 0; i < 50 && inc1 == null; i++) {
      await sleepMs(30);
      final matches = rustEvents.where((e) => e['event'] == 'incoming').toList();
      if (matches.isNotEmpty) inc1 = matches.first;
    }
    expect(inc1, isNotNull);
    expect(inc1!['name'], '互传文件');
    expect(unhex(inc1['bytes_hex'] as String), bytes1);
    expect(inc1['last_sent'], isNull);
    expect(inc1['peer_name'], 'Flutter手机模拟节点');

    // 2. Dart -> Rust second send attaches H1 as last_sent_hash from Dart SettingsStore persistence.
    final bytes2 = Uint8List.fromList(utf8.encode('互传文件-v2-修改后内容'));
    final err2 = await dartEngine.sendFile('互传文件', bytes2, host: rustPeer.ip, port: rustPeer.port);
    expect(err2, isNull);

    Map<String, dynamic>? inc2;
    for (var i = 0; i < 50 && inc2 == null; i++) {
      await sleepMs(30);
      final matches = rustEvents.where((e) => e['event'] == 'incoming').toList();
      if (matches.length >= 2) inc2 = matches[1];
    }
    expect(inc2, isNotNull);
    expect(inc2!['last_sent'], sha256Hex(bytes1));

    // 3. Rust -> Dart send via engine's real send_file (attaches sender's remembered hash).
    final dartInFuture = dartEngine.incomingStream.take(2).toList();
    final payloadR1 = utf8.encode('Rust 发来的第一个加密版本');
    final nameHex = hexOf(utf8.encode('反向接收本'));
    rustProc.stdin.writeln('send ${dartEngineIp()} ${dartEngine.boundTcpPort} $nameHex ${hexOf(payloadR1)}');

    // 4. Rust -> Dart second send (attaches H1 remembered by Rust SyncSender).
    final payloadR2 = utf8.encode('Rust 发来的第二个加密版本（更新）');
    final sendWait1 = rustEvents.length;
    for (var i = 0; i < 50; i++) {
      final results = rustEvents.where((e) => e['event'] == 'send_result').toList();
      if (results.isNotEmpty) break;
      await sleepMs(30);
    }
    rustProc.stdin.writeln('send ${dartEngineIp()} ${dartEngine.boundTcpPort} $nameHex ${hexOf(payloadR2)}');

    final dartIncoming = await dartInFuture.timeout(const Duration(seconds: 8));
    expect(dartIncoming.length, 2);
    expect(dartIncoming[0].bareName, '反向接收本');
    expect(utf8.decode(dartIncoming[0].bytes), utf8.decode(payloadR1));
    expect(dartIncoming[0].lastSentHash, isNull);
    expect(dartIncoming[1].lastSentHash, sha256Hex(payloadR1));
    expect(utf8.decode(dartIncoming[1].bytes), utf8.decode(payloadR2));
    final _ = sendWait1;

    await sub.cancel();
  }, timeout: const Timeout(Duration(seconds: 30)));
}

String dartEngineIp() => '127.0.0.1';
