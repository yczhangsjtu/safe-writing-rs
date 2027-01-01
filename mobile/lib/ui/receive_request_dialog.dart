import 'dart:async';

import 'package:flutter/material.dart'; // ignore: deprecated_member_use

import '../core/sync_engine.dart';

class ReceiveRequestDialog extends StatefulWidget {
  final IncomingReceiveRequest req;

  const ReceiveRequestDialog({super.key, required this.req});

  @override
  State<ReceiveRequestDialog> createState() => _ReceiveRequestDialogState();
}

class _ReceiveRequestDialogState extends State<ReceiveRequestDialog> {
  bool _closed = false;

  @override
  void initState() {
    super.initState();
    unawaited(
      widget.req.finished.then((_) {
        if (mounted && !_closed) {
          _closed = true;
          Navigator.of(context).pop();
        }
      }),
    );
  }

  void _decide(bool approve) {
    if (_closed) return;
    _closed = true;
    widget.req.answer(approve);
    Navigator.of(context).pop();
  }

  @override
  Widget build(BuildContext context) {
    final sizeKb = (widget.req.size / 1024.0).toStringAsFixed(1);
    return AlertDialog(
      key: const Key('receive-request-dialog'),
      title: const Text('收到文件传输请求'),
      content: Text(
        '设备「${widget.req.peerName}」请求发送文件《${widget.req.bareName}》（$sizeKb KB）',
      ),
      actions: [
        TextButton(
          key: const Key('receive-reject-btn'),
          onPressed: () => _decide(false),
          child: const Text('拒绝'),
        ),
        FilledButton(
          key: const Key('receive-confirm-btn'),
          onPressed: () => _decide(true),
          child: const Text('确认接收'),
        ),
      ],
    );
  }
}
