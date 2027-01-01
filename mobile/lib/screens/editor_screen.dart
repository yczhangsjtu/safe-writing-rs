import 'dart:async';

import 'package:flutter/material.dart'; // ignore: deprecated_member_use

import '../core/document_codec.dart';
import '../core/settings_store.dart';
import '../session/vault_session.dart';
import '../ui/markdown_common.dart';

class EditorScreen extends StatefulWidget {
  final VaultSession session;
  final SettingsStore settings;

  const EditorScreen({super.key, required this.session, required this.settings});

  @override
  State<EditorScreen> createState() => _EditorScreenState();
}

class _EditorScreenState extends State<EditorScreen> with WidgetsBindingObserver {
  late TextEditingController _controller;
  int _passageIndex = 0;
  bool _loaded = false;
  Timer? _posDebounce;

  VaultSession get session => widget.session;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _controller = TextEditingController();
    _initPosition();
  }

  Future<void> _initPosition() async {
    final pos = await widget.settings.loadEditPosition(session.bareName);
    if (!mounted || session.isLocked) return;
    final len = session.doc.passages.length;
    if (len == 0) {
      final newIdx = session.addPassage(timestampPassageTitle());
      _passageIndex = newIdx;
    } else {
      _passageIndex = (pos?.passageIndex ?? 0).clamp(0, len - 1);
    }
    final text = session.doc.passages[_passageIndex].content;
    var start = pos?.selectionStart ?? 0;
    var end = pos?.selectionEnd ?? start;
    if (pos == null || pos.passageIndex != _passageIndex) {
      start = text.length;
      end = start;
    }
    start = start.clamp(0, text.length);
    end = end.clamp(0, text.length);

    _controller.removeListener(_onControllerChange);
    _controller.value = TextEditingValue(
      text: text,
      selection: TextSelection(baseOffset: start, extentOffset: end),
    );
    _controller.addListener(_onControllerChange);
    setState(() => _loaded = true);
  }

  void _onControllerChange() {
    if (!_loaded || session.isLocked) return;
    if (_controller.text != session.doc.passages[_passageIndex].content) {
      session.updatePassageContent(_passageIndex, _controller.text);
    }
    _posDebounce?.cancel();
    _posDebounce = Timer(const Duration(milliseconds: 250), _saveCursorNow);
  }

  void _saveCursorNow() {
    if (session.isLocked) return;
    final sel = _controller.selection;
    final s = sel.isValid ? sel.start : _controller.text.length;
    final e = sel.isValid ? sel.end : _controller.text.length;
    widget.settings.saveEditPosition(
      session.bareName,
      EditPosition(
        passageIndex: _passageIndex,
        selectionStart: s < 0 ? 0 : s,
        selectionEnd: e < 0 ? 0 : e,
      ),
    );
  }

  Future<void> _switchChapter(int newIndex) async {
    if (newIndex == _passageIndex || newIndex < 0 || newIndex >= session.doc.passages.length) {
      return;
    }
    session.updatePassageContent(_passageIndex, _controller.text);
    _saveCursorNow();
    await session.saveNow();
    _posDebounce?.cancel();

    final nextText = session.doc.passages[newIndex].content;
    _passageIndex = newIndex;
    _controller.removeListener(_onControllerChange);
    _controller.value = TextEditingValue(
      text: nextText,
      selection: TextSelection.collapsed(offset: nextText.length),
    );
    _controller.addListener(_onControllerChange);
    widget.settings.saveEditPosition(
      session.bareName,
      EditPosition(
        passageIndex: newIndex,
        selectionStart: nextText.length,
        selectionEnd: nextText.length,
      ),
    );
    if (mounted) setState(() {});
  }

  Future<void> _addChapter() async {
    _saveCursorNow();
    final idx = session.addPassage(timestampPassageTitle());
    await session.saveNow();
    _passageIndex = idx;
    _controller.removeListener(_onControllerChange);
    _controller.value = const TextEditingValue(text: '');
    _controller.addListener(_onControllerChange);
    widget.settings.saveEditPosition(
      session.bareName,
      EditPosition(passageIndex: idx, selectionStart: 0, selectionEnd: 0),
    );
    if (mounted) setState(() {});
  }

  Future<void> _onReorderChapters(int oldIndex, int newIndex) async {
    if (session.isLocked || session.isReadOnly) return;
    if (oldIndex < 0 || oldIndex >= session.doc.passages.length) return;
    final currentPassage = session.doc.passages[_passageIndex];
    final sel = _controller.selection;
    session.reorderPassages(oldIndex, newIndex);
    final newCurIdx = session.doc.passages.indexOf(currentPassage);
    if (newCurIdx >= 0) _passageIndex = newCurIdx;
    final maxLen = _controller.text.length;
    final s = (sel.isValid ? sel.start : maxLen).clamp(0, maxLen);
    final e = (sel.isValid ? sel.end : maxLen).clamp(0, maxLen);
    widget.settings.saveEditPosition(
      session.bareName,
      EditPosition(passageIndex: _passageIndex, selectionStart: s, selectionEnd: e),
    );
    setState(() {});
    await session.saveNow();
  }

  Future<void> _renameChapterAt(int targetIndex) async {
    if (targetIndex < 0 || targetIndex >= session.doc.passages.length) return;
    final name = await showDialog<String>(
      context: context,
      builder: (_) => _RenameChapterDialog(
        initialTitle: session.doc.passages[targetIndex].title,
      ),
    );
    if (name != null && name.trim().isNotEmpty && !session.isLocked) {
      session.updatePassageTitle(targetIndex, name.trim());
      await session.saveNow();
      if (mounted) setState(() {});
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.paused || state == AppLifecycleState.inactive) {
      _posDebounce?.cancel();
      _saveCursorNow();
    }
  }

  @override
  void dispose() {
    _posDebounce?.cancel();
    _saveCursorNow();
    // Flush any debounced content change to encrypted file on leaving editor.
    if (!session.isLocked) {
      session.updatePassageContent(_passageIndex, _controller.text);
      unawaited(session.saveNow());
    }
    WidgetsBinding.instance.removeObserver(this);
    _controller.removeListener(_onControllerChange);
    _controller.dispose();
    super.dispose();
  }

  String _statusLabel() {
    if (session.isSaving) return '保存中…';
    if (session.lastSaveError != null) return '保存失败';
    if (session.lastSavedAt != null) return '已自动保存';
    return '';
  }

  @override
  Widget build(BuildContext context) {
    final passages = session.doc.passages;
    final fontSize = (session.bareName.isEmpty ? 18.0 : 19.0);

    return Scaffold(
      drawerEdgeDragWidth: 44,
      drawer: Drawer(
        key: const Key('editor-chapter-drawer'),
        child: SafeArea(
          child: Column(
            children: [
              Padding(
                padding: const EdgeInsets.fromLTRB(16, 14, 16, 8),
                child: Align(
                  alignment: Alignment.centerLeft,
                  child: Text(
                    session.bareName,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(fontWeight: FontWeight.bold, fontSize: 16),
                  ),
                ),
              ),
              const Divider(height: 1),
              Expanded(
                child: ReorderableListView.builder(
                  itemCount: passages.length,
                  buildDefaultDragHandles: false,
                  padding: EdgeInsets.zero,
                  onReorderItem: _onReorderChapters,
                  itemBuilder: (context, i) {
                    final selected = i == _passageIndex;
                    return ListTile(
                      key: ValueKey('chapter-drawer-item-$i'),
                      dense: true,
                      selected: selected,
                      leading: ReorderableDragStartListener(
                        key: ValueKey('chapter-drag-handle-$i'),
                        index: i,
                        child: Icon(Icons.drag_handle, size: 20, color: Colors.grey.shade600),
                      ),
                      title: Text(
                        passages[i].title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(fontFamily: kFontFamily, fontSize: 15),
                      ),
                      trailing: IconButton(
                        key: ValueKey('chapter-rename-$i'),
                        icon: const Icon(Icons.edit_outlined, size: 18),
                        onPressed: () => _renameChapterAt(i),
                      ),
                      onTap: () {
                        Navigator.of(context).pop();
                        _switchChapter(i);
                      },
                    );
                  },
                ),
              ),
              const Divider(height: 1),
              ListTile(
                key: const Key('drawer-add-chapter-btn'),
                dense: true,
                leading: const Icon(Icons.add, size: 20),
                title: const Text('新增章节'),
                onTap: () {
                  Navigator.of(context).pop();
                  _addChapter();
                },
              ),
            ],
          ),
        ),
      ),
      appBar: AppBar(
        leading: Builder(
          builder: (ctx) => IconButton(
            key: const Key('editor-open-drawer-btn'),
            tooltip: '章节列表',
            icon: const Icon(Icons.menu),
            onPressed: () => Scaffold.of(ctx).openDrawer(),
          ),
        ),
        title: Text(
          passages.isNotEmpty && _passageIndex < passages.length
              ? passages[_passageIndex].title
              : '编辑',
          overflow: TextOverflow.ellipsis,
          style: const TextStyle(fontSize: 17, fontFamily: kFontFamily),
        ),
        bottom: PreferredSize(
          preferredSize: const Size.fromHeight(20),
          child: ListenableBuilder(
            listenable: session,
            builder: (context, _) {
              final label = _statusLabel();
              if (label.isEmpty) return const SizedBox(height: 20);
              return Padding(
                padding: const EdgeInsets.only(bottom: 2),
                child: Text(
                  label,
                  style: TextStyle(
                    fontSize: 11,
                    color: session.lastSaveError != null ? Colors.red : Colors.grey.shade600,
                  ),
                ),
              );
            },
          ),
        ),
        actions: [
          IconButton(
            key: const Key('editor-add-chapter-btn'),
            tooltip: '新增章节',
            icon: const Icon(Icons.add, size: 21),
            onPressed: _addChapter,
          ),
        ],
      ),
      body: !_loaded
          ? const Center(child: CircularProgressIndicator())
          : Padding(
              padding: const EdgeInsets.fromLTRB(16, 8, 16, 8),
              child: TextField(
                key: const Key('article-editor-field'),
                controller: _controller,
                expands: true,
                maxLines: null,
                minLines: null,
                keyboardType: TextInputType.multiline,
                textAlignVertical: TextAlignVertical.top,
                style: TextStyle(
                  fontFamily: kFontFamily,
                  fontSize: fontSize,
                  height: 1.65,
                ),
                decoration: const InputDecoration(
                  border: InputBorder.none,
                  hintText: '输入正文…',
                ),
              ),
            ),
    );
  }
}

class _RenameChapterDialog extends StatefulWidget {
  final String initialTitle;

  const _RenameChapterDialog({required this.initialTitle});

  @override
  State<_RenameChapterDialog> createState() => _RenameChapterDialogState();
}

class _RenameChapterDialogState extends State<_RenameChapterDialog> {
  late final TextEditingController _ctrl = TextEditingController(text: widget.initialTitle);

  @override
  void dispose() {
    _ctrl.dispose();
    super.dispose();
  }

  void _submit() => Navigator.of(context).pop(_ctrl.text);

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('重命名章节'),
      content: TextField(
        key: const Key('chapter-rename-field'),
        controller: _ctrl,
        autofocus: true,
        onSubmitted: (_) => _submit(),
        decoration: const InputDecoration(border: OutlineInputBorder()),
      ),
      actions: [
        TextButton(
          key: const Key('chapter-rename-cancel'),
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('取消'),
        ),
        FilledButton(
          key: const Key('chapter-rename-confirm'),
          onPressed: _submit,
          child: const Text('确定'),
        ),
      ],
    );
  }
}
