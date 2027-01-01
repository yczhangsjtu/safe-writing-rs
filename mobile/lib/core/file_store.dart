import 'dart:io';
import 'dart:typed_data';

import 'package:path_provider/path_provider.dart';

import 'safe_crypto.dart';

class FileStoreException implements Exception {
  final String message;
  FileStoreException(this.message);

  @override
  String toString() => message;
}

String validateBareFileName(String input) {
  var name = input.trim();
  if (name.endsWith('.safe')) {
    name = name.substring(0, name.length - 5).trim();
  }
  if (name.isEmpty ||
      name == '.' ||
      name == '..' ||
      name.contains('..') ||
      name.contains('/') ||
      name.contains('\\') ||
      name.contains('\u0000')) {
    throw FileStoreException('无效的文件名: $input');
  }
  return name;
}

class FileStore {
  final Future<Directory> Function() _dirProvider;

  FileStore({Directory? baseDir})
      : _dirProvider = baseDir != null
            ? (() async => baseDir)
            : _defaultDirProvider;

  static Future<Directory> _defaultDirProvider() async {
    final docs = await getApplicationDocumentsDirectory();
    final dir = Directory('${docs.path}/notebooks');
    if (!dir.existsSync()) dir.createSync(recursive: true);
    return dir;
  }

  Future<Directory> _dir() async {
    final dir = await _dirProvider();
    if (!dir.existsSync()) dir.createSync(recursive: true);
    return dir;
  }

  String filePathIn(Directory dir, String bareName) =>
      '${dir.path}/${validateBareFileName(bareName)}.safe';

  Future<String> pathFor(String bareName) async =>
      filePathIn(await _dir(), bareName);

  Future<List<String>> listFiles() async {
    final dir = await _dir();
    final entries = await dir.list().toList();
    final names = <String>[];
    for (final e in entries) {
      if (e is File && e.path.endsWith('.safe')) {
        final base = e.uri.pathSegments.last;
        names.add(base.substring(0, base.length - 5));
      }
    }
    names.sort();
    return names;
  }

  Future<bool> exists(String bareName) async {
    final clean = validateBareFileName(bareName);
    final f = File(await pathFor(clean));
    return f.exists();
  }

  Future<String?> readEncrypted(String bareName) async {
    final f = File(await pathFor(bareName));
    if (!await f.exists()) return null;
    return f.readAsString();
  }

  Future<List<int>> readEncryptedBytes(String bareName) async {
    final f = File(await pathFor(bareName));
    return f.readAsBytes();
  }

  Future<String?> fileHash(String bareName) async {
    final bytes = await readEncryptedBytes(bareName);
    return sha256Hex(bytes);
  }

  Future<void> writeEncrypted(String bareName, String content) async {
    final clean = validateBareFileName(bareName);
    final path = await pathFor(clean);
    final tmp = File('$path.tmp');
    await tmp.writeAsString(content, flush: true);
    await tmp.rename(path);
  }

  Future<void> writeRawBytes(String bareName, List<int> bytes) async {
    final clean = validateBareFileName(bareName);
    final path = await pathFor(clean);
    final tmp = File('$path.tmp');
    await tmp.writeAsBytes(bytes, flush: true);
    await tmp.rename(path);
  }

  Future<void> deleteFile(String bareName) async {
    final f = File(await pathFor(bareName));
    if (await f.exists()) await f.delete();
  }

  Future<String> uniqueAlternativeName(String bareName) async {
    final clean = validateBareFileName(bareName);
    if (!await exists(clean)) return clean;
    var i = 1;
    while (await exists('$clean ($i)')) {
      i++;
    }
    return '$clean ($i)';
  }

  Future<Uint8List> readImageFileAsBytes(String path) => File(path).readAsBytes();
}
