import 'package:flutter/material.dart'; // ignore: deprecated_member_use

import '../core/sync_engine.dart';

enum IncomingDecisionType { overwrite, rename, ignore }

class IncomingDecision {
  final IncomingDecisionType type;
  final String? newName;

  IncomingDecision._(this.type, [this.newName]);
  factory IncomingDecision.overwrite() => IncomingDecision._(IncomingDecisionType.overwrite);
  factory IncomingDecision.rename(String name) =>
      IncomingDecision._(IncomingDecisionType.rename, name);
  factory IncomingDecision.ignore() => IncomingDecision._(IncomingDecisionType.ignore);
}

class IncomingDialog extends StatefulWidget {
  final String bareName;
  final String peerName;
  final IncomingKind kind;
  final bool incomingIdenticalToLocal;
  final String suggestedName;
  final Future<String?> Function(String name) onValidateNewName;

  const IncomingDialog({
    super.key,
    required this.bareName,
    required this.peerName,
    required this.kind,
    required this.incomingIdenticalToLocal,
    required this.suggestedName,
    required this.onValidateNewName,
  });

  @override
  State<IncomingDialog> createState() => _IncomingDialogState();
}

class _IncomingDialogState extends State<IncomingDialog> {
  late final TextEditingController _nameController;
  String? _nameError;
  bool _busy = false;

  bool get _isCleanUpdate => widget.kind == IncomingKind.cleanUpdate;

  @override
  void initState() {
    super.initState();
    _nameController = TextEditingController(text: widget.suggestedName);
  }

  @override
  void dispose() {
    _nameController.dispose();
    super.dispose();
  }

  Future<void> _doRename() async {
    setState(() {
      _busy = true;
      _nameError = null;
    });
    String clean;
    try {
      clean = _nameController.text.trim();
      final err = await widget.onValidateNewName(clean);
      if (err != null) {
        setState(() {
          _nameError = err;
          _busy = false;
        });
        return;
      }
    } catch (e) {
      setState(() {
        _nameError = e.toString();
        _busy = false;
      });
      return;
    }
    if (!mounted) return;
    Navigator.of(context).pop(IncomingDecision.rename(clean));
  }

  Future<void> _confirmOverwriteWarning() async {
    final confirmed = await showDialog<bool>(
      context: context,
      barrierDismissible: false,
      builder: (ctx) => AlertDialog(
        icon: Icon(Icons.warning_amber_rounded, color: Colors.red.shade700, size: 36),
        title: const Text('警告：覆盖已有文件'),
        content: Text(
          '确定要用「${widget.peerName}」发来的文件覆盖本机的《${widget.bareName}》吗？\n\n'
          '本地同名文件当前的内容将被永久替换，不可恢复！',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: const Text('取消'),
          ),
          ElevatedButton(
            style: ElevatedButton.styleFrom(
              backgroundColor: Colors.red.shade700,
              foregroundColor: Colors.white,
            ),
            onPressed: () => Navigator.of(ctx).pop(true),
            child: const Text('确认覆盖（不可恢复）'),
          ),
        ],
      ),
    );
    if (confirmed == true && mounted) {
      Navigator.of(context).pop(IncomingDecision.overwrite());
    }
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: Text(_isCleanUpdate ? '这是对《${widget.bareName}》的更新' : '收到同名文件《${widget.bareName}》'),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text('来自设备：${widget.peerName}'),
            const SizedBox(height: 10),
            if (_isCleanUpdate)
              Text(
                widget.incomingIdenticalToLocal
                    ? '已比对哈希：与上次发送的文件哈希一致，本机当前文件内容也已一致（覆盖不会改动内容）。可直接点击“直接覆盖”。'
                    : '已比对哈希：本机文件与上次接收的版本完全一致（未改动），这是发送方发来的更新。点击“直接覆盖”即可更新。',
                style: TextStyle(color: Colors.teal.shade800, height: 1.5),
              )
            else
              Text(
                '检测到同名文件已存在，且与上次同步的哈希记录不一致（本地可能有独立修改）。\n请选择“改名保存”保留两份，或确认警告后覆盖。',
                style: TextStyle(color: Colors.orange.shade900, height: 1.5),
              ),
            const SizedBox(height: 14),
            TextField(
              key: const Key('incoming-rename-field'),
              controller: _nameController,
              decoration: InputDecoration(
                labelText: '另存为文件名',
                errorText: _nameError,
                border: const OutlineInputBorder(),
              ),
            ),
            const SizedBox(height: 16),
            if (_isCleanUpdate) ...[
              SizedBox(
                width: double.infinity,
                child: FilledButton(
                  key: const Key('incoming-direct-overwrite-btn'),
                  onPressed: _busy
                      ? null
                      : () => Navigator.of(context).pop(IncomingDecision.overwrite()),
                  child: const Text('直接覆盖（更新本机文件）'),
                ),
              ),
              const SizedBox(height: 8),
            ] else ...[
              SizedBox(
                width: double.infinity,
                child: FilledButton(
                  style: FilledButton.styleFrom(backgroundColor: Colors.red.shade700, foregroundColor: Colors.white),
                  onPressed: _busy ? null : _confirmOverwriteWarning,
                  child: const Text('覆盖已有文件'),
                ),
              ),
              const SizedBox(height: 8),
            ],
            Row(
              children: [
                Expanded(
                  child: OutlinedButton(
                    onPressed: _busy ? null : _doRename,
                    child: const Text('改名保存'),
                  ),
                ),
                const SizedBox(width: 8),
                Expanded(
                  child: TextButton(
                    onPressed: _busy ? null : () => Navigator.of(context).pop(IncomingDecision.ignore()),
                    child: const Text('忽略此文件'),
                  ),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}
