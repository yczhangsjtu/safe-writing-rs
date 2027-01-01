import 'dart:io';
import 'dart:typed_data';

import 'package:safe_writing_mobile/core/document_codec.dart';

void main() {
  final root = Directory.current;
  final fixturesDir = Directory('${root.path}/../crates/core/tests/fixtures');
  fixturesDir.createSync(recursive: true);

  final png = Uint8List.fromList(
      [137, 80, 78, 71, 13, 10, 26, 10, 0, 17, 34, 51, 68, 85, 102]);

  final art = SafeDocument(
    mode: DocMode.article,
    nextId: 2,
    passages: [
      PassageData(id: 0, title: '第一篇', content: '# 标题\n\nDart 加密的文章正文 **粗体**。'),
      PassageData(id: 1, title: '第二篇', content: '另一段文字 ![图](${'0' * 64})'),
    ],
    images: [png],
  );
  File('${fixturesDir.path}/dart_article.safe')
      .writeAsStringSync(encryptSafeDocument(art, 'Dart侧密码A'));

  final chat = SafeDocument(
    mode: DocMode.chat,
    nextId: 22,
    messages: [
      ChatMsgData(id: 20, timestamp: 1767230400, content: '你好，来自 Dart 的消息'),
      ChatMsgData(id: 21, timestamp: 1767230500, content: 'Dart 发出的 **Markdown** 消息'),
    ],
  );
  File('${fixturesDir.path}/dart_chat.safe')
      .writeAsStringSync(encryptSafeDocument(chat, 'Dart侧密码B'));

  stdout.writeln('Wrote Dart fixtures to ${fixturesDir.path}');
}
