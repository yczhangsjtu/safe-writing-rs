import 'dart:typed_data';

import 'package:flutter/material.dart'; // ignore: deprecated_member_use
import 'package:flutter_markdown_plus/flutter_markdown_plus.dart';
import 'package:url_launcher/url_launcher.dart';

const String kFontFamily = 'LXGW WenKai';

MarkdownStyleSheet buildMarkdownStyleSheet(
  BuildContext context, {
  double fontSize = 18,
  Color? textColor,
}) {
  final base = MarkdownStyleSheet.fromTheme(Theme.of(context));
  final color = textColor ?? Theme.of(context).colorScheme.onSurface;
  final mono = TextStyle(
    fontFamily: 'monospace',
    fontSize: fontSize * 0.86,
    color: color,
  );
  return base.copyWith(
    p: TextStyle(
      fontFamily: kFontFamily,
      fontSize: fontSize,
      height: 1.65,
      color: color,
    ),
    h1: TextStyle(
      fontFamily: kFontFamily,
      fontSize: fontSize * 1.55,
      fontWeight: FontWeight.w700,
      height: 1.3,
      color: color,
    ),
    h2: TextStyle(
      fontFamily: kFontFamily,
      fontSize: fontSize * 1.32,
      fontWeight: FontWeight.w700,
      height: 1.35,
      color: color,
    ),
    h3: TextStyle(
      fontFamily: kFontFamily,
      fontSize: fontSize * 1.15,
      fontWeight: FontWeight.w600,
      height: 1.4,
      color: color,
    ),
    code: mono,
    blockquote: TextStyle(
      fontFamily: kFontFamily,
      fontSize: fontSize * 0.96,
      height: 1.6,
      fontStyle: FontStyle.italic,
      color: color.withValues(alpha: 0.82),
    ),
    codeblockDecoration: BoxDecoration(
      color: Theme.of(context).colorScheme.surfaceContainerHighest.withValues(alpha: 0.55),
      borderRadius: BorderRadius.circular(6),
    ),
    codeblockPadding: const EdgeInsets.all(10),
    pPadding: const EdgeInsets.symmetric(vertical: 4),
    blockquotePadding: const EdgeInsets.fromLTRB(12, 4, 8, 4),
  );
}

MarkdownImageBuilder buildDigestImageBuilder(
  Map<String, Uint8List> imagesByDigest,
) {
  return (Uri uri, String? title, String? alt) {
    var raw = uri.toString().trim();
    if (raw.startsWith('digest:')) raw = raw.substring(7);
    final key = raw.toLowerCase();
    if (imagesByDigest.containsKey(key)) {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 6),
        child: Image.memory(
          imagesByDigest[key]!,
          fit: BoxFit.contain,
          filterQuality: FilterQuality.medium,
        ),
      );
    }
    if (uri.scheme == 'http' || uri.scheme == 'https') {
      return Image.network(
        uri.toString(),
        errorBuilder: (_, _, _) => _imageFallback(alt ?? uri.toString()),
      );
    }
    return _imageFallback(alt ?? title ?? uri.toString());
  };
}

Widget _imageFallback(String label) => Container(
      margin: const EdgeInsets.symmetric(vertical: 4),
      padding: const EdgeInsets.all(10),
      decoration: BoxDecoration(
        borderRadius: BorderRadius.circular(6),
        border: Border.all(color: Colors.grey.withValues(alpha: 0.35)),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          const Icon(Icons.broken_image_outlined, size: 18, color: Colors.grey),
          const SizedBox(width: 8),
          Flexible(child: Text(label, style: const TextStyle(color: Colors.grey))),
        ],
      ),
    );

void onMarkdownLinkTap(String text, String? href, String title) {
  final target = href ?? '';
  if (target.startsWith('http://') || target.startsWith('https://')) {
    launchUrl(Uri.parse(target), mode: LaunchMode.externalApplication);
  }
}

String formatTimestamp(int unixSeconds) {
  final dt = DateTime.fromMillisecondsSinceEpoch(unixSeconds * 1000);
  String two(int n) => n.toString().padLeft(2, '0');
  return '${dt.year}-${two(dt.month)}-${two(dt.day)} ${two(dt.hour)}:${two(dt.minute)}:${two(dt.second)}';
}
