import 'dart:math';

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

Future<String?> showAppPinCollectVerifiedDialog(
  BuildContext context, {
  required Future<bool> Function(String pin) verify,
  String? title,
  String? subtitle,
}) {
  return showDialog<String?>(
    context: context,
    barrierDismissible: false,
    builder: (_) => _CustomPinDialog(
      mode: _PinDialogMode.verify,
      verify: verify,
      title: title ?? '应用 PIN 验证',
      subtitle: subtitle ?? '请输入应用 PIN',
    ),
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
    builder: (_) => _CustomPinDialog(
      mode: _PinDialogMode.setup,
      title: title,
      subtitle: subtitle,
      submitText: submitText,
    ),
  );
}

List<int> shuffledPinDigits(Random rng) {
  final list = List<int>.generate(10, (i) => i);
  list.shuffle(rng);
  return list;
}

enum _PinDialogMode { verify, setup }

class _CustomPinDialog extends StatefulWidget {
  final _PinDialogMode mode;
  final Future<bool> Function(String pin)? verify;
  final String title;
  final String subtitle;
  final String submitText;

  const _CustomPinDialog({
    required this.mode,
    required this.title,
    required this.subtitle,
    this.verify,
    this.submitText = '保存 PIN',
  });

  @override
  State<_CustomPinDialog> createState() => _CustomPinDialogState();
}

class _CustomPinDialogState extends State<_CustomPinDialog> {
  final Random _rng = Random.secure();
  late List<int> _digitsOrder;
  final List<int> _entered = <int>[];
  List<int> _firstPass = <int>[];
  int _pass = 0;
  bool _busy = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    _digitsOrder = shuffledPinDigits(_rng);
  }

  void _shuffleAgain() {
    _digitsOrder = shuffledPinDigits(_rng);
  }

  String get _phasePrompt {
    if (widget.mode == _PinDialogMode.setup) {
      return _pass == 0 ? '输入新 PIN（4–12 位数字）' : '再次输入新 PIN 确认';
    }
    return widget.subtitle;
  }

  void _pressDigit(int d) {
    if (_busy) return;
    HapticFeedback.selectionClick();
    if (_entered.length >= 12) return;
    setState(() {
      _entered.add(d);
      _error = null;
    });
  }

  void _backspace() {
    if (_busy || _entered.isEmpty) return;
    HapticFeedback.selectionClick();
    setState(() {
      _entered.removeLast();
    });
  }

  void _clearEntered() {
    _entered.clear();
  }

  void _cancel() {
    if (_busy) return;
    _clearEntered();
    _firstPass = <int>[];
    Navigator.of(context).pop(null);
  }

  Future<void> _confirm() async {
    if (_busy) return;
    if (widget.mode == _PinDialogMode.setup) {
      final pinStr = _entered.map((e) => '$e').join();
      if (_pass == 0) {
        if (!AppPinStore.isValidPinFormat(pinStr)) {
          setState(() {
            _error = 'PIN 需为 4–12 位数字';
            _clearEntered();
            _shuffleAgain();
          });
          return;
        }
        setState(() {
          _firstPass = List<int>.of(_entered);
          _clearEntered();
          _error = null;
          _pass = 1;
          _shuffleAgain();
        });
        return;
      }

      // Second pass confirmation.
      var same = _entered.length == _firstPass.length;
      if (same) {
        for (var i = 0; i < _entered.length; i++) {
          if (_entered[i] != _firstPass[i]) {
            same = false;
            break;
          }
        }
      }
      if (!same || !AppPinStore.isValidPinFormat(pinStr)) {
        setState(() {
          _error = '两次输入的 PIN 不一致，请重新输入';
          _clearEntered();
          _firstPass = <int>[];
          _pass = 0;
          _shuffleAgain();
        });
        return;
      }
      _clearEntered();
      _firstPass = <int>[];
      Navigator.of(context).pop(pinStr);
      return;
    }

    // Verify mode.
    if (_entered.isEmpty) return;
    final pinStr = _entered.map((e) => '$e').join();
    setState(() {
      _busy = true;
      _error = null;
    });
    bool ok = false;
    try {
      ok = await widget.verify!(pinStr);
    } on PinLockedOutException {
      _clearEntered();
      if (mounted) Navigator.of(context).pop(null);
      return;
    }
    _clearEntered();
    if (!mounted) return;
    if (ok) {
      Navigator.of(context).pop(pinStr);
    } else {
      setState(() {
        _busy = false;
        _error = '应用 PIN 不正确，请重新输入';
        _shuffleAgain();
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final padWidth = (MediaQuery.sizeOf(context).width - 96).clamp(240.0, 312.0).toDouble();
    Widget digitKey(int d) => Expanded(child: _PadKey(
          key: ValueKey('pin-digit-$d'),
          onTap: () => _pressDigit(d),
          child: Text(
            '$d',
            style: const TextStyle(fontSize: 24, fontWeight: FontWeight.w600),
          ),
        ));

    Widget gap() => const SizedBox(width: 9);

    final rows = <Widget>[
      Row(children: [digitKey(_digitsOrder[0]), gap(), digitKey(_digitsOrder[1]), gap(), digitKey(_digitsOrder[2])]),
      const SizedBox(height: 9),
      Row(children: [digitKey(_digitsOrder[3]), gap(), digitKey(_digitsOrder[4]), gap(), digitKey(_digitsOrder[5])]),
      const SizedBox(height: 9),
      Row(children: [digitKey(_digitsOrder[6]), gap(), digitKey(_digitsOrder[7]), gap(), digitKey(_digitsOrder[8])]),
      const SizedBox(height: 9),
      Row(children: [
        digitKey(_digitsOrder[9]),
        gap(),
        Expanded(
          child: SizedBox(
            height: 56,
            child: _PadKey(
              key: const Key('pin-key-backspace'),
              onTap: _backspace,
              child: const Icon(Icons.backspace_outlined, size: 22),
            ),
          ),
        ),
        gap(),
        Expanded(
          child: SizedBox(
            height: 56,
            child: _PadKey(
              key: const Key('pin-key-confirm'),
              onTap: _busy ? null : _confirm,
              backgroundColor: scheme.primary,
              foregroundColor: scheme.onPrimary,
              child: _busy
                  ? const SizedBox(
                      width: 22,
                      height: 22,
                      child: CircularProgressIndicator(strokeWidth: 2.4),
                    )
                  : const Icon(Icons.check, size: 26),
            ),
          ),
        ),
      ]),
    ];

    return Dialog(
      key: const Key('custom-pin-dialog'),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
      child: Padding(
        padding: const EdgeInsets.fromLTRB(20, 20, 20, 12),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Align(
              alignment: Alignment.centerLeft,
              child: Text(widget.title, style: const TextStyle(fontSize: 18, fontWeight: FontWeight.w600)),
            ),
            const SizedBox(height: 14),
            const Icon(Icons.lock_outline_rounded, size: 28),
            const SizedBox(height: 8),
            SizedBox(
              key: const Key('pin-pad-prompt'),
              width: padWidth,
              child: Text(
                _phasePrompt,
                textAlign: TextAlign.center,
                style: const TextStyle(fontSize: 14),
              ),
            ),
            const SizedBox(height: 12),
            SizedBox(
              key: const Key('custom-pin-pad'),
              width: padWidth,
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  for (final w in rows)
                    if (w is SizedBox && w.height != null)
                      w
                    else
                      SizedBox(height: 56, child: w),
                ],
              ),
            ),
            SizedBox(
              height: 28,
              child: _error != null
                  ? Text(
                      _error!,
                      key: const Key('pin-pad-error'),
                      style: TextStyle(color: Colors.red.shade700, fontSize: 12),
                    )
                  : null,
            ),
            Align(
              alignment: Alignment.centerRight,
              child: TextButton(
                key: const Key('pin-key-cancel'),
                onPressed: _busy ? null : _cancel,
                child: const Text('取消'),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _PadKey extends StatelessWidget {
  final VoidCallback? onTap;
  final Widget child;
  final Color? backgroundColor;
  final Color? foregroundColor;

  const _PadKey({
    super.key,
    required this.child,
    this.onTap,
    this.backgroundColor,
    this.foregroundColor,
  });

  @override
  Widget build(BuildContext context) {
    return Material(
      color: backgroundColor ?? Theme.of(context).colorScheme.surfaceContainerHighest,
      borderRadius: BorderRadius.circular(14),
      child: InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(14),
        child: Center(
          child: IconTheme(
            data: IconThemeData(color: foregroundColor),
            child: DefaultTextStyle.merge(
              style: TextStyle(color: foregroundColor),
              child: child,
            ),
          ),
        ),
      ),
    );
  }
}
