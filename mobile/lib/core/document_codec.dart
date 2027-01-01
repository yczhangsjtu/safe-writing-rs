import 'dart:convert';
import 'dart:typed_data';

import 'safe_crypto.dart';

enum DocMode { article, chat }

/// Matches desktop SafeWritingView.timestamp_title(): local "yyyy-MM-dd HH:mm:ss".
String timestampPassageTitle([DateTime? now]) {
  final d = now ?? DateTime.now();
  String two(int v) => v.toString().padLeft(2, '0');
  return '${d.year.toString().padLeft(4, '0')}-${two(d.month)}-${two(d.day)} '
      '${two(d.hour)}:${two(d.minute)}:${two(d.second)}';
}

class PassageData {
  final int id;
  String title;
  String content;

  PassageData({required this.id, required this.title, required this.content});
}

class ChatMsgData {
  final int id;
  final int timestamp;
  String content;

  ChatMsgData({required this.id, required this.timestamp, required this.content});
}

class SafeDocument {
  DocMode mode;
  int nextId;
  List<PassageData> passages;
  List<ChatMsgData> messages;
  List<Uint8List> images;

  SafeDocument({
    required this.mode,
    this.nextId = 0,
    List<PassageData>? passages,
    List<ChatMsgData>? messages,
    List<Uint8List>? images,
  })  : passages = passages ?? <PassageData>[],
        messages = messages ?? <ChatMsgData>[],
        images = images ?? <Uint8List>[];

  factory SafeDocument.article({List<PassageData>? passages}) =>
      SafeDocument(mode: DocMode.article, passages: passages);

  factory SafeDocument.chat({List<ChatMsgData>? messages, int nextId = 0}) =>
      SafeDocument(mode: DocMode.chat, messages: messages, nextId: nextId);

  Map<String, Uint8List> get imagesByDigest {
    final map = <String, Uint8List>{};
    for (final bytes in images) {
      map[sha256Hex(bytes)] = bytes;
    }
    return map;
  }
}

const int _imageSep = 0x88;
const String _chatMagic = ':CHAT_V1:';
const String _fontSizeTail = ':FontSize=24';

String _b64(List<int> bytes) => base64Encode(bytes);
List<int> _unb64(String s) => base64.decode(s);

List<int> encodeDocumentBytes(SafeDocument doc) {
  final String textData;
  if (doc.mode == DocMode.chat) {
    final wire = <String, dynamic>{
      'next_id': doc.nextId,
      'messages': doc.messages
          .map((m) => <String, dynamic>{
                'id': m.id,
                'timestamp': m.timestamp,
                'content': m.content,
              })
          .toList(),
    };
    final jsonBytes = utf8.encode(jsonEncode(wire));
    textData = '$_chatMagic${_b64(jsonBytes)}$_fontSizeTail';
  } else {
    final passagesData =
        doc.passages.map((p) => '${_b64(utf8.encode(p.title))}-${_b64(utf8.encode(p.content))}').join('|');
    textData = '$passagesData$_fontSizeTail';
  }

  final textBytes = utf8.encode(textData);
  if (doc.images.isEmpty) {
    return textBytes;
  }
  final builder = BytesBuilder();
  builder.add(textBytes);
  builder.addByte(_imageSep);
  final bb = ByteData(4);
  bb.setUint32(0, doc.images.length, Endian.little);
  builder.add(bb.buffer.asUint8List());
  for (final img in doc.images) {
    final lenData = ByteData(4);
    lenData.setUint32(0, img.length, Endian.little);
    builder.add(lenData.buffer.asUint8List());
    builder.add(img);
  }
  return builder.toBytes();
}

SafeDocument decodeDocumentBytes(Uint8List raw) {
  var textEnd = raw.length;
  var imageStart = -1;
  for (var i = 0; i < raw.length; i++) {
    if (raw[i] == _imageSep) {
      textEnd = i;
      imageStart = i + 1;
      break;
    }
  }
  final textBytes = raw.sublist(0, textEnd);
  final images = <Uint8List>[];
  if (imageStart >= 0 && imageStart < raw.length) {
    final tail = raw.sublist(imageStart);
    if (tail.length < 4) {
      throw SafeCryptoException('图片块格式无效');
    }
    final bd = ByteData.sublistView(tail);
    final count = bd.getUint32(0, Endian.little);
    var offset = 4;
    for (var i = 0; i < count; i++) {
      if (offset + 4 > tail.length) {
        throw SafeCryptoException('图片块长度越界');
      }
      final len = bd.getUint32(offset, Endian.little);
      offset += 4;
      if (offset + len > tail.length) {
        throw SafeCryptoException('图片数据不完整');
      }
      images.add(Uint8List.fromList(tail.sublist(offset, offset + len)));
      offset += len;
    }
  }

  final text = utf8.decode(textBytes);
  if (text.startsWith(_chatMagic)) {
    final rest = text.substring(_chatMagic.length);
    final b64Part = _stripTrailingMarkers(rest);
    List<int> jsonBytes;
    try {
      jsonBytes = _unb64(b64Part);
    } catch (_) {
      throw SafeCryptoException('聊天内容编码损坏');
    }
    final decoded = jsonDecode(utf8.decode(jsonBytes)) as Map<String, dynamic>;
    final nextId = (decoded['next_id'] as num?)?.toInt() ?? 0;
    final rawMsgs = (decoded['messages'] as List<dynamic>?) ?? const [];
    final messages = <ChatMsgData>[
      for (final item in rawMsgs)
        ChatMsgData(
          id: (item['id'] as num).toInt(),
          timestamp: (item['timestamp'] as num).toInt(),
          content: (item['content'] as String?) ?? '',
        ),
    ];
    return SafeDocument(
      mode: DocMode.chat,
      nextId: nextId,
      messages: messages,
      images: images,
    );
  }

  final passagesText = _stripTrailingMarkers(text);
  final passages = <PassageData>[];
  if (passagesText.isNotEmpty) {
    final segments = passagesText.split('|');
    for (var i = 0; i < segments.length; i++) {
      final parts = segments[i].split('-');
      if (parts.length < 2) {
        throw SafeCryptoException('文章章节格式无效');
      }
      final title = utf8.decode(_unb64(parts[0]));
      final content = utf8.decode(_unb64(parts[1]));
      passages.add(PassageData(id: i, title: title, content: content));
    }
  }
  return SafeDocument(
    mode: DocMode.article,
    nextId: passages.length,
    passages: passages,
    images: images,
  );
}

String _stripTrailingMarkers(String s) {
  var end = s.length;
  for (final marker in [':WORKSPACE', ':SESSION', ':FontSize=']) {
    final idx = s.indexOf(marker);
    if (idx >= 0 && idx < end) end = idx;
  }
  return s.substring(0, end);
}

String encryptSafeDocument(SafeDocument doc, String password) {
  return encryptRawBytes(Uint8List.fromList(encodeDocumentBytes(doc)), password);
}

SafeDocument decryptSafeDocument(String fileContent, String password) {
  return decodeDocumentBytes(decryptRawBytes(fileContent, password));
}
