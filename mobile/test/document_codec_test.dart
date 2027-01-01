import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:safe_writing_mobile/core/document_codec.dart';
import 'package:safe_writing_mobile/core/safe_crypto.dart';

void main() {
  test('RFC 7914 / PBKDF2-SHA256 known vector matches deriveKey', () {
    // PBKDF2-HMAC-SHA256(password="password", salt="salt", iterations=1, dkLen=16)
    final out = deriveKeyForSalt('password', 'salt', 1, 16);
    expect(
      out.map((b) => b.toRadixString(16).padLeft(2, '0')).join(),
      '120fb6cffcf8b32c43e7225256c4f837',
    );
  });

  test('decrypt Rust-generated article and chat fixtures and roundtrip in Dart', () {
    final artText = File('test/fixtures/rust_article.safe').readAsStringSync();
    final art = decryptSafeDocument(artText, '桌面测试pw!');
    expect(art.mode, DocMode.article);
    expect(art.passages.length, 2);
    expect(art.passages[0].title, '第一章 雾夜');
    expect(art.passages[0].content, contains('**粗体**'));
    expect(art.images.length, 1);

    // Roundtrip encode + encrypt + decrypt in Dart: bytes & fields preserved.
    final reEnc = encryptSafeDocument(art, '桌面测试pw!');
    final artBack = decryptSafeDocument(reEnc, '桌面测试pw!');
    expect(artBack.passages[0].content, art.passages[0].content);
    expect(artBack.images.length, 1);
    expect(sha256Hex(artBack.images[0]), sha256Hex(art.images[0]));

    final chatText = File('test/fixtures/rust_chat.safe').readAsStringSync();
    final chat = decryptSafeDocument(chatText, 'chat密码456');
    expect(chat.mode, DocMode.chat);
    expect(chat.messages.length, 2);
    expect(chat.nextId, 14);
    expect(chat.messages[1].timestamp, 1767225660);

    final chatBack =
        decryptSafeDocument(encryptSafeDocument(chat, 'chat密码456'), 'chat密码456');
    expect(chatBack.messages.map((m) => m.content).toList(),
        chat.messages.map((m) => m.content).toList());
    expect(chatBack.nextId, 14);
  });

  test('wrong password fails HMAC before decrypt and legacy article defaults to article', () {
    final chatText = File('test/fixtures/rust_chat.safe').readAsStringSync();
    expect(() => decryptSafeDocument(chatText, 'wrong-pw'),
        throwsA(isA<SafeCryptoException>()));

    // Build legacy plaintext without :FontSize= and with :WORKSPACE marker.
    final legacyPlain = Uint8List.fromList('aGVsbG8=-d29ybGQ=:FontSize=24'.codeUnits);
    // Base64 of "hello-world": aGVsbG8td29ybGQ=
    final legacyEnc = encryptRawBytes(legacyPlain, 'pw');
    final doc = decryptSafeDocument(legacyEnc, 'pw');
    expect(doc.mode, DocMode.article);
    expect(doc.passages.length, 1);
    expect(doc.passages[0].title, 'hello');
    expect(doc.passages[0].content, 'world');
  });
}
