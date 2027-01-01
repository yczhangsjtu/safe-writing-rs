import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/foundation.dart' show visibleForTesting;

import 'file_store.dart';
import 'safe_crypto.dart';
import 'settings_store.dart';

enum IncomingKind { brandNew, cleanUpdate, conflict }

class IncomingClassification {
  final IncomingKind kind;
  final String bareName;
  final String? existingHash;
  final String fileHash;

  IncomingClassification({
    required this.kind,
    required this.bareName,
    required this.fileHash,
    this.existingHash,
  });
}

IncomingClassification classifyIncoming({
  required String bareName,
  required List<int> incomingBytes,
  required String? lastSentHash,
  required String? existingHash,
}) {
  final fileHash = sha256Hex(incomingBytes);
  if (existingHash == null) {
    return IncomingClassification(
      kind: IncomingKind.brandNew,
      bareName: bareName,
      existingHash: null,
      fileHash: fileHash,
    );
  }
  final cleanUpdate = lastSentHash != null &&
      lastSentHash.toLowerCase() == existingHash.toLowerCase();
  return IncomingClassification(
    kind: cleanUpdate ? IncomingKind.cleanUpdate : IncomingKind.conflict,
    bareName: bareName,
    existingHash: existingHash,
    fileHash: fileHash,
  );
}

class SyncPeer {
  final String id;
  final String name;
  final String ip;
  final int port;
  DateTime lastSeen;

  SyncPeer({
    required this.id,
    required this.name,
    required this.ip,
    required this.port,
    required this.lastSeen,
  });

  String get key => '$id@$ip';
}

class IncomingTransfer {
  final int id;
  final String bareName;
  final Uint8List bytes;
  final String fileHash;
  final String? lastSentHash;
  final String peerName;
  final String fromIp;

  IncomingTransfer({
    required this.id,
    required this.bareName,
    required this.bytes,
    required this.fileHash,
    required this.lastSentHash,
    required this.peerName,
    required this.fromIp,
  });
}

class SyncEngine {
  static const String beaconAppTag = 'safe-writing-sync';
  static const String fileMagic = 'safe-writing-file-v1';
  static const int maxHeaderSize = 64 * 1024;
  static const int maxFileBytes = 512 * 1024 * 1024;

  int tcpPort;
  int discoveryPort;
  String deviceName;
  final String deviceId;
  final SettingsStore settings;

  RawDatagramSocket? _udp;
  ServerSocket? _tcpServer;
  Timer? _beaconTimer;
  Timer? _pruneTimer;
  final Map<String, SyncPeer> _peers = {};
  final StreamController<List<SyncPeer>> _peersController =
      StreamController<List<SyncPeer>>.broadcast();
  final StreamController<IncomingTransfer> _incomingController =
      StreamController<IncomingTransfer>.broadcast();

  final Future<void> Function()? onAcquireLocks;
  final Future<void> Function()? onReleaseLocks;
  final List<String> extraBeaconTargets;
  final bool enableLoopbackBeacon;

  int _nextIncomingId = 1;
  bool _running = false;

  Stream<List<SyncPeer>> get peersStream => _peersController.stream;

  @visibleForTesting
  void debugSeedPeersForTest(List<SyncPeer> peers) {
    _peers.clear();
    for (final p in peers) {
      _peers[p.id] = p;
    }
    _emitPeers();
  }
  List<SyncPeer> get currentPeers => _peers.values.toList()
    ..sort((a, b) => a.name.compareTo(b.name));
  Stream<IncomingTransfer> get incomingStream => _incomingController.stream;
  int get boundTcpPort => _tcpServer?.port ?? tcpPort;

  SyncEngine({
    required this.tcpPort,
    required this.discoveryPort,
    required this.deviceName,
    required this.deviceId,
    required this.settings,
    this.onAcquireLocks,
    this.onReleaseLocks,
    this.extraBeaconTargets = const [],
    this.enableLoopbackBeacon = true,
  });

  bool get isRunning => _running;

  Future<void> start() async {
    if (_running) return;
    _running = true;
    try {
      await onAcquireLocks?.call();
    } catch (_) {
      // Non-fatal: broadcast often still works without WifiLock.
    }

    // TCP server binds first so port=0 tests allocate one shared TCP/UDP port pair cleanly.
    final server = await ServerSocket.bind(InternetAddress.anyIPv4, tcpPort);
    _tcpServer = server;
    tcpPort = server.port;
    server.listen(_handleTcpConnection);

    final udp = await RawDatagramSocket.bind(
      InternetAddress.anyIPv4,
      discoveryPort,
      reuseAddress: true,
      reusePort: false,
      ttl: 1,
    );
    _udp = udp;
    udp.broadcastEnabled = true;
    udp.listen(_handleUdpEvent);

    _beaconTimer = Timer.periodic(const Duration(seconds: 2), (_) => sendBeacon());
    _pruneTimer = Timer.periodic(const Duration(seconds: 2), (_) => _prunePeers());
    sendBeacon();
  }

  void sendBeacon() {
    final udp = _udp;
    if (udp == null) return;
    final payload = utf8.encode(jsonEncode({
      'app': beaconAppTag,
      'v': 1,
      'type': 'beacon',
      'id': deviceId,
      'name': deviceName,
      'port': tcpPort,
    }));

    final targets = <InternetAddress>{
      InternetAddress('255.255.255.255'),
      ...extraBeaconTargets.map((e) => InternetAddress(e)),
    };
    if (enableLoopbackBeacon) {
      targets.add(InternetAddress('127.0.0.1'));
    }
    // Also directed /24-style broadcasts for local IPv4 interfaces.
    _localDirectedBroadcasts().then((list) {
      for (final ip in list) {
        try {
          udp.send(payload, InternetAddress(ip), discoveryPort);
        } catch (_) {}
      }
    });

    for (final target in targets) {
      try {
        udp.send(payload, target, discoveryPort);
      } catch (_) {}
    }
  }

  static bool _isPrivateIpv4(String ip) {
    final p = ip.split('.');
    if (p.length != 4) return false;
    final a = int.tryParse(p[0]) ?? -1;
    final b = int.tryParse(p[1]) ?? -1;
    if (a == 10) return true;
    if (a == 192 && b == 168) return true;
    if (a == 172 && b >= 16 && b <= 31) return true;
    return false;
  }

  static Future<List<String>> _localIpv4Addresses({bool includeLoopback = false}) async {
    final result = <String>[];
    try {
      final interfaces = await NetworkInterface.list(type: InternetAddressType.IPv4);
      for (final iface in interfaces) {
        for (final addr in iface.addresses) {
          if (!includeLoopback && addr.isLoopback) continue;
          result.add(addr.address);
        }
      }
    } catch (_) {}
    return result;
  }

  static Future<List<String>> _localDirectedBroadcasts() async {
    final result = <String>[];
    for (final ip in await _localIpv4Addresses()) {
      if (!_isPrivateIpv4(ip)) continue;
      final parts = ip.split('.');
      result.add('${parts[0]}.${parts[1]}.${parts[2]}.255');
    }
    return result;
  }

  static int _ipPreferenceScore(String ip, List<String> localIps) {
    if (ip.startsWith('127.')) return 0;
    var score = 10;
    if (_isPrivateIpv4(ip)) score += 20;
    final parts = ip.split('.');
    if (parts.length == 4) {
      final prefix = '${parts[0]}.${parts[1]}.${parts[2]}.';
      for (final l in localIps) {
        if (l.startsWith(prefix)) {
          score += 100;
          break;
        }
      }
    }
    return score;
  }

  Future<void> _handleUdpEvent(RawSocketEvent event) async {
    if (event != RawSocketEvent.read) return;
    final udp = _udp;
    if (udp == null) return;
    Datagram? datagram;
    while ((datagram = udp.receive()) != null) {
      final bytes = datagram!.data;
      if (bytes.length > 64 * 1024) continue;
      try {
        final msg = jsonDecode(utf8.decode(bytes)) as Map<String, dynamic>;
        if (msg['app'] != beaconAppTag) continue;
        if (msg['type'] == 'ping') {
          sendBeacon();
          continue;
        }
        if (msg['type'] != 'beacon') continue;
        final id = msg['id'] as String?;
        final name = msg['name'] as String?;
        final port = (msg['port'] as num?)?.toInt();
        if (id == null || name == null || port == null || id == deviceId) continue;
        final ip = datagram.address.address;
        final existing = _peers[id];
        var chosenIp = ip;
        if (existing != null) {
          final locals = await _localIpv4Addresses();
          if (_ipPreferenceScore(existing.ip, locals) > _ipPreferenceScore(ip, locals)) {
            chosenIp = existing.ip;
          }
        }
        _peers[id] = SyncPeer(
          id: id,
          name: name,
          ip: chosenIp,
          port: port,
          lastSeen: DateTime.now(),
        );
      } catch (_) {}
    }
    _emitPeers();
  }

  void _prunePeers() {
    final now = DateTime.now();
    _peers.removeWhere((_, p) => now.difference(p.lastSeen).inSeconds > 9);
    _emitPeers();
  }

  void _emitPeers() {
    if (!_peersController.isClosed) _peersController.add(currentPeers);
  }

  Future<void> _handleTcpConnection(Socket socket) async {
    final buffer = BytesBuilder();
    var headerParsed = false;
    var headerLen = 0;
    Map<String, dynamic>? header;
    var bodyStart = 4;

    try {
      await for (final chunk in socket) {
        buffer.add(chunk);
        var bytes = buffer.toBytes();
        if (!headerParsed) {
          if (bytes.length < 4) continue;
          headerLen = ByteData.sublistView(Uint8List.fromList(bytes.sublist(0, 4)))
              .getUint32(0, Endian.big);
          if (headerLen > maxHeaderSize || headerLen == 0) {
            socket.destroy();
            return;
          }
          if (bytes.length < 4 + headerLen) continue;
          final headerBytes = Uint8List.fromList(bytes.sublist(4, 4 + headerLen));
          header = jsonDecode(utf8.decode(headerBytes)) as Map<String, dynamic>;
          bodyStart = 4 + headerLen;
          if (header['magic'] != fileMagic) {
            socket.destroy();
            return;
          }
          final size = (header['size'] as num?)?.toInt() ?? -1;
          if (size < 0 || size > maxFileBytes) {
            socket.destroy();
            return;
          }
          headerParsed = true;
        }
        bytes = buffer.toBytes();
        final size = (header!['size'] as num).toInt();
        if (bytes.length - bodyStart >= size) {
          final fileBytes =
              Uint8List.fromList(bytes.sublist(bodyStart, bodyStart + size));
          final hash = sha256Hex(fileBytes);
          final claimedHash = (header['file_hash'] as String?)?.toLowerCase() ?? '';
          if (hash != claimedHash) {
            socket.destroy();
            return;
          }
          final bareName = validateBareFileName(header['filename'] as String);
          final fromIp = socket.remoteAddress.address;
          final fromId = header['from_id'] as String?;
          String peerName = fromIp;
          if (fromId != null && _peers.containsKey(fromId)) {
            peerName = _peers[fromId]!.name;
          } else {
            for (final p in _peers.values) {
              if (p.ip == fromIp) {
                peerName = p.name;
                break;
              }
            }
          }
          _incomingController.add(IncomingTransfer(
            id: _nextIncomingId++,
            bareName: bareName,
            bytes: fileBytes,
            fileHash: hash,
            lastSentHash: header['last_sent_hash'] as String?,
            peerName: peerName,
            fromIp: fromIp,
          ));
          await socket.close();
          return;
        }
      }
    } catch (_) {
      socket.destroy();
    }
  }

  /// Sends a file to a peer (or any ip:port). Returns null on success or error string.
  Future<String?> sendFile(
    String bareName,
    List<int> bytes, {
    required String host,
    required int port,
  }) async {
    Socket? socket;
    try {
      final clean = validateBareFileName(bareName);
      final fileHash = sha256Hex(bytes);
      final lastSentHash = await settings.getLastSentHash(clean);
      final header = utf8.encode(jsonEncode({
        'magic': fileMagic,
        'filename': clean,
        'size': bytes.length,
        'file_hash': fileHash,
        'last_sent_hash': lastSentHash,
        'from_id': deviceId,
      }));
      final headerLenBytes = ByteData(4)..setUint32(0, header.length, Endian.big);

      socket = await Socket.connect(host, port, timeout: const Duration(seconds: 10));
      socket.add(headerLenBytes.buffer.asUint8List());
      socket.add(header);
      socket.add(bytes);
      await socket.flush().timeout(const Duration(seconds: 15));
      await socket.close().timeout(const Duration(seconds: 5));

      await settings.setLastSentHash(clean, fileHash);
      return null;
    } catch (e) {
      socket?.destroy();
      return e.toString();
    }
  }

  Future<String?> sendToPeer(String bareName, List<int> bytes, SyncPeer peer) =>
      sendFile(bareName, bytes, host: peer.ip, port: peer.port);

  Future<void> restart({
    int? newTcpPort,
    String? newDeviceName,
    int? newDiscoveryPort,
  }) async {
    await stop();
    if (newTcpPort != null) tcpPort = newTcpPort;
    if (newDeviceName != null) deviceName = newDeviceName;
    if (newDiscoveryPort != null) discoveryPort = newDiscoveryPort;
    await start();
  }

  Future<void> stop() async {
    _running = false;
    _beaconTimer?.cancel();
    _pruneTimer?.cancel();
    _beaconTimer = null;
    _pruneTimer = null;
    _udp?.close();
    _udp = null;
    await _tcpServer?.close();
    _tcpServer = null;
    _peers.clear();
    _emitPeers();
    try {
      await onReleaseLocks?.call();
    } catch (_) {}
  }

  Future<void> dispose() async {
    await stop();
    await _peersController.close();
    await _incomingController.close();
  }
}
