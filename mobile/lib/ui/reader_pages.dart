import 'dart:math' as math;
import 'dart:typed_data';

import 'package:flutter/painting.dart';
import 'package:flutter/widgets.dart';

import '../core/document_codec.dart';

abstract class ReaderItem {
  final double heightPx;
  const ReaderItem(this.heightPx);
}

class ReaderLine extends ReaderItem {
  final String text;
  final TextStyle style;
  final StrutStyle strutStyle;
  final TextScaler textScaler;
  final bool isHeading;

  const ReaderLine({
    required this.text,
    required this.style,
    required this.strutStyle,
    required this.textScaler,
    required double heightPx,
    this.isHeading = false,
  }) : super(heightPx);
}

class ReaderGap extends ReaderItem {
  const ReaderGap(super.heightPx);
}

class ReaderImageBox extends ReaderItem {
  final Uint8List bytes;

  const ReaderImageBox({required this.bytes, required double heightPx})
    : super(heightPx);
}

class ReaderPage {
  final List<ReaderItem> items;
  final String chapterTitle;
  final Set<int> passageIndices;

  const ReaderPage({
    required this.items,
    required this.chapterTitle,
    this.passageIndices = const <int>{},
  });

  double get totalHeightPx =>
      items.fold<double>(0.0, (s, it) => s + it.heightPx);
}

double pageContentHeightBudget({required double pageHeight}) =>
    math.max(120.0, pageHeight - 96.0 - 8.0);

double pageContentWidth({required double pageWidth}) =>
    math.max(120.0, pageWidth - 52.0);

class ReaderTocEntry {
  final int passageIndex;
  final String title;
  final int pageIndex;

  const ReaderTocEntry({
    required this.passageIndex,
    required this.title,
    required this.pageIndex,
  });
}

List<ReaderTocEntry> buildReaderToc(
  List<PassageData> passages,
  List<ReaderPage> pages,
) {
  final entries = <ReaderTocEntry>[];
  for (var i = 0; i < passages.length; i++) {
    final title = passages[i].title.trim();
    if (title.isEmpty) continue;
    var firstPage = -1;
    for (var p = 0; p < pages.length; p++) {
      if (pages[p].passageIndices.contains(i)) {
        firstPage = p;
        break;
      }
    }
    if (firstPage >= 0) {
      entries.add(
        ReaderTocEntry(passageIndex: i, title: title, pageIndex: firstPage),
      );
    }
  }
  return entries;
}

class _LineFactory {
  final double contentWidth;
  final String fontFamily;
  final TextScaler textScaler;
  final double bodyFontSize;

  _LineFactory({
    required this.contentWidth,
    required this.fontFamily,
    required this.textScaler,
    required this.bodyFontSize,
  });

  late final TextStyle bodyStyle = TextStyle(
    fontFamily: fontFamily,
    fontSize: bodyFontSize,
    fontWeight: FontWeight.w400,
  );
  late final StrutStyle bodyStrut = StrutStyle(
    fontFamily: fontFamily,
    fontSize: bodyFontSize,
    height: 1.52,
    forceStrutHeight: true,
    leadingDistribution: TextLeadingDistribution.even,
  );

  late final TextStyle headingStyle = TextStyle(
    fontFamily: fontFamily,
    fontSize: bodyFontSize + 2,
    fontWeight: FontWeight.w700,
  );
  late final StrutStyle headingStrut = StrutStyle(
    fontFamily: fontFamily,
    fontSize: bodyFontSize + 2,
    height: 1.42,
    forceStrutHeight: true,
    leadingDistribution: TextLeadingDistribution.even,
  );

  List<ReaderLine> layoutLines(String text, {required bool heading}) {
    final style = heading ? headingStyle : bodyStyle;
    final strut = heading ? headingStrut : bodyStrut;
    const tb = TextHeightBehavior(
      applyHeightToFirstAscent: false,
      applyHeightToLastDescent: false,
    );
    final tp = TextPainter(
      text: TextSpan(text: text, style: style),
      strutStyle: strut,
      textDirection: TextDirection.ltr,
      textScaler: textScaler,
      textHeightBehavior: tb,
    )..layout(maxWidth: contentWidth);
    final metrics = tp.computeLineMetrics();
    final lineBoxHeight = metrics.isEmpty
        ? style.fontSize! * 1.52
        : tp.height / metrics.length;
    final out = <ReaderLine>[];
    var offset = 0;
    for (var i = 0; i < metrics.length; i++) {
      var start = offset;
      var end = offset;
      if (offset < text.length) {
        final range = tp.getLineBoundary(TextPosition(offset: offset));
        start = range.start < offset ? offset : range.start;
        end = range.end < start ? start : range.end;
      }
      final s = text
          .substring(start, end)
          .replaceAll('\r', '')
          .replaceAll('\n', '')
          .trimRight();
      out.add(
        ReaderLine(
          text: s,
          style: style,
          strutStyle: strut,
          textScaler: textScaler,
          heightPx: lineBoxHeight,
          isHeading: heading,
        ),
      );
      offset = end;
      while (offset < text.length &&
          (text[offset] == '\n' || text[offset] == '\r')) {
        offset++;
      }
    }
    tp.dispose();
    return out;
  }
}

String _cleanInlineMarkdown(String raw) {
  var s = raw.replaceAll('**', '').replaceAll('__', '').replaceAll('`', '');
  s = s.replaceAllMapped(
    RegExp(r'^(\s*)-\s+', multiLine: true),
    (m) => '${m[1]}• ',
  );
  return s;
}

List<ReaderPage> paginatePassages({
  required List<PassageData> passages,
  required double pageWidth,
  required double pageHeight,
  double fontSize = 20,
  String fontFamily = 'LXGW WenKai',
  TextScaler textScaler = TextScaler.noScaling,
  Map<String, Uint8List>? imagesByDigest,
}) {
  final contentWidth = pageContentWidth(pageWidth: pageWidth);
  final maxPagePx = pageContentHeightBudget(pageHeight: pageHeight);
  final factory = _LineFactory(
    contentWidth: contentWidth,
    fontFamily: fontFamily,
    textScaler: textScaler,
    bodyFontSize: fontSize,
  );

  final paraGapPx = fontSize * 0.75;
  final headingGapPx = fontSize * 0.5;

  final pages = <ReaderPage>[];
  var curItems = <ReaderItem>[];
  var usedPx = 0.0;
  var curChapter = '';
  var curPassageIndices = <int>{};

  void flush() {
    while (curItems.isNotEmpty && curItems.last is ReaderGap) {
      curItems.removeLast();
    }
    if (curItems.isEmpty) {
      usedPx = 0.0;
      return;
    }
    pages.add(
      ReaderPage(
        items: List<ReaderItem>.of(curItems),
        chapterTitle: curChapter,
        passageIndices: Set<int>.unmodifiable(curPassageIndices),
      ),
    );
    curItems = <ReaderItem>[];
    curPassageIndices = <int>{};
    usedPx = 0.0;
  }

  void addGap(double gapPx) {
    if (usedPx + gapPx <= maxPagePx) {
      curItems.add(ReaderGap(gapPx));
      usedPx += gapPx;
    }
  }

  void packLineBlock({
    required List<ReaderLine> lines,
    required double gapAfterPx,
    required String chapter,
    required int passageIdx,
  }) {
    if (lines.isEmpty) return;
    var idx = 0;
    var guard = 0;
    while (idx < lines.length) {
      guard++;
      if (guard > 100000) break;
      if (curItems.isEmpty) curChapter = chapter;

      var sum = 0.0;
      var k = 0;
      while (idx + k < lines.length) {
        final h = lines[idx + k].heightPx;
        if (usedPx + sum + h > maxPagePx + 0.01) break;
        sum += h;
        k++;
      }

      final totalLeft = lines.length - idx;
      if (k >= totalLeft) {
        for (var i = 0; i < totalLeft; i++) {
          curItems.add(lines[idx + i]);
          curPassageIndices.add(passageIdx);
        }
        usedPx += sum;
        addGap(gapAfterPx);
        return;
      }

      if (k == 0) {
        flush();
        continue;
      }

      // Line-level paragraph split: fill current page with k lines and continue on next page.
      // Only adjust by 1 line when it prevents leaving a single orphan line on the next page.
      var placeK = k;
      if (totalLeft - placeK == 1 && placeK >= 3) {
        placeK -= 1;
      }

      for (var i = 0; i < placeK; i++) {
        curItems.add(lines[idx + i]);
        curPassageIndices.add(passageIdx);
        usedPx += lines[idx + i].heightPx;
      }
      flush();
      idx += placeK;
    }
  }

  for (var passageIdx = 0; passageIdx < passages.length; passageIdx++) {
    final p = passages[passageIdx];
    final title = p.title.trim();
    final content = p.content;

    if (title.isNotEmpty) {
      final headingLines = factory.layoutLines(
        _cleanInlineMarkdown(title),
        heading: true,
      );
      // Keep heading with following body: if page has too little room even for heading + gap, new page.
      if (usedPx > 0 &&
          usedPx +
                  headingLines.fold<double>(0, (s, l) => s + l.heightPx) +
                  headingGapPx >
              maxPagePx &&
          curItems.isNotEmpty) {
        // Only move heading if page is already more than half full so chapter breaks look natural.
        if (usedPx > maxPagePx * 0.35) flush();
      }
      packLineBlock(
        lines: headingLines,
        gapAfterPx: headingGapPx,
        chapter: p.title,
        passageIdx: passageIdx,
      );
    }

    final blocks = content.split(RegExp(r'\n\s*\n'));
    for (final rawBlock in blocks) {
      final block = rawBlock.trim();
      if (block.isEmpty) continue;

      final imgMatch = RegExp(r'!\[[^\]]*\]\(([^)]+)\)').firstMatch(block);
      if (imgMatch != null) {
        final digest = imgMatch.group(1)!.trim();
        final imgBytes = imagesByDigest?[digest];
        if (imgBytes != null && imgBytes.isNotEmpty) {
          flush();
          curChapter = p.title;
          curPassageIndices.add(passageIdx);
          final imgH = math.min(maxPagePx, math.max(80.0, maxPagePx * 0.82));
          curItems.add(ReaderImageBox(bytes: imgBytes, heightPx: imgH));
          usedPx += imgH;
          flush();
          curChapter = '';
          continue;
        }
      }

      final lines = factory.layoutLines(
        _cleanInlineMarkdown(block),
        heading: false,
      );
      packLineBlock(
        lines: lines,
        gapAfterPx: paraGapPx,
        chapter: p.title,
        passageIdx: passageIdx,
      );
    }
  }
  flush();

  if (pages.isEmpty) {
    return const [ReaderPage(items: [], chapterTitle: '')];
  }
  return pages;
}
