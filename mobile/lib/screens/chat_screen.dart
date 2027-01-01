import 'package:flutter/material.dart'; // ignore: deprecated_member_use
import 'package:flutter/services.dart';
import 'package:flutter_markdown_plus/flutter_markdown_plus.dart';

import '../core/document_codec.dart';
import '../session/vault_session.dart';
import '../ui/markdown_common.dart';

class ChatScreen extends StatefulWidget {
  final VaultSession session;

  const ChatScreen({super.key, required this.session});

  @override
  State<ChatScreen> createState() => _ChatScreenState();
}

class _ChatScreenState extends State<ChatScreen> with WidgetsBindingObserver {
  final TextEditingController _inputCtrl = TextEditingController();
  final ScrollController _scrollCtrl = ScrollController();
  int? _editingId;
  late final TextEditingController _editCtrl;
  bool _sending = false;
  bool _stickToBottom = true;
  double _lastViewInsetBottom = -1;
  bool _bottomJumpScheduled = false;

  VaultSession get session => widget.session;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _editCtrl = TextEditingController();
    _scrollCtrl.addListener(_onScrollChanged);
    session.addListener(_onSessionChanged);
    // Open at latest (bottom) message after layout settles.
    WidgetsBinding.instance.addPostFrameCallback((_) => _jumpToBottom());
    Future<void>.delayed(const Duration(milliseconds: 120), () {
      if (mounted) _jumpToBottom();
    });
  }

  void _onSessionChanged() {
    if (!mounted) return;
    setState(() {});
  }

  void _onScrollChanged() {
    if (!_scrollCtrl.hasClients) return;
    final pos = _scrollCtrl.position;
    final atBottom = pos.pixels >= pos.maxScrollExtent - 4.0;
    if (atBottom != _stickToBottom) {
      _stickToBottom = atBottom;
    }
  }

  void _scheduleStickToBottom() {
    if (_bottomJumpScheduled) return;
    _bottomJumpScheduled = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      _bottomJumpScheduled = false;
      if (mounted && _stickToBottom) _jumpToBottom();
    });
  }

  @override
  void didChangeMetrics() {
    if (_stickToBottom) {
      _scheduleStickToBottom();
      Future<void>.delayed(const Duration(milliseconds: 250), () {
        if (mounted && _stickToBottom) _jumpToBottom();
      });
    }
  }

  Future<void> _showMessageMenu(ChatMsgData msg, Offset globalPos) async {
    final action = await showMenu<String>(
      context: context,
      position: RelativeRect.fromLTRB(
        globalPos.dx,
        globalPos.dy,
        globalPos.dx + 1,
        globalPos.dy + 1,
      ),
      items: [
        const PopupMenuItem<String>(
          key: Key('chat-menu-edit'),
          value: 'edit',
          child: Row(
            children: [
              Icon(Icons.edit_outlined, size: 18),
              SizedBox(width: 10),
              Text('编辑'),
            ],
          ),
        ),
        PopupMenuItem<String>(
          key: const Key('chat-menu-delete'),
          value: 'delete',
          child: Row(
            children: [
              Icon(Icons.delete_outline, size: 18, color: Colors.red.shade700),
              const SizedBox(width: 10),
              Text('删除', style: TextStyle(color: Colors.red.shade700)),
            ],
          ),
        ),
      ],
    );
    if (!mounted || action == null || session.isLocked) return;
    if (action == 'edit') {
      _startEdit(msg);
    } else if (action == 'delete') {
      await _confirmDelete(msg.id);
    }
  }

  void _jumpToBottom() {
    if (!_scrollCtrl.hasClients) return;
    _scrollCtrl.jumpTo(_scrollCtrl.position.maxScrollExtent);
  }

  void _scrollToBottomSoon() {
    WidgetsBinding.instance.addPostFrameCallback((_) => _jumpToBottom());
    Future<void>.delayed(const Duration(milliseconds: 100), () {
      if (mounted) _jumpToBottom();
    });
  }

  Future<void> _send() async {
    if (_sending || session.isLocked) return;
    final text = _inputCtrl.text;
    if (text.trim().isEmpty) return;
    setState(() => _sending = true);
    try {
      await session.addChatMessage(text);
      _inputCtrl.clear();
      _scrollToBottomSoon();
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context)
            .showSnackBar(SnackBar(content: Text('发送失败: $e')));
      }
    } finally {
      if (mounted) setState(() => _sending = false);
    }
  }

  Future<void> _confirmDelete(int id) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('删除这条消息？'),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: const Text('取消'),
          ),
          FilledButton(
            style: FilledButton.styleFrom(backgroundColor: Colors.red.shade700),
            onPressed: () => Navigator.of(ctx).pop(true),
            child: const Text('删除'),
          ),
        ],
      ),
    );
    if (ok == true && !session.isLocked) {
      final keepBottom = _stickToBottom;
      await session.deleteChatMessage(id);
      if (keepBottom) _scrollToBottomSoon();
    }
  }

  void _startEdit(ChatMsgData msg) {
    setState(() {
      _editingId = msg.id;
      _editCtrl.text = msg.content;
    });
  }

  Future<void> _saveEdit(int id) async {
    final text = _editCtrl.text;
    if (text.trim().isEmpty) return;
    await session.updateChatMessage(id, text);
    if (mounted) {
      setState(() => _editingId = null);
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.paused) {
      if (!session.isLocked) session.saveNow();
    }
  }

  @override
  void dispose() {
    session.removeListener(_onSessionChanged);
    WidgetsBinding.instance.removeObserver(this);
    if (!session.isLocked) session.saveNow();
    _inputCtrl.dispose();
    _editCtrl.dispose();
    _scrollCtrl.dispose();
    super.dispose();
  }

  Widget _buildMessageCard(BuildContext context, ChatMsgData msg) {
    final isEditing = _editingId == msg.id;
    return Card(
      margin: const EdgeInsets.symmetric(vertical: 4),
      elevation: 0.5,
      child: GestureDetector(
        key: ValueKey('chat-msg-card-${msg.id}'),
        behavior: HitTestBehavior.opaque,
        onLongPressStart: isEditing
            ? null
            : (details) => _showMessageMenu(msg, details.globalPosition),
        child: Padding(
          padding: const EdgeInsets.fromLTRB(12, 8, 12, 8),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                formatTimestamp(msg.timestamp),
                style: TextStyle(fontSize: 11, color: Colors.grey.shade600),
              ),
              const SizedBox(height: 4),
              if (isEditing)
                Column(
                  children: [
                    TextField(
                      key: ValueKey('chat-edit-field-${msg.id}'),
                      controller: _editCtrl,
                      minLines: 2,
                      maxLines: 8,
                      decoration: const InputDecoration(
                        border: OutlineInputBorder(),
                        isDense: true,
                      ),
                    ),
                    const SizedBox(height: 6),
                    Row(
                      mainAxisAlignment: MainAxisAlignment.end,
                      children: [
                        TextButton(
                          onPressed: () => setState(() => _editingId = null),
                          child: const Text('取消'),
                        ),
                        FilledButton(
                          onPressed: () => _saveEdit(msg.id),
                          child: const Text('保存'),
                        ),
                      ],
                    ),
                  ],
                )
              else
                MarkdownBody(
                  data: msg.content,
                  styleSheet: buildMarkdownStyleSheet(context, fontSize: 17),
                  imageBuilder: buildDigestImageBuilder(
                    session.doc.imagesByDigest,
                  ),
                  onTapLink: onMarkdownLinkTap,
                  selectable: true,
                  shrinkWrap: true,
                ),
            ],
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final viewInsetBottom = MediaQuery.viewInsetsOf(context).bottom;
    if (_lastViewInsetBottom >= 0 &&
        viewInsetBottom != _lastViewInsetBottom &&
        _stickToBottom) {
      _scheduleStickToBottom();
    }
    _lastViewInsetBottom = viewInsetBottom;

    return CallbackShortcuts(
      bindings: {
        const SingleActivator(LogicalKeyboardKey.enter, control: true): _send,
      },
      child: Scaffold(
        appBar: AppBar(
          title: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                session.bareName,
                style: const TextStyle(fontSize: 17, fontFamily: kFontFamily),
              ),
              ListenableBuilder(
                listenable: session,
                builder: (context, _) {
                  final label = session.isSaving
                      ? '自动保存中…'
                      : session.hasUnsavedChanges
                      ? '待自动保存'
                      : '已自动保存 · 聊天模式';
                  return Text(
                    label,
                    style: TextStyle(
                      fontSize: 11,
                      color: session.lastSaveError != null
                          ? Theme.of(context).colorScheme.error
                          : Theme.of(context).colorScheme.onSurfaceVariant,
                    ),
                  );
                },
              ),
            ],
          ),
        ),
        body: Column(
          children: [
            Expanded(
              child: session.doc.messages.isEmpty
                  ? const Center(child: Text('暂无消息'))
                  : ListView(
                      key: const Key('chat-message-list'),
                      controller: _scrollCtrl,
                      padding: const EdgeInsets.symmetric(
                        horizontal: 10,
                        vertical: 8,
                      ),
                      children: [
                        for (final msg in session.doc.messages)
                          _buildMessageCard(context, msg),
                      ],
                    ),
            ),
            SafeArea(
              top: false,
              child: Padding(
                padding: const EdgeInsets.fromLTRB(10, 6, 10, 8),
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.end,
                  children: [
                    Expanded(
                      child: TextField(
                        key: const Key('chat-input-text-field'),
                        controller: _inputCtrl,
                        minLines: 1,
                        maxLines: 5,
                        textInputAction: TextInputAction.send,
                        onSubmitted: (_) => _send(),
                        decoration: const InputDecoration(
                          hintText: '输入消息…',
                          border: OutlineInputBorder(),
                          isDense: true,
                          contentPadding: EdgeInsets.symmetric(
                            horizontal: 12,
                            vertical: 12,
                          ),
                        ),
                        style: const TextStyle(fontSize: 17),
                      ),
                    ),
                    const SizedBox(width: 8),
                    FilledButton(
                      key: const Key('chat-send-button'),
                      style: FilledButton.styleFrom(
                        minimumSize: const Size(64, 46),
                      ),
                      onPressed: _sending ? null : _send,
                      child: _sending
                          ? const SizedBox(
                              width: 18,
                              height: 18,
                              child: CircularProgressIndicator(strokeWidth: 2),
                            )
                          : const Icon(Icons.send_rounded),
                    ),
                  ],
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
