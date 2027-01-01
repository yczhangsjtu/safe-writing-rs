import 'dart:async';

import 'package:flutter/material.dart'; // ignore: deprecated_member_use
import 'package:flutter/services.dart';

import 'core/app_pin_store.dart';
import 'core/protected_password_vault.dart';
import 'core/auth_service.dart';
import 'core/credential_store.dart';
import 'core/document_codec.dart';
import 'core/file_store.dart';
import 'core/settings_store.dart';
import 'core/safe_crypto.dart';
import 'core/sync_engine.dart';
import 'session/vault_session.dart';
import 'ui/app_pin_dialogs.dart';
import 'ui/incoming_dialog.dart';
import 'ui/receive_request_dialog.dart';

typedef AppPinCollectDialogFn = Future<String?> Function(
  Future<bool> Function(String pin) verify, {
  String? title,
  String? subtitle,
});

class AppController extends ChangeNotifier {
  final FileStore fileStore;
  final CredentialStore credentials;
  final SettingsStore settings;
  final GlobalKey<NavigatorState> navigatorKey = GlobalKey<NavigatorState>();
  final GlobalKey<ScaffoldMessengerState> messengerKey =
      GlobalKey<ScaffoldMessengerState>();

  late final ProtectedPasswordVault passwordVault;
  late final AppPinCollectDialogFn _pinCollectDialog;

  AppController({
    required this.fileStore,
    required this.credentials,
    required this.settings,
    TeeKeyBridge? teeBridge,
    AppPinStore? appPinStore,
    KdfAsyncFn? kdf,
    AppPinVerifyDialogFn? pinVerifyDialog,
    AppPinCollectDialogFn? pinCollectDialog,
  }) : appPinStore =
           appPinStore ?? AppPinStore(credentials.storageBackend, kdf: kdf),
       passwordVault = ProtectedPasswordVault(
         credentials: credentials,
         bridge: teeBridge ?? NativeTeeKeyBridge(),
         kdf: kdf,
       ) {
    unlocker = SavedPasswordUnlocker(
      passwordVault,
      pinVerifyDialog ?? _defaultPinVerifyDialog,
    );
    _pinCollectDialog = pinCollectDialog ?? _defaultPinCollectDialog;
  }

  late final SavedPasswordUnlocker unlocker;
  final AppPinStore appPinStore;

  Future<String?> _defaultPinCollectDialog(
    Future<bool> Function(String pin) verify, {
    String? title,
    String? subtitle,
  }) {
    final ctx = navigatorKey.currentState?.context;
    if (ctx == null || !ctx.mounted) return Future.value(null);
    return showAppPinCollectVerifiedDialog(
      ctx,
      verify: verify,
      title: title,
      subtitle: subtitle,
    );
  }

  void enterReaderMode() {
    _session?.enterReadOnlyAndClearPassword();
  }

  Future<bool> _defaultPinVerifyDialog(
    Future<bool> Function(String pin) verify, {
    String? title,
    String? subtitle,
  }) {
    final ctx = navigatorKey.currentState?.context;
    if (ctx == null || !ctx.mounted) return Future.value(false);
    return showAppPinVerifyDialog(
      ctx,
      verify: verify,
      title: title,
      subtitle: subtitle,
    );
  }

  Future<bool> hasAppPin() => appPinStore.hasPin();

  Future<bool> setupOrChangeAppPin() async {
    final nav = navigatorKey.currentState;
    if (nav == null) return false;
    final alreadySet = await appPinStore.hasPin();
    if (!nav.mounted) return false;
    final ctx = nav.context;
    if (!ctx.mounted) return false;

    if (alreadySet) {
      final okOld = await _defaultPinVerifyDialog(
        appPinStore.verifyPin,
        title: '验证当前应用 PIN',
        subtitle: '输入当前应用 PIN',
      );
      if (!okOld) return false;
    }

    final freshCtx = navigatorKey.currentState?.context;
    if (freshCtx == null || !freshCtx.mounted) return false;
    final newPin = await showAppPinNewPinDialog(
      freshCtx,
      title: alreadySet ? '修改应用 PIN' : '设置应用 PIN',
      subtitle: alreadySet ? '输入新 PIN（4–12 位数字）' : '设置 4–12 位数字 PIN',
    );
    if (newPin == null) return false;
    try {
      await appPinStore.setPin(newPin);
      await passwordVault.clearAllPasswords();
      showToast(alreadySet ? '应用 PIN 已更新' : '应用 PIN 已设置');
      return true;
    } catch (e) {
      showToast('设置应用 PIN 失败: $e', isError: true);
      return false;
    }
  }

  Future<bool> ensureAppPinBeforeSaving() async {
    if (await appPinStore.hasPin()) return true;
    showToast('请先设置应用 PIN');
    return setupOrChangeAppPin();
  }

  VaultSession? _session;
  VaultSession? get session => _session;
  bool get isUnlocked => _session != null && !_session!.isLocked;

  List<String> files = <String>[];
  bool filesLoading = true;

  SyncEngine? _sync;
  SyncEngine? get sync => _sync;

  @visibleForTesting
  void debugAttachSyncEngineForTest(SyncEngine engine) {
    _sync = engine;
    syncRunning = true;
    notifyListeners();
  }

  bool syncRunning = false;
  StreamSubscription<IncomingTransfer>? _incomingSub;
  final List<IncomingTransfer> _incomingQueue = [];
  bool _processingIncoming = false;
  bool confirmReceive = false;
  ThemeMode themeMode = ThemeMode.system;

  static ThemeMode parseThemeMode(String raw) {
    switch (raw) {
      case 'dark':
        return ThemeMode.dark;
      case 'light':
        return ThemeMode.light;
      default:
        return ThemeMode.system;
    }
  }

  static String themeModeStorageValue(ThemeMode mode) {
    switch (mode) {
      case ThemeMode.dark:
        return 'dark';
      case ThemeMode.light:
        return 'light';
      case ThemeMode.system:
        return 'system';
    }
  }

  Future<void> setThemeMode(ThemeMode mode) async {
    if (themeMode == mode) return;
    themeMode = mode;
    await settings.setThemeMode(themeModeStorageValue(mode));
    notifyListeners();
  }

  StreamSubscription<IncomingReceiveRequest>? _receiveReqSub;
  final List<IncomingReceiveRequest> _receiveReqQueue = [];
  bool _processingReceiveReq = false;

  Future<void> initialize({bool startSync = true}) async {
    confirmReceive = await settings.getConfirmReceiveFiles();
    themeMode = parseThemeMode(await settings.getThemeMode());
    await refreshFiles();
    if (startSync) {
      try {
        await ensureSyncStarted();
      } catch (e) {
        showToast('同步服务启动失败: $e');
      }
    }
  }

  Future<void> refreshFiles() async {
    files = await fileStore.listFiles();
    filesLoading = false;
    notifyListeners();
  }

  void showToast(String message, {bool isError = false}) {
    final messenger = messengerKey.currentState;
    if (messenger == null) return;
    messenger.hideCurrentSnackBar();
    messenger.showSnackBar(
      SnackBar(
        content: Text(message),
        backgroundColor: isError ? Colors.red.shade800 : null,
        duration: Duration(seconds: isError ? 4 : 2),
      ),
    );
  }

  Future<bool> hasSavedPassword(String bareName) =>
      credentials.hasSavedPassword(bareName);

  Future<String?> saveOrClearPasswordPreference(
    String bareName,
    String verifiedPassword, {
    required bool savePassword,
  }) async {
    try {
      if (savePassword) {
        if (!await appPinStore.hasPin()) {
          return '保存密码前请先设置应用 PIN（4–12 位数字）';
        }
        final pin = await _pinCollectDialog(
          appPinStore.verifyPin,
          title: '确认应用 PIN',
          subtitle: '确认后需指纹保护保存',
        );
        if (pin == null) return '未确认应用 PIN，密码未保存';
        await passwordVault.savePassword(bareName, verifiedPassword, pin);
      } else {
        // Not saving (or cancelled saving) must guarantee old stored password removed.
        await credentials.deletePassword(bareName);
      }
      return null;
    } catch (e) {
      return e.toString();
    }
  }

  /// Unlocks a file with manually typed password; enforces save/clear preference.
  Future<String?> unlockManually(
    String bareName,
    String password, {
    required bool savePassword,
  }) async {
    try {
      final text = await fileStore.readEncrypted(bareName);
      if (text == null) return '文件不存在';
      final doc = decryptSafeDocument(text, password);
      final prefErr = await saveOrClearPasswordPreference(
        bareName,
        password,
        savePassword: savePassword,
      );
      _adoptSession(bareName, password, doc);
      if (prefErr != null) showToast(prefErr, isError: true);
      return null;
    } on SafeCryptoException catch (e) {
      return e.message;
    } catch (e) {
      return e.toString();
    }
  }

  /// Attempts unlock via saved password protected by fingerprint AND PIN.
  Future<UnlockSavedOutcome> unlockWithSavedCredential(String bareName) async {
    final text = await fileStore.readEncrypted(bareName);
    if (text == null) {
      return UnlockSavedOutcome.fail('文件不存在');
    }
    final outcome = await unlocker.unlock(
      bareName: bareName,
      encryptedFileContent: text,
    );
    if (outcome.unlocked &&
        outcome.document != null &&
        outcome.password != null) {
      _adoptSession(bareName, outcome.password!, outcome.document!);
    }
    return outcome;
  }

  void _adoptSession(String bareName, String password, SafeDocument doc) {
    final old = _session;
    if (old != null) {
      unawaited(old.lockAndSave());
      old.dispose();
    }
    _session = VaultSession(
      bareName: bareName,
      fileStore: fileStore,
      password: password,
      doc: doc,
    );
    notifyListeners();
  }

  /// Screen-off auto-lock: flush snapshot encrypted bytes, wipe memory, pop routes.
  Future<void> lockNow({String? toastMessage}) async {
    final session = _session;
    if (session == null) return;
    _session = null;
    SystemChrome.setEnabledSystemUIMode(SystemUiMode.edgeToEdge);
    final persistFuture = session.lockAndSave();
    session.dispose();
    navigatorKey.currentState?.popUntil((route) => route.isFirst);
    notifyListeners();
    await persistFuture;
    await refreshFiles();
    if (toastMessage != null) showToast(toastMessage);
  }

  Future<void> handleLifecycleState(AppLifecycleState state) async {
    if (state == AppLifecycleState.paused ||
        state == AppLifecycleState.hidden) {
      await lockNow();
    }
  }

  Future<void> ensureSyncStarted() async {
    final port = await settings.getSyncPort();
    final deviceId = await settings.getOrCreateDeviceId();
    final name = await settings.getOrCreateSyncName();

    if (_sync == null) {
      final engine = SyncEngine(
        tcpPort: port,
        discoveryPort: defaultDiscoveryPort,
        deviceName: name,
        deviceId: deviceId,
        settings: settings,
        onAcquireLocks: _acquireWifiLocks,
        onReleaseLocks: _releaseWifiLocks,
        confirmReceive: confirmReceive,
      );
      _sync = engine;
      _incomingSub = engine.incomingStream.listen(_onIncomingTransfer);
      _receiveReqSub = engine.receiveRequestStream.listen(_onReceiveRequest);
      await engine.start();
    } else {
      _sync!.confirmReceive = confirmReceive;
      await _sync!.restart(newTcpPort: port, newDeviceName: name);
    }
    syncRunning = _sync!.isRunning;
    notifyListeners();
  }

  Future<void> setConfirmReceiveFiles(bool value) async {
    confirmReceive = value;
    _sync?.confirmReceive = value;
    await settings.setConfirmReceiveFiles(value);
    notifyListeners();
  }

  void _onReceiveRequest(IncomingReceiveRequest req) {
    _receiveReqQueue.add(req);
    unawaited(_drainReceiveReqQueue());
  }

  Future<void> _drainReceiveReqQueue() async {
    if (_processingReceiveReq) return;
    _processingReceiveReq = true;
    try {
      while (_receiveReqQueue.isNotEmpty) {
        final req = _receiveReqQueue.removeAt(0);
        if (req.isAnswered) continue;
        final ctx = navigatorKey.currentState?.overlay?.context;
        if (ctx == null || !ctx.mounted) {
          req.answer(false);
          continue;
        }
        await showDialog<void>(
          context: ctx,
          barrierDismissible: false,
          builder: (_) => ReceiveRequestDialog(req: req),
        );
      }
    } finally {
      _processingReceiveReq = false;
    }
  }

  Future<void> applySyncSettings({
    required int port,
    required String name,
  }) async {
    await settings.setSyncPort(port);
    await settings.setSyncName(name.trim());
    if (_sync == null) {
      await ensureSyncStarted();
    } else {
      await _sync!.restart(newTcpPort: port, newDeviceName: name.trim());
      syncRunning = _sync!.isRunning;
      notifyListeners();
    }
  }

  static Future<void> _acquireWifiLocks() async {
    try {
      await const MethodChannel('safe_writing/native')
          .invokeMethod('acquireMulticastLock');
    } catch (_) {}
  }

  static Future<void> _releaseWifiLocks() async {
    try {
      await const MethodChannel('safe_writing/native')
          .invokeMethod('releaseMulticastLock');
    } catch (_) {}
  }

  Future<String?> sendCurrentFileToPeer(SyncPeer peer, String bareName) async {
    final engine = _sync;
    if (engine == null || !engine.isRunning) return '同步服务未启动';
    try {
      final bytes = await fileStore.readEncryptedBytes(bareName);
      return await engine.sendToPeer(bareName, bytes, peer);
    } catch (e) {
      return e.toString();
    }
  }

  Future<void> handleIncomingNow(IncomingTransfer t) => _onIncomingTransfer(t);

  Future<void> _onIncomingTransfer(IncomingTransfer transfer) async {
    _incomingQueue.add(transfer);
    _drainIncomingQueue();
  }

  Future<void> _drainIncomingQueue() async {
    if (_processingIncoming) return;
    _processingIncoming = true;
    try {
      while (_incomingQueue.isNotEmpty) {
        final t = _incomingQueue.removeAt(0);
        await _handleOneIncoming(t);
      }
    } finally {
      _processingIncoming = false;
    }
  }

  Future<void> _handleOneIncoming(IncomingTransfer t) async {
    final existingHash = await fileStore.exists(t.bareName)
        ? await fileStore.fileHash(t.bareName)
        : null;
    final cls = classifyIncoming(
      bareName: t.bareName,
      incomingBytes: t.bytes,
      lastSentHash: t.lastSentHash,
      existingHash: existingHash,
    );

    if (cls.kind == IncomingKind.brandNew) {
      await fileStore.writeRawBytes(t.bareName, t.bytes);
      await settings.setLastSentHash(t.bareName, cls.fileHash);
      await refreshFiles();
      showToast('已接收《${t.bareName}》');
      return;
    }

    // Conflict or clean update -> must prompt user with choices.
    final suggested = await fileStore.uniqueAlternativeName(t.bareName);
    final ctx = navigatorKey.currentState?.overlay?.context;
    if (ctx == null || !ctx.mounted) {
      _incomingQueue.insert(0, t);
      await Future<void>.delayed(const Duration(milliseconds: 500));
      return;
    }
    final decision = await showDialog<IncomingDecision>(
      context: ctx,
      barrierDismissible: false,
      builder: (_) => IncomingDialog(
        bareName: t.bareName,
        peerName: t.peerName,
        kind: cls.kind,
        incomingIdenticalToLocal:
            cls.fileHash.toLowerCase() == (existingHash ?? '').toLowerCase(),
        suggestedName: suggested,
        onValidateNewName: (name) async {
          final clean = validateBareFileName(name);
          if (clean == t.bareName || await fileStore.exists(clean)) {
            return '文件名已存在，请换一个名称';
          }
          return null;
        },
      ),
    );

    final d = decision ?? IncomingDecision.ignore();
    switch (d.type) {
      case IncomingDecisionType.ignore:
        showToast('已忽略来自 ${t.peerName} 的文件《${t.bareName}》');
        break;
      case IncomingDecisionType.overwrite:
        await _applyIncomingOverwrite(t, t.bareName);
        break;
      case IncomingDecisionType.rename:
        final clean = validateBareFileName(d.newName ?? t.bareName);
        await fileStore.writeRawBytes(clean, t.bytes);
        await settings.setLastSentHash(clean, cls.fileHash);
        await refreshFiles();
        showToast('已将文件保存为《$clean》');
        break;
    }
  }

  Future<void> _applyIncomingOverwrite(
    IncomingTransfer t,
    String targetName,
  ) async {
    // If overwriting the currently open session, flush & lock first so old snapshot cannot overwrite sync bytes.
    if (_session != null && _session!.bareName == targetName) {
      final old = _session!;
      _session = null;
      await old.lockAndSave();
      old.dispose();
      navigatorKey.currentState?.popUntil((route) => route.isFirst);
      await fileStore.writeRawBytes(targetName, t.bytes);
      await settings.setLastSentHash(targetName, sha256Hex(t.bytes));
      await refreshFiles();
      notifyListeners();
      showToast('已覆盖更新《$targetName》，并已锁定返回文件列表');
      return;
    }
    await fileStore.writeRawBytes(targetName, t.bytes);
    await settings.setLastSentHash(targetName, sha256Hex(t.bytes));
    await refreshFiles();
    showToast('已覆盖更新《$targetName》');
  }

  @override
  void dispose() {
    _incomingSub?.cancel();
    _receiveReqSub?.cancel();
    _sync?.dispose();
    _session?.dispose();
    super.dispose();
  }
}
