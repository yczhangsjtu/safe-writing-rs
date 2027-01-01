import 'dart:math' as math;

import '../core/document_codec.dart';

class ReaderPage {
  final String markdown;
  final String chapterTitle;

  const ReaderPage({required this.markdown, required this.chapterTitle});
}

double _textUnits(String s) {
  var u = 0.0;
  for (final r in s.runes) {
    u += r < 128 ? 0.52 : 1.0;
  }
  return u;
}

int _blockLines(String block, double unitsPerLine) {
  var total = 0;
  for (final line in block.split('\n')) {
    final u = _textUnits(line);
    total += math.max(1, (u / unitsPerLine).ceil());
  }
  return total;
}

List<ReaderPage> paginatePassages({
  required List<PassageData> passages,
  required double pageWidth,
  required double pageHeight,
  double fontSize = 20,
}) {
  final availW = math.max(120.0, pageWidth - 56.0);
  final availH = math.max(180.0, pageHeight - 150.0);
  final unitsPerLine = (availW / (fontSize * 1.02)).clamp(7.0, 45.0).toDouble();
  final maxLines = (availH / (fontSize * 1.58)).floor().clamp(5, 60);

  final pages = <ReaderPage>[];
  final buffer = <String>[];
  var usedLines = 0.0;
  var currentChapter = '';

  void flush() {
    if (buffer.isEmpty) return;
    pages.add(ReaderPage(
      markdown: buffer.join('\n\n'),
      chapterTitle: currentChapter,
    ));
    buffer.clear();
    usedLines = 0;
  }

  void addBlock(String text, double cost, String chapter) {
    if (buffer.isEmpty) currentChapter = chapter;
    if (usedLines > 0 && usedLines + cost > maxLines) {
      flush();
      currentChapter = chapter;
    }
    if (cost > maxLines && !_looksLikeImage(text)) {
      final chunkUnits = unitsPerLine * maxLines * 0.86;
      for (final part in _splitLongText(text, chunkUnits)) {
        if (buffer.isEmpty) currentChapter = chapter;
        final c = _blockLines(part, unitsPerLine).toDouble() + 0.5;
        if (usedLines > 0 && usedLines + c > maxLines) {
          flush();
          currentChapter = chapter;
        }
        buffer.add(part);
        usedLines += c;
      }
      return;
    }
    buffer.add(text);
    usedLines += cost;
  }

  for (final p in passages) {
    final title = p.title.trim();
    final content = p.content.trim();
    if (title.isEmpty && content.isEmpty) continue;
    if (title.isNotEmpty) {
      final headingText = '**$title**';
      addBlock(headingText, 2.3, p.title);
      if (content.isEmpty) continue;
    }
    final parts = content.split(RegExp(r'\n\s*\n'));
    for (final raw in parts) {
      final block = raw.trim();
      if (block.isEmpty) continue;
      final lines = _blockLines(block, unitsPerLine).toDouble();
      final extra = _looksLikeImage(block) ? maxLines * 0.42 : 0.0;
      addBlock(block, lines + 0.55 + extra, p.title);
    }
  }
  flush();

  if (pages.isEmpty) {
    return const [ReaderPage(markdown: '', chapterTitle: '')];
  }
  return pages;
}

bool _looksLikeImage(String s) => s.contains('![');

List<String> _splitLongText(String text, double maxUnits) {
  final out = <String>[];
  var start = 0;
  final n = text.length;
  const breakChars = '。！？；，、.!?;，\n ';

  while (start < n) {
    var units = 0.0;
    var end = start;
    while (end < n && units < maxUnits) {
      final code = text.codeUnitAt(end);
      units += code < 128 ? 0.52 : 1.0;
      end++;
      if (end < n && code >= 0xD800 && code <= 0xDBFF) {
        end++;
      }
    }
    if (end < n) {
      final minCut = start + ((end - start) * 0.7).floor();
      for (var i = end - 1; i >= minCut; i--) {
        if (breakChars.contains(text[i])) {
          end = i + 1;
          break;
        }
      }
    }
    final piece = text.substring(start, end).trim();
    if (piece.isNotEmpty) out.add(piece);
    start = end;
    while (start < n && (text[start] == '\n' || text[start] == ' ')) {
      start++;
    }
  }
  return out;
}
