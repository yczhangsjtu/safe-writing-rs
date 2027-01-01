import 'package:flutter/material.dart'; // ignore: deprecated_member_use
import 'package:flutter/services.dart';

import '../core/app_pin_store.dart';
import '../core/protected_password_vault.dart';

Future<bool> showAppPinVerifyDialog(
  BuildContext context, {
  required Future<bool> Function(String pin) verify,
  String? title,
  String? subtitle,
}) async {
  final pin = await showAppPinCollectVerifiedDialog(
    context,
    verify: verify,
    title: title,
    subtitle: subtitle,
  );
  return pin != null;
}

/// On success returns the verified PIN string (for deriving a key once), otherwise null.
Future<String?> showAppPinCollectVerifiedDialog(
  BuildContext context, {
  required Future<bool> Function(String pin) verify,
  String? title,
  String? subtitle,
}) {
  return showDialog<String?>(
    context: context,
    barrierDismissible: false,
    builder: (_) => _AppPinVerifyDialog(verify: verify, title: title, subtitle: subtitle),
  );
}

Future<String?> showAppPinNewPinDialog(
  BuildContext context, {
  required String title,
  required String subtitle,
  String submitText = '保存 PIN',
}) {
  return showDialog<String?>(
    context: context,
    barrierDismissible: false,
    builder: (_) => _AppPinNewPinDialog(
      title: title,
      subtitle: subtitle,
      submitText: submitText,
    ),
  );
}

class _AppPinVerifyDialog extends StatefulWidget {
  final Future<bool> Function(String pin) verify;
  final String? title;
  final String? subtitle;

  const _AppPinVerifyDialog({required this.verify, this.title, this.subtitle});

  @override
  State<_AppPinVerifyDialog> createState() => _AppPinVerifyDialogState();
}

class _AppPinVerifyDialogState extends State<_AppPinVerifyDialog> {
  final _controller = TextEditingController();
  bool _obscure = true;
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    if (_busy) return;
    final pin = _controller.text.trim();
    if (pin.isEmpty) {
      setState(() => _error = '请输入应用 PIN');
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    bool ok;
    try {
      ok = await widget.verify(pin);
    } on PinLockedOutException {
      if (mounted) Navigator.of(context).pop(false);
      return;
    }
    if (!mounted) return;
    if (ok) {
      Navigator.of(context).pop(pin);
      return;
    }
    setState(() {
      _busy = false;
      _error = '应用 PIN 不正确，请重新输入';
    });
    _controller.clear();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: Text(widget.title ?? '应用 PIN 验证'),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              widget.subtitle ?? '第 2 步 / 共 2 步：请输入应用 PIN',
              style: const TextStyle(fontSize: 13, height: 1.4),
            ),
            const SizedBox(height: 14),
            TextField(
              key: const Key('app-pin-input-field'),
              controller: _controller,
              autofocus: true,
              obscureText: _obscure,
              keyboardType: TextInputType.number,
              inputFormatters: [
                FilteringTextInputFormatter.digitsOnly,
                LengthLimitingTextInputFormatter(12),
              ],
              onSubmitted: (_) => _submit(),
              decoration: InputDecoration(
                labelText: '应用 PIN',
                border: const OutlineInputBorder(),
                counterText: '',
                errorText: _error,
                suffixIcon: IconButton(
                  onPressed: () => setState(() => _obscure = !_obscure),
                  icon: Icon(_obscure ? Icons.visibility_off : Icons.visibility),
                ),
              ),
            ),
          ],
        ),
      ),
      actions: [
        TextButton(
          key: const Key('app-pin-cancel-btn'),
          onPressed: _busy ? null : () => Navigator.of(context).pop(false),
          child: const Text('取消'),
        ),
        FilledButton(
          key: const Key('app-pin-submit-btn'),
          onPressed: _busy ? null : _submit,
          child: Text(_busy ? '验证中…' : '确定'),
        ),
      ],
    );
  }
}

class _AppPinNewPinDialog extends StatefulWidget {
  final String title;
  final String subtitle;
  final String submitText;

  const _AppPinNewPinDialog({
    required this.title,
    required this.subtitle,
    required this.submitText,
  });

  @override
  State<_AppPinNewPinDialog> createState() => _AppPinNewPinDialogState();
}

class _AppPinNewPinDialogState extends State<_AppPinNewPinDialog> {
  final _pin1 = TextEditingController();
  final _pin2 = TextEditingController();
  bool _obscure = true;
  String? _error;

  @override
  void dispose() {
    _pin1.dispose();
    _pin2.dispose();
    super.dispose();
  }

  void _submit() {
    final p1 = _pin1.text.trim();
    final p2 = _pin2.text.trim();
    if (!AppPinStore.isValidPinFormat(p1)) {
      setState(() => _error = '应用 PIN 需为 4–12 位纯数字');
      return;
    }
    if (p1 != p2) {
      setState(() => _error = '两次输入的应用 PIN 不一致');
      return;
    }
    Navigator.of(context).pop(p1);
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: Text(widget.title),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(widget.subtitle, style: const TextStyle(fontSize: 13, height: 1.4)),
            const SizedBox(height: 14),
            TextField(
              key: const Key('new-app-pin-field'),
              controller: _pin1,
              autofocus: true,
              obscureText: _obscure,
              keyboardType: TextInputType.number,
              inputFormatters: [
                FilteringTextInputFormatter.digitsOnly,
                LengthLimitingTextInputFormatter(12),
              ],
              decoration: InputDecoration(
                labelText: '新应用 PIN',
                border: const OutlineInputBorder(),
                counterText: '',
                errorText: _error,
              ),
            ),
            const SizedBox(height: 10),
            TextField(
              key: const Key('confirm-app-pin-field'),
              controller: _pin2,
              obscureText: _obscure,
              keyboardType: TextInputType.number,
              inputFormatters: [
                FilteringTextInputFormatter.digitsOnly,
                LengthLimitingTextInputFormatter(12),
              ],
              onSubmitted: (_) => _submit(),
              decoration: InputDecoration(
                labelText: '确认新应用 PIN',
                border: const OutlineInputBorder(),
                counterText: '',
                errorText: _error == null ? null : ' ',
              ),
            ),
            const SizedBox(height: 4),
            Align(
              alignment: Alignment.centerRight,
              child: TextButton.icon(
                onPressed: () => setState(() => _obscure = !_obscure),
                icon: Icon(_obscure ? Icons.visibility_off : Icons.visibility, size: 18),
                label: Text(_obscure ? '显示 PIN' : '隐藏 PIN', style: const TextStyle(fontSize: 12)),
              ),
            ),
          ],
        ),
      ),
      actions: [
        TextButton(
          key: const Key('new-app-pin-cancel-btn'),
          onPressed: () => Navigator.of(context).pop(null),
          child: const Text('取消'),
        ),
        FilledButton(
          key: const Key('new-app-pin-submit-btn'),
          onPressed: _submit,
          child: Text(widget.submitText),
        ),
      ],
    );
  }
}
