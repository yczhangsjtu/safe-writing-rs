import 'protected_password_vault.dart';
import 'document_codec.dart';
import 'safe_crypto.dart';

class AuthPromptCancelled implements Exception {}

class UnlockSavedOutcome {
  final bool unlocked;
  final bool cancelled;
  final String? errorMessage;
  final SafeDocument? document;
  final String? password;

  UnlockSavedOutcome._({
    required this.unlocked,
    required this.cancelled,
    this.errorMessage,
    this.document,
    this.password,
  });

  factory UnlockSavedOutcome.ok(SafeDocument doc, String password) =>
      UnlockSavedOutcome._(
        unlocked: true,
        cancelled: false,
        document: doc,
        password: password,
      );
  factory UnlockSavedOutcome.canceled() =>
      UnlockSavedOutcome._(unlocked: false, cancelled: true);
  factory UnlockSavedOutcome.fail(String message) => UnlockSavedOutcome._(
      unlocked: false, cancelled: false, errorMessage: message);
}

typedef AppPinVerifyDialogFn = Future<bool> Function(
  Future<bool> Function(String pin) verify, {
  String? title,
  String? subtitle,
});

/// Step 1: system BiometricPrompt unlocks hardware Keystore TEE share S_tee inside native bridge.
/// Step 2: App PIN derives K_pin; only GCM tag success reconstructs file password P in memory.
class SavedPasswordUnlocker {
  final ProtectedPasswordVault vault;
  final AppPinVerifyDialogFn showPinVerifyDialog;

  SavedPasswordUnlocker(this.vault, this.showPinVerifyDialog);

  Future<UnlockSavedOutcome> unlock({
    required String bareName,
    required String encryptedFileContent,
  }) async {
    PendingPasswordUnlock? pending;
    try {
      pending = await vault.startUnlock(bareName);
    } on TeeBridgeException catch (e) {
      if (e.code == 'key_invalidated') {
        await vault.deletePassword(bareName);
        return UnlockSavedOutcome.fail('生物识别密钥已失效，请重新保存密码');
      }
      if (e.code == 'not_available') {
        return UnlockSavedOutcome.fail('设备指纹不可用或未录入指纹，无法完成第 1 步指纹验证。');
      }
      return UnlockSavedOutcome.fail('指纹密钥解锁失败: ${e.message}');
    } catch (e) {
      return UnlockSavedOutcome.fail('解锁准备失败: $e');
    }

    if (pending == null) return UnlockSavedOutcome.canceled();

    var lockedOut = false;
    bool pinOk = false;
    try {
      pinOk = await showPinVerifyDialog(
        (pin) async {
          final r = await pending!.tryPin(pin);
          if (r.lockedOut) {
            lockedOut = true;
            throw PinLockedOutException();
          }
          return r.ok;
        },
        title: '应用 PIN 验证',
        subtitle: '第 2 步 / 共 2 步：输入应用 PIN',
      );
      final password = pinOk ? pending.takePassword() : null;
      pending.dispose();
      pending = null;

      if (!pinOk || password == null) {
        if (lockedOut) {
          return UnlockSavedOutcome.fail('应用 PIN 连续输错次数过多，请重新验证指纹后再试');
        }
        return UnlockSavedOutcome.canceled();
      }

      try {
        final doc = decryptSafeDocument(encryptedFileContent, password);
        return UnlockSavedOutcome.ok(doc, password);
      } on SafeCryptoException {
        await vault.deletePassword(bareName);
        return UnlockSavedOutcome.fail('笔记本密码已变更，已清除本机保存的旧密码，请重新输入。');
      }
    } finally {
      pending?.dispose();
    }
  }
}
