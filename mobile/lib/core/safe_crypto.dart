import 'dart:convert';
import 'dart:math';
import 'dart:typed_data';

import 'package:crypto/crypto.dart' as crypto;
import 'package:pointycastle/api.dart';
import 'package:pointycastle/block/aes.dart';
import 'package:pointycastle/block/modes/cbc.dart';
import 'package:pointycastle/digests/sha256.dart';
import 'package:pointycastle/key_derivators/api.dart';
import 'package:pointycastle/key_derivators/pbkdf2.dart';
import 'package:pointycastle/macs/hmac.dart';
import 'package:pointycastle/paddings/pkcs7.dart';
import 'package:pointycastle/padded_block_cipher/padded_block_cipher_impl.dart';

class SafeCryptoException implements Exception {
  final String message;
  SafeCryptoException(this.message);

  @override
  String toString() => message;
}

Uint8List deriveKey(String password) =>
    deriveKeyForSalt(password, 'safe_write', 100, 16);

Uint8List deriveKeyForSalt(String password, String salt, int iterations, int keyLength) {
  final kdf = PBKDF2KeyDerivator(HMac(SHA256Digest(), 64));
  kdf.init(Pbkdf2Parameters(utf8.encode(salt), iterations, keyLength));
  final out = Uint8List(keyLength);
  kdf.deriveKey(Uint8List.fromList(utf8.encode(password)), 0, out, 0);
  return out;
}

Uint8List _hmacSha256(List<int> key, List<int> data) {
  final mac = HMac(SHA256Digest(), 64);
  mac.init(KeyParameter(Uint8List.fromList(key)));
  mac.update(Uint8List.fromList(data), 0, data.length);
  final out = Uint8List(mac.macSize);
  mac.doFinal(out, 0);
  return out;
}

bool _constantTimeEquals(List<int> a, List<int> b) {
  if (a.length != b.length) return false;
  var diff = 0;
  for (var i = 0; i < a.length; i++) {
    diff |= a[i] ^ b[i];
  }
  return diff == 0;
}

/// Encrypts raw plaintext bytes into the exact 3-line base64 format used by
/// `safe-writing-core`: `base64(iv)\nbase64(ciphertext)\nbase64(hmac)` with no trailing newline.
String encryptRawBytes(Uint8List plaintext, String password) {
  final key = deriveKey(password);
  final iv = Uint8List(16);
  final rng = Random.secure();
  for (var i = 0; i < 16; i++) {
    iv[i] = rng.nextInt(256);
  }

  final cipher = PaddedBlockCipherImpl(
    PKCS7Padding(),
    CBCBlockCipher(AESEngine()),
  );
  cipher.init(
    true,
    PaddedBlockCipherParameters(
      ParametersWithIV(KeyParameter(key), iv),
      null,
    ),
  );
  final encrypted = cipher.process(plaintext);
  final mac = _hmacSha256(key, encrypted);

  return '${base64Encode(iv)}\n${base64Encode(encrypted)}\n${base64Encode(mac)}';
}

Uint8List decryptRawBytes(String fileContent, String password) {
  final lines = fileContent.split('\n');
  while (lines.isNotEmpty && lines.last.trim().isEmpty) {
    lines.removeLast();
  }
  if (lines.length < 3) {
    throw SafeCryptoException('加密文件格式无效');
  }
  Uint8List iv;
  Uint8List data;
  Uint8List mac;
  try {
    iv = base64.decode(lines[0].trim());
    data = base64.decode(lines[1].trim());
    mac = base64.decode(lines[2].trim());
  } catch (_) {
    throw SafeCryptoException('加密文件 base64 格式无效');
  }
  final key = deriveKey(password);
  final expectedMac = _hmacSha256(key, data);
  if (!_constantTimeEquals(expectedMac, mac)) {
    throw SafeCryptoException('密码错误或文件已损坏');
  }

  final cipher = PaddedBlockCipherImpl(
    PKCS7Padding(),
    CBCBlockCipher(AESEngine()),
  );
  cipher.init(
    false,
    PaddedBlockCipherParameters(
      ParametersWithIV(KeyParameter(key), iv),
      null,
    ),
  );
  try {
    return cipher.process(data);
  } catch (_) {
    throw SafeCryptoException('解密失败（密码错误或文件损坏）');
  }
}

String sha256Hex(List<int> bytes) => crypto.sha256.convert(bytes).toString();
