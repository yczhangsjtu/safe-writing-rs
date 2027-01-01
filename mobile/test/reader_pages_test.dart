import 'package:flutter_test/flutter_test.dart';
import 'package:safe_writing_mobile/core/document_codec.dart';
import 'package:safe_writing_mobile/ui/reader_pages.dart';

void main() {
  test('paginatePassages splits long chapter into multiple bounded pages and short stays one', () {
    final shortPages = paginatePassages(
      passages: [PassageData(id: 0, title: '短章', content: '几行短文字。\n\n第二段。')],
      pageWidth: 360,
      pageHeight: 780,
    );
    expect(shortPages.length, 1);

    final longText = List.generate(40, (i) => '第 $i 段正文内容，包含足够长度的汉字用来测试分页切分效果，确保不会超过单页容量。').join('\n\n');
    final pages = paginatePassages(
      passages: [PassageData(id: 0, title: '长章', content: longText)],
      pageWidth: 360,
      pageHeight: 780,
      fontSize: 20,
    );
    expect(pages.length, greaterThan(2));
    for (final p in pages) {
      expect(p.markdown.trim(), isNotEmpty);
    }
    // A single very long paragraph without blank lines also splits without losing characters (ignoring whitespace).
    final hugePara = '字' * 3000;
    final splitPages = paginatePassages(
      passages: [PassageData(id: 0, title: '', content: hugePara)],
      pageWidth: 360,
      pageHeight: 780,
      fontSize: 20,
    );
    expect(splitPages.length, greaterThan(3));
    final joined = splitPages.map((p) => p.markdown.replaceAll('**', '')).join();
    expect(joined.replaceAll(RegExp(r'\s+'), ''), hugePara);
  });
}
