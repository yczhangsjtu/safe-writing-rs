import 'dart:io';

import 'package:flutter/material.dart'; // ignore: deprecated_member_use
import 'package:flutter_test/flutter_test.dart';
import 'package:safe_writing_mobile/core/document_codec.dart';
import 'package:safe_writing_mobile/core/file_store.dart';
import 'package:safe_writing_mobile/core/prefs_store.dart';
import 'package:safe_writing_mobile/core/settings_store.dart';
import 'package:safe_writing_mobile/session/vault_session.dart';
import 'package:safe_writing_mobile/screens/reader_screen.dart';
import 'package:safe_writing_mobile/ui/reader_pages.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  test('paginatePassages splits paragraphs at exact line boundaries to fill page blank space', () {
    final p1Lines = 2;
    final p1 = List.generate(p1Lines, (i) => '第一段第 $i 句简短内容。').join();
    final p2Body = '后续句子用来测试当剩余空间放不下整段时应当按行切分而不是整段推后。' * 40;
    final p2 = '第二段独特开头标记$p2Body';
    final passages = [
      PassageData(id: 0, title: '第一章 测试分页', content: '$p1\n\n$p2'),
    ];
    const pageW = 360.0;
    const pageH = 640.0;
    final pages = paginatePassages(
      passages: passages,
      pageWidth: pageW,
      pageHeight: pageH,
      fontSize: 20,
    );
    expect(pages.length, greaterThan(2), reason: 'content spans multiple pages');

    final budget = pageContentHeightBudget(pageHeight: pageH);
    for (final pg in pages) {
      expect(pg.totalHeightPx, lessThanOrEqualTo(budget + 0.01),
          reason: 'every page item pixel heights sum within budget');
      for (final item in pg.items) {
        expect(item.heightPx, greaterThan(0));
      }
    }

    // Page 1 must contain lines from the second paragraph (split, not moved wholesale to page 2).
    final page1Texts = pages[0].items.whereType<ReaderLine>().map((l) => l.text).join('\n');
    expect(page1Texts.contains('第二段独特开头标记'), isTrue,
        reason: 'next paragraph should start on current page instead of moving whole block');

    // Concatenated non-whitespace text across pages must preserve all source characters in order.
    final expectedPlain = '第一章测试分页$p1$p2'.replaceAll(RegExp(r'\s+'), '');
    final renderedPlain = pages
        .expand((pg) => pg.items.whereType<ReaderLine>())
        .map((l) => l.text)
        .join()
        .replaceAll(RegExp(r'\s+'), '');
    expect(renderedPlain, expectedPlain, reason: 'line split must not drop or duplicate characters');
  });

  testWidgets('every paginated page renders without RenderFlex overflow and last line fully visible',
      (tester) async {
    tester.view.physicalSize = const Size(360, 640);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.reset);

    final passages = <PassageData>[
      PassageData(
        id: 0,
        title: '第一章 很长的章节标题用来测试加粗样式与断行行为是否正常',
        content: List.generate(
          45,
          (i) => '第 $i 段混排 English words 与中文标点（引号“引号”）以及数字 1234567890，测试行高与间距在各种组合下均不应出现黄黑条纹或半行裁切。',
        ).join('\n\n'),
      ),
      PassageData(id: 1, title: '第二章 短章', content: '只有两行短内容。\n\n最后一段收尾。'),
    ];

    final tmpDir = Directory.systemTemp.createTempSync('sw-reader-overflow-test-');
    addTearDown(() {
      if (tmpDir.existsSync()) tmpDir.deleteSync(recursive: true);
    });
    final session = VaultSession(
      bareName: '测试溢出本',
      fileStore: FileStore(baseDir: tmpDir),
      password: 'pw',
      doc: SafeDocument.article(passages: passages),
    );

    await tester.pumpWidget(MaterialApp(
      home: ReaderScreen(session: session, settings: SettingsStore(InMemoryPrefsStore())),
    ));
    for (var i = 0; i < 20 && find.byKey(const Key('reader-page-view')).evaluate().isEmpty; i++) {
      await tester.pump(const Duration(milliseconds: 50));
    }
    await tester.pump(const Duration(milliseconds: 100));
    expect(find.byKey(const Key('reader-page-view')), findsOneWidget);

    final pv = tester.widget<PageView>(find.byType(PageView));
    final total = paginatePassages(passages: passages, pageWidth: 360, pageHeight: 640, fontSize: 20, textScaler: MediaQuery.textScalerOf(tester.element(find.byType(PageView)))).length;
    expect(total, greaterThan(3));

    for (var i = 0; i < total; i++) {
      pv.controller!.jumpToPage(i);
      await tester.pump(const Duration(milliseconds: 60));
      expect(tester.takeException(), isNull, reason: 'page $i must render without overflow exceptions');

      // Check visible page item bottom sits well above bottom footer area.
      final key = ValueKey('reader-page-$i');
      expect(find.byKey(key), findsWidgets);
      final boxFinder = find.descendant(of: find.byKey(key), matching: find.byType(SizedBox)).last;
      final bottom = tester.getBottomLeft(boxFinder).dy;
      expect(bottom, lessThanOrEqualTo(640 - 20),
          reason: 'page $i last item bottom ($bottom) must not touch/clip at bottom of screen');
    }

    session.dispose();
  });
}
