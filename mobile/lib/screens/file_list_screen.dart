import 'package:flutter/material.dart'; // ignore: deprecated_member_use

import '../app_controller.dart';
import '../core/document_codec.dart';
import '../core/file_store.dart';
import '../core/sync_engine.dart';
import 'chat_screen.dart';
import 'editor_screen.dart';
import 'reader_screen.dart';
import 'sync_screen.dart';

class FileListScreen extends StatefulWidget {
  final AppController app;

  const FileListScreen({super.key, required this.app});

  @override
  State<FileListScreen> createState() => _FileListScreenState();
}

class _FileListScreenState extends State<FileListScreen> {
  bool _opening = false;
  final Map<String, bool> _savedPwMap = {};

  AppController get app => widget.app;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) => _refreshAll());
  }

  Future<void> _refreshAll() async {
    await app.refreshFiles();
    await _refreshSavedMap();
  }

  Future<void> _refreshSavedMap() async {
    final entries = await Future.wait(
      app.files.map((f) async => MapEntry(f, await app.hasSavedPassword(f))),
    );
    if (!mounted) return;
    setState(() {
      _savedPwMap
        ..clear()
        ..addEntries(entries);
    });
  }

  Future<void> _onFileTap(String bareName) async {
    if (_opening) return;
    final saved = await app.hasSavedPassword(bareName);
    if (!mounted) return;

    if (saved) {
      setState(() => _opening = true);
      try {
        final outcome = await app.unlockWithSavedCredential(bareName);
        if (!mounted) return;
        if (outcome.unlocked && app.session != null) {
          await _navigateOpened(bareName);
          return;
        }
        if (!outcome.cancelled) {
          final msg = outcome.errorMessage ?? '验证未通过';
          app.showToast(msg, isError: true);
          await _showPasswordDialog(bareName);
        }
      } catch (e) {
        if (mounted) {
          app.showToast('解锁出错: $e', isError: true);
          await _showPasswordDialog(bareName);
        }
      } finally {
        if (mounted) setState(() => _opening = false);
      }
      return;
    }

    await _showPasswordDialog(bareName);
  }

  Future<void> _showPasswordDialog(String bareName) async {
    final ok = await showDialog<bool>(
      context: context,
      barrierDismissible: false,
      builder: (_) => _PasswordPromptDialog(
        bareName: bareName,
        onSubmit: (password, savePw) async {
          var sp = savePw;
          if (sp && !await app.hasAppPin()) {
            final ok = await app.ensureAppPinBeforeSaving();
            if (!ok) {
              return '未设置应用 PIN，密码未保存（可取消勾选“保存密码”后直接打开）';
            }
          }
          return app.unlockManually(bareName, password, savePassword: sp);
        },
      ),
    );
    await _refreshSavedMap();
    if (!mounted) return;
    if (ok == true && app.session != null) {
      await _navigateOpened(bareName);
    }
  }

  Future<void> _navigateOpened(String bareName) async {
    final session = app.session;
    if (session == null || !mounted) return;

    if (session.isChat) {
      await Navigator.of(
        context,
      ).push(MaterialPageRoute(builder: (_) => ChatScreen(session: session)));
      await _refreshAll();
      return;
    }

    // Article mode: choose Reading or Editing mode on open.
    final mode = await showModalBottomSheet<String>(
      context: context,
      builder: (ctx) => SafeArea(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Padding(
              padding: const EdgeInsets.all(16),
              child: Text(
                '打开方式',
                style: Theme.of(context).textTheme.titleMedium,
              ),
            ),
            ListTile(
              key: const Key('open-reader-mode-tile'),
              leading: const Icon(Icons.menu_book_outlined),
              title: const Text('阅读模式'),
              onTap: () => Navigator.of(ctx).pop('read'),
            ),
            ListTile(
              key: const Key('open-edit-mode-tile'),
              leading: const Icon(Icons.edit_note_outlined),
              title: const Text('编辑模式'),
              onTap: () => Navigator.of(ctx).pop('edit'),
            ),
            const SizedBox(height: 8),
          ],
        ),
      ),
    );
    if (!mounted || mode == null || app.session == null) return;
    if (mode == 'read') {
      app.enterReaderMode();
      await Navigator.of(context).push(
        MaterialPageRoute(
          builder: (_) =>
              ReaderScreen(session: app.session!, settings: app.settings),
        ),
      );
    } else {
      await Navigator.of(context).push(
        MaterialPageRoute(
          builder: (_) =>
              EditorScreen(session: app.session!, settings: app.settings),
        ),
      );
    }
    await _refreshAll();
  }

  Future<void> _showNewFileDialog() async {
    final created =
        await showDialog<
          ({String name, String password, DocMode mode, bool savePw})
        >(
          context: context,
          barrierDismissible: false,
          builder: (_) => _NewFileDialog(fileStore: app.fileStore),
        );
    if (created == null || !mounted) return;

    var savePw = created.savePw;
    if (savePw && !await app.hasAppPin()) {
      final ok = await app.ensureAppPinBeforeSaving();
      if (!ok) {
        savePw = false;
        if (mounted) app.showToast('未设置应用 PIN，本次未保存密码');
      }
    }
    if (!mounted) return;
    final cipher = _buildInitialCipher(created.mode, created.password);
    await app.fileStore.writeEncrypted(created.name, cipher);
    final err = await app.unlockManually(
      created.name,
      created.password,
      savePassword: savePw,
    );
    await app.refreshFiles();
    if (!mounted) return;
    if (err != null) {
      app.showToast('新建文件打开失败: $err', isError: true);
      return;
    }
    await _navigateOpened(created.name);
  }

  String _buildInitialCipher(DocMode mode, String password) {
    if (mode == DocMode.chat) {
      return encryptSafeDocument(SafeDocument.chat(), password);
    }
    final doc = SafeDocument(
      mode: DocMode.article,
      nextId: 1,
      passages: [
        PassageData(id: 0, title: timestampPassageTitle(), content: ''),
      ],
    );
    return encryptSafeDocument(doc, password);
  }

  Future<void> _showThemeSheet() async {
    await showModalBottomSheet(
      context: context,
      builder: (sheetCtx) {
        final mode = app.themeMode;
        Widget option(
          String key,
          ThemeMode value,
          String label,
          IconData icon,
        ) {
          final selected = mode == value;
          return ListTile(
            key: Key(key),
            leading: Icon(icon),
            title: Text(label),
            trailing: selected
                ? Icon(
                    Icons.check,
                    color: Theme.of(sheetCtx).colorScheme.primary,
                  )
                : null,
            onTap: () async {
              await app.setThemeMode(value);
              if (sheetCtx.mounted) Navigator.of(sheetCtx).pop();
            },
          );
        }

        return SafeArea(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Padding(
                padding: const EdgeInsets.fromLTRB(20, 16, 20, 8),
                child: Text(
                  '主题',
                  style: Theme.of(sheetCtx).textTheme.titleLarge,
                ),
              ),
              option(
                'theme-option-system',
                ThemeMode.system,
                '跟随系统',
                Icons.brightness_auto_outlined,
              ),
              option(
                'theme-option-light',
                ThemeMode.light,
                '浅色',
                Icons.light_mode_outlined,
              ),
              option(
                'theme-option-dark',
                ThemeMode.dark,
                '深色',
                Icons.dark_mode_outlined,
              ),
              const SizedBox(height: 8),
            ],
          ),
        );
      },
    );
  }

  Future<void> _showAppPinSettingsSheet() async {
    var hasPin = await app.hasAppPin();
    if (!mounted) return;
    await showModalBottomSheet(
      context: context,
      builder: (sheetCtx) => StatefulBuilder(
        builder: (ctx, setSheetState) => SafeArea(
          child: Padding(
            padding: const EdgeInsets.fromLTRB(20, 18, 20, 24),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text('应用独立 PIN', style: Theme.of(ctx).textTheme.titleLarge),
                const SizedBox(height: 8),
                const Text(
                  '独立于手机锁屏密码，只在本 App 使用。已保存密码的笔记本打开时严格分两步：第 1 步系统指纹验证，第 2 步输入此应用 PIN；两步都通过后才从手机安全存储读取文件密码。',
                  style: TextStyle(fontSize: 13, height: 1.5),
                ),
                const SizedBox(height: 14),
                Text(
                  hasPin ? '状态：已设置应用 PIN' : '状态：尚未设置应用 PIN（保存密码前需先设置）',
                  key: const Key('app-pin-status-text'),
                  style: TextStyle(
                    fontWeight: FontWeight.w600,
                    color: hasPin
                        ? Colors.teal.shade700
                        : Colors.orange.shade800,
                  ),
                ),
                const SizedBox(height: 14),
                SizedBox(
                  width: double.infinity,
                  child: FilledButton.icon(
                    key: const Key('setup-app-pin-btn'),
                    onPressed: () async {
                      await app.setupOrChangeAppPin();
                      final nowHas = await app.hasAppPin();
                      setSheetState(() => hasPin = nowHas);
                    },
                    icon: const Icon(Icons.pin),
                    label: Text(hasPin ? '修改应用 PIN' : '设置应用 PIN'),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
    await _refreshSavedMap();
  }

  Future<void> _showSendToDeviceSheet(String bareName) async {
    if (!app.syncRunning || app.sync == null) {
      try {
        await app.ensureSyncStarted();
      } catch (_) {}
    }
    final engine = app.sync;
    if (engine == null || !mounted) {
      if (mounted) app.showToast('同步服务未启动', isError: true);
      return;
    }
    engine.sendBeacon();

    await showModalBottomSheet(
      context: context,
      isScrollControlled: true,
      builder: (sheetCtx) => SafeArea(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(16, 14, 8, 20),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  const Expanded(
                    child: Text(
                      '发送到设备',
                      style: TextStyle(
                        fontSize: 17,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ),
                  IconButton(
                    key: const Key('send-peer-refresh-btn'),
                    tooltip: '重新搜索',
                    icon: const Icon(Icons.refresh, size: 20),
                    onPressed: () => engine.sendBeacon(),
                  ),
                  IconButton(
                    tooltip: '关闭',
                    icon: const Icon(Icons.close, size: 20),
                    onPressed: () => Navigator.of(sheetCtx).pop(),
                  ),
                ],
              ),
              StreamBuilder<List<SyncPeer>>(
                stream: engine.peersStream,
                initialData: engine.currentPeers,
                builder: (context, snap) {
                  final peers = snap.data ?? const <SyncPeer>[];
                  if (peers.isEmpty) {
                    return const Padding(
                      padding: EdgeInsets.symmetric(vertical: 26),
                      child: Center(
                        child: Text(
                          '正在搜索附近设备…',
                          style: TextStyle(color: Colors.grey),
                        ),
                      ),
                    );
                  }
                  return ConstrainedBox(
                    constraints: const BoxConstraints(maxHeight: 360),
                    child: ListView.builder(
                      shrinkWrap: true,
                      itemCount: peers.length,
                      itemBuilder: (ctx, idx) {
                        final peer = peers[idx];
                        return Card(
                          margin: const EdgeInsets.symmetric(vertical: 3),
                          child: ListTile(
                            key: ValueKey('send-peer-item-${peer.id}'),
                            leading: const Icon(Icons.devices_outlined),
                            title: Text(peer.name),
                            subtitle: Text(
                              '${peer.ip}:${peer.port}',
                              style: const TextStyle(fontSize: 12),
                            ),
                            onTap: () async {
                              Navigator.of(sheetCtx).pop();
                              final err = await app.sendCurrentFileToPeer(
                                peer,
                                bareName,
                              );
                              app.showToast(
                                err == null
                                    ? '已发送《$bareName》到 ${peer.name}'
                                    : '发送失败: $err',
                                isError: err != null,
                              );
                            },
                          ),
                        );
                      },
                    ),
                  );
                },
              ),
            ],
          ),
        ),
      ),
    );
  }

  Future<void> _showManageDialog(String bareName) async {
    final hasSaved = await app.hasSavedPassword(bareName);
    if (!mounted) return;
    await showModalBottomSheet(
      context: context,
      builder: (sheetCtx) => SafeArea(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            ListTile(
              title: Text(
                '《$bareName》',
                style: Theme.of(context).textTheme.titleMedium,
              ),
            ),
            SwitchListTile(
              key: const Key('manage-saved-password-switch'),
              title: const Text('保存密码到手机'),
              value: hasSaved,
              onChanged: (v) async {
                Navigator.of(sheetCtx).pop();
                if (!v) {
                  // Cancel saving: guarantee deletion from Keystore-backed storage.
                  await app.credentials.deletePassword(bareName);
                  if (mounted) {
                    await _refreshSavedMap();
                    app.showToast('已从手机安全存储彻底删除《$bareName》的密码');
                  }
                } else {
                  if (mounted) _showPasswordDialog(bareName);
                }
              },
            ),
            ListTile(
              key: const Key('file-menu-send-btn'),
              leading: const Icon(Icons.send_outlined),
              title: const Text('发送文件'),
              onTap: () {
                Navigator.of(sheetCtx).pop();
                _showSendToDeviceSheet(bareName);
              },
            ),
            ListTile(
              leading: Icon(
                Icons.delete_forever_outlined,
                color: Colors.red.shade700,
              ),
              title: Text(
                '删除笔记本文件《$bareName》',
                style: TextStyle(color: Colors.red.shade700),
              ),
              onTap: () async {
                Navigator.of(sheetCtx).pop();
                final confirm = await showDialog<bool>(
                  context: context,
                  builder: (c) => AlertDialog(
                    title: const Text('删除文件'),
                    content: Text('确定删除加密文件《$bareName.safe》吗？此操作不可恢复。'),
                    actions: [
                      TextButton(
                        onPressed: () => Navigator.of(c).pop(false),
                        child: const Text('取消'),
                      ),
                      FilledButton(
                        style: FilledButton.styleFrom(
                          backgroundColor: Colors.red.shade700,
                        ),
                        onPressed: () => Navigator.of(c).pop(true),
                        child: const Text('删除'),
                      ),
                    ],
                  ),
                );
                if (confirm == true) {
                  await app.credentials.deletePassword(bareName);
                  await app.fileStore.deleteFile(bareName);
                  await app.refreshFiles();
                }
              },
            ),
            const SizedBox(height: 12),
          ],
        ),
      ),
    );
    if (mounted) setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: app,
      builder: (context, _) {
        return Scaffold(
          appBar: AppBar(
            title: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Image.asset('assets/icon/app_icon.png', width: 28, height: 28),
                const SizedBox(width: 10),
                const Flexible(
                  child: Text(
                    'Safe Writing',
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
              ],
            ),
            actions: [
              IconButton(
                key: const Key('open-theme-settings-btn'),
                tooltip: '主题设置',
                icon: Icon(switch (app.themeMode) {
                  ThemeMode.dark => Icons.dark_mode_outlined,
                  ThemeMode.light => Icons.light_mode_outlined,
                  ThemeMode.system => Icons.brightness_6_outlined,
                }),
                onPressed: _showThemeSheet,
              ),
              IconButton(
                key: const Key('open-app-pin-settings-btn'),
                tooltip: '应用 PIN 设置',
                icon: const Icon(Icons.dialpad_outlined),
                onPressed: () => _showAppPinSettingsSheet(),
              ),
              IconButton(
                key: const Key('open-sync-btn'),
                tooltip: '局域网同步',
                icon: const Icon(Icons.wifi_tethering_outlined),
                onPressed: () {
                  Navigator.of(context).push(
                    MaterialPageRoute(builder: (_) => SyncScreen(app: app)),
                  );
                },
              ),
            ],
          ),
          body: app.files.isEmpty
              ? Center(
                  child: app.filesLoading
                      ? const CircularProgressIndicator()
                      : Column(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Icon(
                              Icons.folder_open_outlined,
                              size: 56,
                              color: Colors.grey.shade500,
                            ),
                            const SizedBox(height: 12),
                            Text(
                              '还没有加密笔记本',
                              style: TextStyle(color: Colors.grey.shade600),
                            ),
                            const SizedBox(height: 6),
                          ],
                        ),
                )
              : RefreshIndicator(
                  onRefresh: app.refreshFiles,
                  child: ListView.builder(
                    key: const Key('file-list-view'),
                    itemCount: app.files.length,
                    itemBuilder: (context, i) {
                      final name = app.files[i];
                      return Builder(
                        builder: (context) {
                          final saved = _savedPwMap[name] ?? false;
                          return Card(
                            margin: const EdgeInsets.symmetric(
                              horizontal: 12,
                              vertical: 4,
                            ),
                            child: ListTile(
                              key: ValueKey('file-item-$name'),
                              leading: Icon(
                                saved
                                    ? Icons.lock_rounded
                                    : Icons.description_outlined,
                                color: saved
                                    ? Theme.of(context).colorScheme.primary
                                    : null,
                              ),
                              title: Text(
                                name,
                                style: const TextStyle(fontSize: 17),
                              ),
                              trailing: IconButton(
                                icon: const Icon(Icons.more_vert),
                                tooltip: '密码与文件管理',
                                onPressed: () => _showManageDialog(name),
                              ),
                              onTap: _opening ? null : () => _onFileTap(name),
                            ),
                          );
                        },
                      );
                    },
                  ),
                ),
          floatingActionButton: FloatingActionButton.extended(
            key: const Key('new-file-fab'),
            onPressed: _opening ? null : _showNewFileDialog,
            icon: const Icon(Icons.add),
            label: const Text('新建'),
          ),
        );
      },
    );
  }
}

class _NewFileDialog extends StatefulWidget {
  final FileStore fileStore;
  const _NewFileDialog({required this.fileStore});

  @override
  State<_NewFileDialog> createState() => _NewFileDialogState();
}

class _NewFileDialogState extends State<_NewFileDialog> {
  final _nameCtrl = TextEditingController();
  final _pw1Ctrl = TextEditingController();
  final _pw2Ctrl = TextEditingController();
  DocMode _mode = DocMode.article;
  bool _savePw = false;
  String? _error;

  @override
  void dispose() {
    _nameCtrl.dispose();
    _pw1Ctrl.dispose();
    _pw2Ctrl.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    try {
      final clean = validateBareFileName(_nameCtrl.text);
      if (await widget.fileStore.exists(clean)) {
        setState(() => _error = '同名文件已存在（文件模式不能更改）');
        return;
      }
      final p1 = _pw1Ctrl.text;
      if (p1.isEmpty) {
        setState(() => _error = '密码不能为空');
        return;
      }
      if (p1 != _pw2Ctrl.text) {
        setState(() => _error = '两次输入的密码不一致');
        return;
      }
      if (!mounted) return;
      Navigator.of(context)
          .pop((name: clean, password: p1, mode: _mode, savePw: _savePw));
    } on FileStoreException catch (e) {
      setState(() => _error = e.message);
    }
  }

  @override
  Widget build(BuildContext context) {
    const inputDecoBorder = OutlineInputBorder();
    return AlertDialog(
      insetPadding: const EdgeInsets.fromLTRB(20, 12, 20, 12),
      titlePadding: const EdgeInsets.fromLTRB(20, 14, 20, 0),
      contentPadding: const EdgeInsets.fromLTRB(20, 10, 20, 4),
      actionsPadding: const EdgeInsets.fromLTRB(12, 0, 12, 8),
      title: const Text('新建加密文件', style: TextStyle(fontSize: 18)),
      content: SingleChildScrollView(
        key: const Key('new-file-scroll'),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            TextField(
              key: const Key('new-file-name-field'),
              controller: _nameCtrl,
              autofocus: true,
              textInputAction: TextInputAction.next,
              decoration: const InputDecoration(
                labelText: '文件名',
                border: inputDecoBorder,
                isDense: true,
                contentPadding: EdgeInsets.symmetric(
                  horizontal: 12,
                  vertical: 10,
                ),
              ),
            ),
            const SizedBox(height: 8),
            Row(
              key: const Key('new-file-mode-segmented'),
              children: [
                Expanded(
                  child: _ModeChoiceButton(
                    label: '文章模式',
                    selected: _mode == DocMode.article,
                    onTap: () => setState(() => _mode = DocMode.article),
                  ),
                ),
                const SizedBox(width: 10),
                Expanded(
                  child: _ModeChoiceButton(
                    label: '聊天模式',
                    selected: _mode == DocMode.chat,
                    onTap: () => setState(() => _mode = DocMode.chat),
                  ),
                ),
              ],
            ),
            const SizedBox(height: 8),
            TextField(
              key: const Key('new-file-pw1-field'),
              controller: _pw1Ctrl,
              obscureText: true,
              textInputAction: TextInputAction.next,
              decoration: const InputDecoration(
                labelText: '密码',
                border: inputDecoBorder,
                isDense: true,
                contentPadding: EdgeInsets.symmetric(
                  horizontal: 12,
                  vertical: 10,
                ),
              ),
            ),
            const SizedBox(height: 8),
            TextField(
              key: const Key('new-file-pw2-field'),
              controller: _pw2Ctrl,
              obscureText: true,
              textInputAction: TextInputAction.done,
              onSubmitted: (_) => _submit(),
              decoration: const InputDecoration(
                labelText: '确认密码',
                border: inputDecoBorder,
                isDense: true,
                contentPadding: EdgeInsets.symmetric(
                  horizontal: 12,
                  vertical: 10,
                ),
              ),
            ),
            if (_error != null)
              Padding(
                padding: const EdgeInsets.only(top: 6),
                child: Text(
                  _error!,
                  style: TextStyle(color: Colors.red.shade700, fontSize: 12),
                ),
              ),
            CheckboxListTile(
              key: const Key('new-file-save-pw-checkbox'),
              dense: true,
              visualDensity: VisualDensity.compact,
              contentPadding: EdgeInsets.zero,
              value: _savePw,
              onChanged: (v) => setState(() => _savePw = v ?? false),
              title: const Text('保存密码到手机', style: TextStyle(fontSize: 13)),
              controlAffinity: ListTileControlAffinity.leading,
            ),
          ],
        ),
      ),
      actions: [
        TextButton(
          key: const Key('new-file-cancel-btn'),
          style: TextButton.styleFrom(minimumSize: const Size(64, 36)),
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('取消'),
        ),
        FilledButton(
          key: const Key('new-file-create-btn'),
          style: FilledButton.styleFrom(minimumSize: const Size(72, 36)),
          onPressed: _submit,
          child: const Text('创建'),
        ),
      ],
    );
  }
}

class _PasswordPromptDialog extends StatefulWidget {
  final String bareName;
  final Future<String?> Function(String password, bool savePassword) onSubmit;

  const _PasswordPromptDialog({required this.bareName, required this.onSubmit});

  @override
  State<_PasswordPromptDialog> createState() => _PasswordPromptDialogState();
}

class _PasswordPromptDialogState extends State<_PasswordPromptDialog> {
  final TextEditingController _pwCtrl = TextEditingController();
  bool _obscure = true;
  bool _savePw = false;
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _pwCtrl.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    String? err;
    try {
      err = await widget.onSubmit(_pwCtrl.text, _savePw);
    } catch (e) {
      err = e.toString();
    }
    if (!mounted) return;
    if (err != null) {
      setState(() {
        _busy = false;
        _error = err;
      });
      return;
    }
    Navigator.of(context).pop(true);
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: Text('解锁《${widget.bareName}》'),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            TextField(
              key: const Key('unlock-password-field'),
              controller: _pwCtrl,
              obscureText: _obscure,
              autofocus: true,
              onSubmitted: _busy ? null : (_) => _submit(),
              decoration: InputDecoration(
                labelText: '密码',
                errorText: _error,
                border: const OutlineInputBorder(),
                suffixIcon: IconButton(
                  icon: Icon(
                    _obscure ? Icons.visibility_off : Icons.visibility,
                  ),
                  onPressed: () => setState(() => _obscure = !_obscure),
                ),
              ),
            ),
            const SizedBox(height: 6),
            CheckboxListTile(
              key: const Key('save-password-checkbox'),
              contentPadding: EdgeInsets.zero,
              value: _savePw,
              onChanged: _busy
                  ? null
                  : (v) => setState(() => _savePw = v ?? false),
              title: const Text('保存密码到手机', style: TextStyle(fontSize: 14)),
              controlAffinity: ListTileControlAffinity.leading,
            ),
            if (_busy) const LinearProgressIndicator(),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: _busy ? null : () => Navigator.of(context).pop(false),
          child: const Text('取消'),
        ),
        FilledButton(
          key: const Key('unlock-submit-btn'),
          onPressed: _busy ? null : _submit,
          child: const Text('打开'),
        ),
      ],
    );
  }
}

class _ModeChoiceButton extends StatelessWidget {
  final String label;
  final bool selected;
  final VoidCallback onTap;

  const _ModeChoiceButton({
    required this.label,
    required this.selected,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final bg = selected
        ? scheme.primaryContainer
        : scheme.surfaceContainerHighest;
    final fg = selected ? scheme.onPrimaryContainer : scheme.onSurface;
    return Material(
      color: bg,
      borderRadius: BorderRadius.circular(10),
      child: InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(10),
        child: Container(
          height: 40,
          alignment: Alignment.center,
          padding: EdgeInsets.zero,
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(10),
            border: Border.all(
              color: selected ? scheme.primary : scheme.outlineVariant,
              width: selected ? 1.2 : 1.0,
            ),
          ),
          child: Center(
            child: Text(
              label,
              textAlign: TextAlign.center,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                fontSize: 14,
                fontWeight: selected ? FontWeight.w600 : FontWeight.w400,
                color: fg,
              ),
            ),
          ),
        ),
      ),
    );
  }
}
