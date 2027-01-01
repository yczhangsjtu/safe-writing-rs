import 'package:shared_preferences/shared_preferences.dart';

abstract class PrefsStore {
  Future<String?> getString(String key);
  Future<int?> getInt(String key);
  Future<List<String>?> getStringList(String key);
  Future<void> setString(String key, String value);
  Future<void> setInt(String key, int value);
  Future<void> setStringList(String key, List<String> value);
}

class SharedPrefsStore implements PrefsStore {
  final SharedPreferences _prefs;
  SharedPrefsStore(this._prefs);

  static Future<SharedPrefsStore> create() async {
    return SharedPrefsStore(await SharedPreferences.getInstance());
  }

  @override
  Future<String?> getString(String key) async => _prefs.getString(key);

  @override
  Future<int?> getInt(String key) async => _prefs.getInt(key);

  @override
  Future<List<String>?> getStringList(String key) async => _prefs.getStringList(key);

  @override
  Future<void> setString(String key, String value) async {
    await _prefs.setString(key, value);
  }

  @override
  Future<void> setInt(String key, int value) async {
    await _prefs.setInt(key, value);
  }

  @override
  Future<void> setStringList(String key, List<String> value) async {
    await _prefs.setStringList(key, value);
  }
}

class InMemoryPrefsStore implements PrefsStore {
  final Map<String, Object> data;
  InMemoryPrefsStore([Map<String, Object>? initial]) : data = Map.from(initial ?? {});

  @override
  Future<String?> getString(String key) async => data[key] as String?;

  @override
  Future<int?> getInt(String key) async => data[key] as int?;

  @override
  Future<List<String>?> getStringList(String key) async =>
      (data[key] as List<String>?)?.toList();

  @override
  Future<void> setString(String key, String value) async {
    data[key] = value;
  }

  @override
  Future<void> setInt(String key, int value) async {
    data[key] = value;
  }

  @override
  Future<void> setStringList(String key, List<String> value) async {
    data[key] = List<String>.from(value);
  }
}
