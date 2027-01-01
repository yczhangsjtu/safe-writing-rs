import 'dart:convert';
import 'dart:math';

import 'device_nickname.dart';
import 'prefs_store.dart';

const int defaultSyncPort = 47391;
const int defaultDiscoveryPort = 47392;

class ReadPosition {
  final int passageIndex;
  final double offset;
  final double fraction;

  ReadPosition({
    required this.passageIndex,
    required this.offset,
    required this.fraction,
  });

  Map<String, dynamic> toJson() => {
    'passage': passageIndex,
    'offset': offset,
    'fraction': fraction,
  };
}

class EditPosition {
  final int passageIndex;
  final int selectionStart;
  final int selectionEnd;

  EditPosition({
    required this.passageIndex,
    required this.selectionStart,
    required this.selectionEnd,
  });

  Map<String, dynamic> toJson() => {
    'passage': passageIndex,
    'selStart': selectionStart,
    'selEnd': selectionEnd,
  };
}

class SettingsStore {
  final PrefsStore _prefs;
  SettingsStore(this._prefs);

  String _safeKey(String bareName) =>
      base64Url.encode(utf8.encode(bareName)).replaceAll('=', '');

  Future<ReadPosition?> loadReadPosition(String bareName) async {
    final raw = await _prefs.getString('read_pos_${_safeKey(bareName)}');
    if (raw == null) return null;
    final m = jsonDecode(raw) as Map<String, dynamic>;
    return ReadPosition(
      passageIndex: (m['passage'] as num?)?.toInt() ?? 0,
      offset: (m['offset'] as num?)?.toDouble() ?? 0.0,
      fraction: (m['fraction'] as num?)?.toDouble() ?? 0.0,
    );
  }

  Future<void> saveReadPosition(String bareName, ReadPosition pos) => _prefs
      .setString('read_pos_${_safeKey(bareName)}', jsonEncode(pos.toJson()));

  Future<EditPosition?> loadEditPosition(String bareName) async {
    final raw = await _prefs.getString('edit_pos_${_safeKey(bareName)}');
    if (raw == null) return null;
    final m = jsonDecode(raw) as Map<String, dynamic>;
    return EditPosition(
      passageIndex: (m['passage'] as num?)?.toInt() ?? 0,
      selectionStart: (m['selStart'] as num?)?.toInt() ?? 0,
      selectionEnd: (m['selEnd'] as num?)?.toInt() ?? 0,
    );
  }

  Future<void> saveEditPosition(String bareName, EditPosition pos) => _prefs
      .setString('edit_pos_${_safeKey(bareName)}', jsonEncode(pos.toJson()));

  Future<Map<String, String>> loadLastSentHashMap() async {
    final raw = await _prefs.getString('last_sent_hashes');
    if (raw == null) return <String, String>{};
    final m = jsonDecode(raw) as Map<String, dynamic>;
    return m.map((k, v) => MapEntry(k, v.toString()));
  }

  Future<String?> getLastSentHash(String bareName) async =>
      (await loadLastSentHashMap())[bareName];

  Future<void> setLastSentHash(String bareName, String hash) async {
    final map = await loadLastSentHashMap();
    map[bareName] = hash;
    await _prefs.setString('last_sent_hashes', jsonEncode(map));
  }

  Future<int> getSyncPort() async =>
      (await _prefs.getInt('sync_port')) ?? defaultSyncPort;

  Future<bool> getConfirmReceiveFiles() async =>
      ((await _prefs.getInt('confirm_receive_files')) ?? 0) == 1;

  Future<void> setConfirmReceiveFiles(bool v) =>
      _prefs.setInt('confirm_receive_files', v ? 1 : 0);

  Future<void> setSyncPort(int port) => _prefs.setInt('sync_port', port);

  Future<String> getThemeMode() async =>
      (await _prefs.getString('theme_mode')) ?? 'system';

  Future<void> setThemeMode(String mode) =>
      _prefs.setString('theme_mode', mode);

  Future<String?> getSyncName() => _prefs.getString('sync_name');

  Future<void> setSyncName(String name) => _prefs.setString('sync_name', name);

  Future<String> getOrCreateSyncName() async {
    final existing = (await getSyncName())?.trim() ?? '';
    final isLegacyLongRandom = RegExp(r'^设备\s+[0-9a-fA-F]{16,}$')
        .hasMatch(existing);
    if (existing.isNotEmpty && !isLegacyLongRandom) return existing;
    final nick = randomDeviceNickname();
    await setSyncName(nick);
    return nick;
  }

  Future<String> getOrCreateDeviceId() async {
    final existing = await _prefs.getString('sync_device_id');
    if (existing != null && existing.isNotEmpty) return existing;
    final rng = Random.secure();
    final bytes = List<int>.generate(16, (_) => rng.nextInt(256));
    final id = bytes.map((b) => b.toRadixString(16).padLeft(2, '0')).join();
    await _prefs.setString('sync_device_id', id);
    return id;
  }
}
