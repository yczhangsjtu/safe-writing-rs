import 'dart:io';

import 'package:flutter/material.dart'; // ignore: deprecated_member_use
import 'package:flutter_test/flutter_test.dart';
import 'package:safe_writing_mobile/app_controller.dart';
import 'package:safe_writing_mobile/core/credential_store.dart';
import 'package:safe_writing_mobile/core/document_codec.dart';
import 'package:safe_writing_mobile/core/file_store.dart';
import 'package:safe_writing_mobile/core/prefs_store.dart';
import 'package:safe_writing_mobile/core/protected_password_vault.dart';
import 'package:safe_writing_mobile/core/safe_crypto.dart';
import 'package:safe_writing_mobile/core/settings_store.dart';
import 'package:safe_writing_mobile/main.dart';
import 'package:safe_writing_mobile/screens/reader_screen.dart';
import 'package:safe_writing_mobile/session/vault_session.dart';
import 'package:safe_writing_mobile/ui/reader_pages.dart';

class _FakeTeeBridge extends FakeTeeKeyBridge {}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  List<PassageData> longPassages() {
    final body = List.generate(
      30,
      (i) => '第 $i 段正文内容，用来占据多页空间以便测试跨页跳转定位是否准确无误。',
    ).join('\n\n');
    return [
      PassageData(id: 0, title: '第一章 起风', content: body),
      PassageData(id: 1, title: '第二章 入林', content: body),
      PassageData(id: 2, title: '第三章 归途', content: '短章节内容。'),
    ];
  }

  test('buildReaderToc points each chapter to its first page', () {
    final passages = longPassages();
    final pages = paginatePassages(
      passages: passages,
      pageWidth: 360,
      pageHeight: 640,
      fontSize: 20,
    );
    final toc = buildReaderToc(passages, pages);
    expect(toc.length, 3);
    expect(toc[0].pageIndex, 0);
    expect(toc[1].pageIndex, greaterThan(toc[0].pageIndex));
    expect(toc[2].pageIndex, greaterThan(toc[1].pageIndex));
    for (final e in toc) {
      expect(
        pages[e.pageIndex].passageIndices.contains(e.passageIndex),
        isTrue,
      );
      final pageLines = pages[e.pageIndex].items
          .whereType<ReaderLine>()
          .map((l) => l.text)
          .join();
      expect(pageLines.contains(e.title.substring(0, 4)), isTrue);
    }
    expect(toc[2].pageIndex, lessThan(pages.length));
  });

  testWidgets(
    'reader opens TOC from button and chapter name and jumps to chapter page',
    (tester) async {
      tester.view.physicalSize = const Size(360, 640);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.reset);

      final tmpDir = Directory.systemTemp.createTempSync('sw-reader-toc-test-');
      addTearDown(() {
        if (tmpDir.existsSync()) tmpDir.deleteSync(recursive: true);
      });

      final passages = longPassages();
      final session = VaultSession(
        bareName: '目录测试本',
        fileStore: FileStore(baseDir: tmpDir),
        password: 'pw',
        doc: SafeDocument.article(passages: passages),
      );
      addTearDown(session.dispose);

      final settings = SettingsStore(InMemoryPrefsStore());
      await tester.pumpWidget(
        MaterialApp(
          theme: ThemeData(brightness: Brightness.light, useMaterial3: true),
          home: ReaderScreen(session: session, settings: settings),
        ),
      );
      for (
        var i = 0;
        i < 30 && find.byKey(const Key('reader-page-view')).evaluate().isEmpty;
        i++
      ) {
        await tester.pump(const Duration(milliseconds: 50));
      }
      await tester.pump(const Duration(milliseconds: 100));
      expect(find.byKey(const Key('reader-page-view')), findsOneWidget);

      final pages = paginatePassages(
        passages: passages,
        pageWidth: 360,
        pageHeight: 640,
        fontSize: 20,
        textScaler: MediaQuery.textScalerOf(
          tester.element(find.byType(PageView)),
        ),
      );
      final toc = buildReaderToc(passages, pages);
      final total = pages.length;

      Future<void> pumpFrames([int n = 10]) async {
        for (var i = 0; i < n; i++) {
          await tester.pump(const Duration(milliseconds: 60));
        }
      }

      Future<void> openChrome() async {
        if (find.byKey(const Key('reader-toc-btn')).evaluate().isEmpty) {
          await tester.tapAt(const Offset(180, 320));
          await pumpFrames(3);
        }
        expect(find.byKey(const Key('reader-toc-btn')), findsOneWidget);
      }

      await openChrome();
      await tester.tap(find.byKey(const Key('reader-toc-btn')));
      await pumpFrames(8);
      expect(find.text('目录'), findsOneWidget);
      for (var i = 0; i < 3; i++) {
        expect(find.byKey(ValueKey('reader-toc-item-$i')), findsOneWidget);
      }

      await tester.tap(
        find.byKey(ValueKey('reader-toc-item-${toc[1].passageIndex}')),
      );
      await pumpFrames(12);

      expect(tester.takeException(), isNull);
      expect(find.text('${toc[1].pageIndex + 1} / $total'), findsOneWidget);
      final saved = await settings.loadReadPosition('目录测试本');
      expect(saved, isNotNull);
      expect(saved!.passageIndex, toc[1].pageIndex);

      // Tapping the top-bar chapter name also opens TOC.
      await openChrome();
      await tester.tap(find.byKey(const Key('reader-current-chapter-title')));
      await pumpFrames(8);
      expect(find.text('目录'), findsOneWidget);
      await tester.tap(
        find.byKey(ValueKey('reader-toc-item-${toc[2].passageIndex}')),
      );
      await pumpFrames(12);
      expect(tester.takeException(), isNull);
      expect(find.text('${toc[2].pageIndex + 1} / $total'), findsOneWidget);
    },
  );

  test('SettingsStore and AppController persist theme mode', () async {
    final prefs = InMemoryPrefsStore();
    final settings = SettingsStore(prefs);
    expect(await settings.getThemeMode(), 'system');
    await settings.setThemeMode('dark');
    expect(await settings.getThemeMode(), 'dark');

    final app1 = AppController(
      fileStore: FileStore(
        baseDir: Directory.systemTemp.createTempSync('sw-theme-t1-'),
      ),
      credentials: CredentialStore(InMemorySecureStorageBackend(), prefs),
      settings: settings,
      teeBridge: _FakeTeeBridge(),
      kdf: (pw, s, it, l) async => deriveKeyForSalt(pw, s, it, l),
    );
    await app1.initialize(startSync: false);
    expect(app1.themeMode, ThemeMode.dark);
    await app1.setThemeMode(ThemeMode.light);
    expect(prefs.data['theme_mode'], 'light');
    app1.dispose();
  });

  testWidgets('file list theme sheet switches light and dark theme live', (
    tester,
  ) async {
    final prefs = InMemoryPrefsStore({'theme_mode': 'dark'});
    final app = AppController(
      fileStore: FileStore(
        baseDir: Directory.systemTemp.createTempSync('sw-theme-ui-'),
      ),
      credentials: CredentialStore(InMemorySecureStorageBackend(), prefs),
      settings: SettingsStore(prefs),
      teeBridge: _FakeTeeBridge(),
      kdf: (pw, s, it, l) async => deriveKeyForSalt(pw, s, it, l),
    );
    addTearDown(app.dispose);

    await tester.pumpWidget(SafeWritingMobileApp(app: app));
    await tester.runAsync(() => app.initialize(startSync: false));
    for (var i = 0; i < 15; i++) {
      await tester.pump(const Duration(milliseconds: 60));
    }

    ThemeMode currentMode() =>
        tester.widget<MaterialApp>(find.byType(MaterialApp)).themeMode ??
        ThemeMode.system;
    expect(currentMode(), ThemeMode.dark);

    await tester.tap(find.byKey(const Key('open-theme-settings-btn')));
    for (var i = 0; i < 8; i++) {
      await tester.pump(const Duration(milliseconds: 60));
    }
    expect(find.byKey(const Key('theme-option-dark')), findsOneWidget);
    await tester.tap(find.byKey(const Key('theme-option-light')));
    for (var i = 0; i < 10; i++) {
      await tester.pump(const Duration(milliseconds: 60));
    }
    expect(currentMode(), ThemeMode.light);
    expect(app.themeMode, ThemeMode.light);
    expect(prefs.data['theme_mode'], 'light');

    final ctx = tester.element(
      find.byKey(const Key('open-theme-settings-btn')),
    );
    expect(Theme.of(ctx).brightness, Brightness.light);

    await tester.tap(find.byKey(const Key('open-theme-settings-btn')));
    for (var i = 0; i < 8; i++) {
      await tester.pump(const Duration(milliseconds: 60));
    }
    await tester.tap(find.byKey(const Key('theme-option-dark')));
    for (var i = 0; i < 10; i++) {
      await tester.pump(const Duration(milliseconds: 60));
    }
    expect(currentMode(), ThemeMode.dark);
    final ctx2 = tester.element(
      find.byKey(const Key('open-theme-settings-btn')),
    );
    expect(Theme.of(ctx2).brightness, Brightness.dark);
  });
}
