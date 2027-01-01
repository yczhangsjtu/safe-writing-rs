import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:safe_writing_mobile/core/app_pin_store.dart';
import 'package:safe_writing_mobile/core/auth_service.dart';
import 'package:safe_writing_mobile/core/credential_store.dart';
import 'package:safe_writing_mobile/core/document_codec.dart';
import 'package:safe_writing_mobile/core/prefs_store.dart';
import 'package:safe_writing_mobile/core/protected_password_vault.dart';

class TrackingStorage extends InMemorySecureStorageBackend {
  int passwordKeyReadCalls = 0;

  @override
  Future<String?> read(String key) async {
    if (key.startsWith('sw_pw_')) passwordKeyReadCalls++;
    return super.read(key);
  }
}

void main() {
  test('saved envelope in Keystore storage has NO plaintext password and cancel-save deletes it completely', () async {
    final storage = TrackingStorage();
    final prefs = InMemoryPrefsStore();
    final credStore = CredentialStore(storage, prefs);
    final bridge = FakeTeeKeyBridge();
    final vault = ProtectedPasswordVault(credentials: credStore, bridge: bridge);

    await vault.savePassword('笔记本A', 'secret-pw-123', '135790');
    expect(await vault.hasPassword('笔记本A'), isTrue);
    final rawStored = storage.store.values.join('\n');
    expect(rawStored.contains('secret-pw-123'), isFalse,
        reason: 'stored record must be ciphertext envelope only, never plaintext password');

    await vault.deletePassword('笔记本A');
    expect(await vault.hasPassword('笔记本A'), isFalse);
    expect(await credStore.readProtectedRecord('笔记本A'), isNull);
    expect(storage.store.isEmpty, isTrue);
    expect(storage.deleteCalls, greaterThanOrEqualTo(2));
    expect(await credStore.savedFilesIndex(), isNot(contains('笔记本A')));
  });

  test('AppPinStore enforces PIN format, stores salted hash only (never plaintext), persists and clears', () async {
    final storage = TrackingStorage();
    final store = AppPinStore(storage, failureDelayMs: 0);

    for (final bad in ['123', '1234567890123', 'abcd', '12a45', '']) {
      expect(AppPinStore.isValidPinFormat(bad), isFalse);
      await expectLater(() => store.setPin(bad), throwsArgumentError);
    }
    expect(AppPinStore.isValidPinFormat('1234'), isTrue);
    expect(AppPinStore.isValidPinFormat('123456789012'), isTrue);

    await store.setPin('853219');
    expect(await store.hasPin(), isTrue);
    expect(storage.store.values.join('\n').contains('853219'), isFalse);
    expect(await store.verifyPin('853219'), isTrue);
    expect(await store.verifyPin('853218'), isFalse);

    final reloaded = AppPinStore(storage, failureDelayMs: 0);
    expect(await reloaded.verifyPin('853219'), isTrue);
    await store.clearPin();
    expect(await store.hasPin(), isFalse);
  });

  test('after fingerprint passes but before PIN, file password plaintext does not exist in memory or storage', () async {
    final storage = TrackingStorage();
    final credStore = CredentialStore(storage, InMemoryPrefsStore());
    final bridge = FakeTeeKeyBridge();
    final vault = ProtectedPasswordVault(credentials: credStore, bridge: bridge);
    const pw = 'chat密码456';
    await vault.savePassword('聊天本', pw, '135790');

    final pending = await vault.startUnlock('聊天本');
    expect(pending, isNotNull, reason: 'fingerprint passed so pending state exists');
    // Password is still GCM-encrypted under S_tee+K_pin; takePassword returns null before PIN success.
    expect(pending!.takePassword(), isNull);
    expect(storage.store.values.join('\n').contains(pw), isFalse);

    // Wrong PIN cannot derive K_combined -> GCM auth tag fails -> takePassword still null.
    final wrongRes = await pending.tryPin('000000');
    expect(wrongRes.ok, isFalse);
    expect(pending.takePassword(), isNull);
    pending.dispose();
    expect(pending.isDisposed, isTrue);
  });

  test('unlocker: fingerprint must pass before PIN dialog, both must pass before decrypt, 5 wrong PINs lock out', () async {
    final storage = TrackingStorage();
    final credStore = CredentialStore(storage, InMemoryPrefsStore());
    final bridge = FakeTeeKeyBridge();
    final vault = ProtectedPasswordVault(credentials: credStore, bridge: bridge);
    final rustChat = File('test/fixtures/rust_chat.safe').readAsStringSync();
    await vault.savePassword('聊天本', 'chat密码456', '135790');
    bridge.allowFingerprint = false;

    var pinDialogCalls = 0;
    Future<bool> dialogAlwaysOk(Future<bool> Function(String) verify, {String? title, String? subtitle}) async {
      pinDialogCalls++;
      return verify('135790');
    }

    // 1. Fingerprint fails -> PIN dialog never shown, no password returned.
    final unlocker = SavedPasswordUnlocker(vault, dialogAlwaysOk);
    var out = await unlocker.unlock(bareName: '聊天本', encryptedFileContent: rustChat);
    expect(out.unlocked, isFalse);
    expect(out.cancelled, isTrue);
    expect(pinDialogCalls, 0);
    expect(bridge.fingerprintCalls, greaterThan(0));

    // 2. Fingerprint ok + user cancels PIN dialog -> no password, stays locked.
    bridge.allowFingerprint = true;
    pinDialogCalls = 0;
    final cancelUnlocker = SavedPasswordUnlocker(
      vault,
      (verify, {title, subtitle}) async {
        pinDialogCalls++;
        return false;
      },
    );
    out = await cancelUnlocker.unlock(bareName: '聊天本', encryptedFileContent: rustChat);
    expect(out.unlocked, isFalse);
    expect(out.cancelled, isTrue);
    expect(pinDialogCalls, 1);

    // 3. Fingerprint ok + wrong PIN -> GCM tag rejects -> no password.
    pinDialogCalls = 0;
    final wrongUnlocker = SavedPasswordUnlocker(
      vault,
      (verify, {title, subtitle}) async {
        pinDialogCalls++;
        return verify('999999');
      },
    );
    out = await wrongUnlocker.unlock(bareName: '聊天本', encryptedFileContent: rustChat);
    expect(out.unlocked, isFalse);
    expect(out.password, isNull);
    expect(pinDialogCalls, 1);

    // 4. Fingerprint ok + correct PIN -> decrypts fixture.
    final okUnlocker = SavedPasswordUnlocker(
      vault,
      (verify, {title, subtitle}) => verify('135790'),
    );
    out = await okUnlocker.unlock(bareName: '聊天本', encryptedFileContent: rustChat);
    expect(out.unlocked, isTrue, reason: out.errorMessage);
    expect(out.document!.mode, DocMode.chat);
    expect(out.document!.messages.length, 2);

    // 5. 5 consecutive wrong PIN attempts -> locked out, native share wiped even if dialog retries.
    var tries = 0;
    final lockoutUnlocker = SavedPasswordUnlocker(
      vault,
      (verify, {title, subtitle}) async {
        try {
          for (var i = 0; i < 6; i++) {
            tries++;
            final ok = await verify('000000');
            if (ok) return true;
          }
        } on PinLockedOutException {
          return false;
        }
        return false;
      },
    );
    out = await lockoutUnlocker.unlock(bareName: '聊天本', encryptedFileContent: rustChat);
    expect(out.unlocked, isFalse);
    expect(out.errorMessage, contains('连续输错'));
    expect(tries, 5, reason: '5th wrong PIN throws lockout immediately and wipes TEE share');
  });

  test('unavailable fingerprint never falls back to PIN-only unlock', () async {
    final storage = TrackingStorage();
    final credStore = CredentialStore(storage, InMemoryPrefsStore());
    final bridge = FakeTeeKeyBridge();
    final vault = ProtectedPasswordVault(credentials: credStore, bridge: bridge);
    await vault.savePassword('art', 'pw', '246810');
    bridge.throwUnavailable = true;

    var pinCalled = false;
    final unlocker = SavedPasswordUnlocker(vault, (verify, {title, subtitle}) async {
      pinCalled = true;
      return true;
    });
    final out = await unlocker.unlock(bareName: 'art', encryptedFileContent: 'bad');
    expect(out.unlocked, isFalse);
    expect(pinCalled, isFalse);
  });

  test('stale saved envelope after remote password change is deleted from storage', () async {
    final storage = TrackingStorage();
    final credStore = CredentialStore(storage, InMemoryPrefsStore());
    final bridge = FakeTeeKeyBridge();
    final vault = ProtectedPasswordVault(credentials: credStore, bridge: bridge);
    await vault.savePassword('art', 'old-password', '246810');

    final wrongFile = File('test/fixtures/rust_chat.safe').readAsStringSync();
    final unlocker = SavedPasswordUnlocker(
      vault,
      (verify, {title, subtitle}) => verify('246810'),
    );
    final out = await unlocker.unlock(bareName: 'art', encryptedFileContent: wrongFile);
    expect(out.unlocked, isFalse);
    expect(out.errorMessage, contains('密码已变更'));
    expect(await vault.hasPassword('art'), isFalse);
  });
}
