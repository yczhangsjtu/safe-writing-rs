import 'dart:async';

import 'package:flutter/material.dart'; // ignore: deprecated_member_use
import 'package:flutter/services.dart';

import '../core/settings_store.dart';
import '../session/vault_session.dart';
import '../ui/markdown_common.dart';
import '../ui/reader_pages.dart';

class ReaderScreen extends StatefulWidget {
  final VaultSession session;
  final SettingsStore settings;

  const ReaderScreen({
    super.key,
    required this.session,
    required this.settings,
  });

  @override
  State<ReaderScreen> createState() => _ReaderScreenState();
}

class _ReaderScreenState extends State<ReaderScreen>
    with WidgetsBindingObserver {
  List<ReaderPage> _pages = const [];
  PageController? _pageController;
  int _pageIndex = 0;
  int _initialSavedPage = 0;
  bool _posLoaded = false;
  bool _chromeVisible = false;
  double _fontSize = 20;
  String? _pagesKey;

  VaultSession get session => widget.session;

  Color get _paperBg => Theme.of(context).brightness == Brightness.dark
      ? const Color(0xFF141414)
      : const Color(0xFFF6F1E7);

  Color get _paperFg => Theme.of(context).brightness == Brightness.dark
      ? const Color(0xFFD6CFC2)
      : const Color(0xFF2C261F);

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    session.enterReadOnlyAndClearPassword();
    SystemChrome.setEnabledSystemUIMode(SystemUiMode.immersiveSticky);
    _loadPosition();
  }

  Future<void> _loadPosition() async {
    final pos = await widget.settings.loadReadPosition(session.bareName);
    if (!mounted) return;
    setState(() {
      _initialSavedPage = (pos?.passageIndex ?? 0).clamp(0, 1 << 30);
      _pageIndex = _initialSavedPage;
      _posLoaded = true;
      _pagesKey = null;
    });
  }

  void _ensurePagesFor(Size area) {
    final key =
        '${area.width.toStringAsFixed(1)}x${area.height.toStringAsFixed(1)}|${_fontSize.toStringAsFixed(1)}';
    if (_pagesKey == key && _pageController != null) return;
    final firstTime = _pagesKey == null && _pageController == null;
    final keepPage = _pageIndex;
    final newPages = paginatePassages(
      passages: session.doc.passages,
      pageWidth: area.width,
      pageHeight: area.height,
      fontSize: _fontSize,
      textScaler: MediaQuery.textScalerOf(context),
      imagesByDigest: session.doc.imagesByDigest,
    );
    final target = (firstTime ? _initialSavedPage : keepPage).clamp(
      0,
      newPages.length - 1,
    );
    final oldPc = _pageController;
    _pages = newPages;
    _pagesKey = key;
    _pageController = PageController(initialPage: target);
    _pageIndex = target;
    if (oldPc != null) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        oldPc.dispose();
        if (mounted) setState(() {});
      });
    }
  }

  void _goToPage(int target, {bool animate = true}) {
    if (target < 0 || target >= _pages.length) return;
    final pc = _pageController;
    if (pc == null || !pc.hasClients) return;
    if (animate) {
      pc.animateToPage(
        target,
        duration: const Duration(milliseconds: 220),
        curve: Curves.easeOut,
      );
    } else {
      pc.jumpToPage(target);
    }
  }

  void _onPageChanged(int index) {
    setState(() {
      _pageIndex = index;
      _chromeVisible = false;
    });
    _savePositionNow();
  }

  void _savePositionNow() {
    if (session.isLocked || _pages.isEmpty) return;
    final max = _pages.length > 1 ? _pages.length - 1 : 1;
    widget.settings.saveReadPosition(
      session.bareName,
      ReadPosition(
        passageIndex: _pageIndex,
        offset: _pageIndex.toDouble(),
        fraction: _pageIndex / max,
      ),
    );
  }

  int? _activeTocPassage(List<ReaderTocEntry> entries) {
    int? active;
    for (final e in entries) {
      if (e.pageIndex <= _pageIndex) active = e.passageIndex;
    }
    return active ?? (entries.isNotEmpty ? entries.first.passageIndex : null);
  }

  Future<void> _showTocSheet() async {
    if (!_posLoaded || _pages.isEmpty) return;
    final entries = buildReaderToc(session.doc.passages, _pages);
    final activePassage = _activeTocPassage(entries);
    final accent = Theme.of(context).colorScheme.primary;
    setState(() => _chromeVisible = false);
    await showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (sheetCtx) {
        final maxH = MediaQuery.sizeOf(sheetCtx).height * 0.72;
        return SafeArea(
          child: ConstrainedBox(
            constraints: BoxConstraints(maxHeight: maxH),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                Padding(
                  padding: const EdgeInsets.fromLTRB(20, 12, 8, 8),
                  child: Row(
                    children: [
                      Expanded(
                        child: Text(
                          '目录',
                          style: Theme.of(sheetCtx).textTheme.titleLarge,
                        ),
                      ),
                      IconButton(
                        tooltip: '关闭',
                        icon: const Icon(Icons.close),
                        onPressed: () => Navigator.of(sheetCtx).pop(),
                      ),
                    ],
                  ),
                ),
                const Divider(height: 1),
                Flexible(
                  child: entries.isEmpty
                      ? const Padding(
                          padding: EdgeInsets.all(32),
                          child: Text('暂无章节'),
                        )
                      : ListView.builder(
                          shrinkWrap: true,
                          itemCount: entries.length,
                          itemBuilder: (ctx, idx) {
                            final e = entries[idx];
                            final active = e.passageIndex == activePassage;
                            return ListTile(
                              key: ValueKey(
                                'reader-toc-item-${e.passageIndex}',
                              ),
                              selected: active,
                              title: Text(
                                e.title,
                                maxLines: 2,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  fontFamily: kFontFamily,
                                  fontWeight: active
                                      ? FontWeight.w700
                                      : FontWeight.w400,
                                  color: active ? accent : null,
                                ),
                              ),
                              trailing: Text(
                                '第 ${e.pageIndex + 1} 页',
                                style: TextStyle(
                                  fontSize: 12,
                                  color: Theme.of(ctx)
                                      .colorScheme
                                      .onSurfaceVariant,
                                ),
                              ),
                              onTap: () {
                                Navigator.of(sheetCtx).pop();
                                _goToPage(e.pageIndex, animate: false);
                              },
                            );
                          },
                        ),
                ),
              ],
            ),
          ),
        );
      },
    );
    if (mounted) {
      await SystemChrome.setEnabledSystemUIMode(SystemUiMode.immersiveSticky);
    }
  }

  void _changeFontSize(double delta) {
    final next = (_fontSize + delta).clamp(15.0, 30.0);
    if (next == _fontSize) return;
    _savePositionNow();
    setState(() => _fontSize = next);
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.paused ||
        state == AppLifecycleState.inactive) {
      _savePositionNow();
    }
  }

  @override
  void dispose() {
    _savePositionNow();
    WidgetsBinding.instance.removeObserver(this);
    _pageController?.dispose();
    SystemChrome.setEnabledSystemUIMode(SystemUiMode.edgeToEdge);
    super.dispose();
  }

  void _onTapUp(TapUpDetails details, double width) {
    if (!_posLoaded) return;
    final dx = details.localPosition.dx;
    if (dx < width * 0.25) {
      _goToPage(_pageIndex - 1);
    } else if (dx > width * 0.75) {
      _goToPage(_pageIndex + 1);
    } else {
      setState(() => _chromeVisible = !_chromeVisible);
    }
  }

  List<Widget> _buildPageItems(ReaderPage p) {
    final out = <Widget>[];
    for (final it in p.items) {
      if (it is ReaderLine) {
        out.add(
          SizedBox(
            height: it.heightPx,
            width: double.infinity,
            child: Text(
              it.text,
              style: it.style.copyWith(color: _paperFg),
              strutStyle: it.strutStyle,
              textScaler: it.textScaler,
              maxLines: 1,
              softWrap: false,
              overflow: TextOverflow.visible,
              textHeightBehavior: const TextHeightBehavior(
                applyHeightToFirstAscent: false,
                applyHeightToLastDescent: false,
              ),
            ),
          ),
        );
      } else if (it is ReaderGap) {
        out.add(SizedBox(height: it.heightPx, width: double.infinity));
      } else if (it is ReaderImageBox) {
        out.add(
          SizedBox(
            height: it.heightPx,
            width: double.infinity,
            child: Image.memory(it.bytes, fit: BoxFit.contain),
          ),
        );
      }
    }
    return out;
  }

  @override
  Widget build(BuildContext context) {
    final chromeBg = Theme.of(context).brightness == Brightness.dark
        ? const Color(0xEE222222)
        : const Color(0xF5F5F5F5);
    final currentPage =
        (_pages.isNotEmpty && _pageIndex >= 0 && _pageIndex < _pages.length)
        ? _pages[_pageIndex]
        : null;

    return Scaffold(
      backgroundColor: _paperBg,
      body: Stack(
        children: [
          if (!_posLoaded)
            const Center(child: CircularProgressIndicator())
          else
            LayoutBuilder(
              builder: (context, constraints) {
                final area = Size(constraints.maxWidth, constraints.maxHeight);
                _ensurePagesFor(area);
                final pc = _pageController;
                if (pc == null || _pages.isEmpty) {
                  return const Center(child: CircularProgressIndicator());
                }
                return GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onTapUp: (d) => _onTapUp(d, area.width),
                  child: PageView.builder(
                    key: const Key('reader-page-view'),
                    controller: pc,
                    itemCount: _pages.length,
                    onPageChanged: _onPageChanged,
                    itemBuilder: (context, idx) {
                      return Padding(
                        key: ValueKey('reader-page-$idx'),
                        padding: const EdgeInsets.fromLTRB(26, 44, 26, 52),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: _buildPageItems(_pages[idx]),
                        ),
                      );
                    },
                  ),
                );
              },
            ),
          if (_posLoaded && _pages.isNotEmpty)
            Positioned(
              left: 0,
              right: 0,
              bottom: 8,
              child: IgnorePointer(
                child: Center(
                  child: Text(
                    '${_pageIndex + 1} / ${_pages.length}',
                    key: const Key('reader-page-indicator'),
                    style: TextStyle(
                      fontFamily: kFontFamily,
                      fontSize: 11,
                      color: _paperFg.withValues(alpha: 0.55),
                    ),
                  ),
                ),
              ),
            ),
          if (_chromeVisible && currentPage != null)
            Positioned(
              top: 0,
              left: 0,
              right: 0,
              child: Material(
                color: chromeBg,
                elevation: 4,
                child: SafeArea(
                  bottom: false,
                  child: Padding(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 6,
                      vertical: 4,
                    ),
                    child: Row(
                      children: [
                        IconButton(
                          icon: const Icon(Icons.arrow_back),
                          tooltip: '返回文件列表',
                          onPressed: () => Navigator.of(context).maybePop(),
                        ),
                        Expanded(
                          child: InkWell(
                            key: const Key('reader-current-chapter-title'),
                            borderRadius: BorderRadius.circular(6),
                            onTap: _showTocSheet,
                            child: Padding(
                              padding: const EdgeInsets.symmetric(
                                vertical: 8,
                                horizontal: 4,
                              ),
                              child: Text(
                                currentPage.chapterTitle,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  fontFamily: kFontFamily,
                                  color: _paperFg,
                                  fontSize: 15,
                                ),
                              ),
                            ),
                          ),
                        ),
                        IconButton(
                          key: const Key('reader-toc-btn'),
                          tooltip: '目录',
                          icon: const Icon(Icons.format_list_bulleted),
                          onPressed: _showTocSheet,
                        ),
                        IconButton(
                          tooltip: '调小字号',
                          icon: const Icon(Icons.text_decrease),
                          onPressed: () => _changeFontSize(-2),
                        ),
                        IconButton(
                          tooltip: '调大字号',
                          icon: const Icon(Icons.text_increase),
                          onPressed: () => _changeFontSize(2),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          if (_chromeVisible)
            Positioned(
              left: 0,
              right: 0,
              bottom: 0,
              child: Material(
                color: chromeBg,
                elevation: 4,
                child: SafeArea(
                  top: false,
                  child: Row(
                    mainAxisAlignment: MainAxisAlignment.spaceEvenly,
                    children: [
                      TextButton.icon(
                        onPressed: _pageIndex > 0
                            ? () => _goToPage(_pageIndex - 1)
                            : null,
                        icon: const Icon(Icons.chevron_left),
                        label: const Text('上一页'),
                      ),
                      TextButton(
                        onPressed: () => setState(() => _chromeVisible = false),
                        child: const Text('关闭菜单'),
                      ),
                      TextButton.icon(
                        onPressed: _pageIndex < _pages.length - 1
                            ? () => _goToPage(_pageIndex + 1)
                            : null,
                        icon: const Icon(Icons.chevron_right),
                        label: const Text(
                          '下一页',
                          textDirection: TextDirection.rtl,
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
        ],
      ),
    );
  }
}
