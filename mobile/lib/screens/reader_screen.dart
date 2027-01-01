import 'dart:async';

import 'package:flutter/material.dart'; // ignore: deprecated_member_use
import 'package:flutter/services.dart';
import 'package:flutter_markdown_plus/flutter_markdown_plus.dart';

import '../core/settings_store.dart';
import '../session/vault_session.dart';
import '../ui/markdown_common.dart';
import '../ui/reader_pages.dart';

class ReaderScreen extends StatefulWidget {
  final VaultSession session;
  final SettingsStore settings;

  const ReaderScreen({super.key, required this.session, required this.settings});

  @override
  State<ReaderScreen> createState() => _ReaderScreenState();
}

class _ReaderScreenState extends State<ReaderScreen> with WidgetsBindingObserver {
  List<ReaderPage> _pages = const [];
  PageController? _pageController;
  int _pageIndex = 0;
  bool _chromeVisible = false;
  bool _ready = false;
  double _fontSize = 20;
  Timer? _posDebounce;
  bool _sizeInitialized = false;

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
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_sizeInitialized) return;
    _sizeInitialized = true;
    _pages = _computePages();
    _initPosition();
  }

  List<ReaderPage> _computePages() {
    final size = MediaQuery.sizeOf(context);
    return paginatePassages(
      passages: session.doc.passages,
      pageWidth: size.width,
      pageHeight: size.height,
      fontSize: _fontSize,
    );
  }

  Future<void> _initPosition() async {
    final pos = await widget.settings.loadReadPosition(session.bareName);
    if (!mounted) return;
    final maxIdx = _pages.length - 1;
    final initial = (pos?.passageIndex ?? 0).clamp(0, maxIdx);
    setState(() {
      _pageIndex = initial;
      _pageController = PageController(initialPage: initial);
      _ready = true;
    });
    _savePositionNow();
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
    _posDebounce?.cancel();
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

  Future<void> _changeFontSize(double delta) async {
    final next = (_fontSize + delta).clamp(15.0, 30.0);
    if (next == _fontSize) return;
    _posDebounce?.cancel();
    _savePositionNow();
    final oldPage = _pageIndex;
    setState(() {
      _fontSize = next;
      _pages = _computePages();
      final target = oldPage.clamp(0, _pages.length - 1);
      final oldPc = _pageController;
      _pageIndex = target;
      _pageController = PageController(initialPage: target);
      if (oldPc != null) {
        WidgetsBinding.instance.addPostFrameCallback((_) => oldPc.dispose());
      }
    });
    _savePositionNow();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.paused || state == AppLifecycleState.inactive) {
      _posDebounce?.cancel();
      _savePositionNow();
    }
  }

  @override
  void dispose() {
    _posDebounce?.cancel();
    _savePositionNow();
    WidgetsBinding.instance.removeObserver(this);
    _pageController?.dispose();
    SystemChrome.setEnabledSystemUIMode(SystemUiMode.edgeToEdge);
    super.dispose();
  }

  void _onTapUp(TapUpDetails details) {
    if (!_ready) return;
    final w = MediaQuery.sizeOf(context).width;
    final dx = details.localPosition.dx;
    if (dx < w * 0.25) {
      _goToPage(_pageIndex - 1);
    } else if (dx > w * 0.75) {
      _goToPage(_pageIndex + 1);
    } else {
      setState(() => _chromeVisible = !_chromeVisible);
    }
  }

  @override
  Widget build(BuildContext context) {
    final chromeBg = Theme.of(context).brightness == Brightness.dark
        ? const Color(0xEE222222)
        : const Color(0xF5F5F5F5);
    final pc = _pageController;
    final images = session.doc.imagesByDigest;
    final currentPage = _pages.isNotEmpty ? _pages[_pageIndex.clamp(0, _pages.length - 1)] : null;

    return Scaffold(
      backgroundColor: _paperBg,
      body: Stack(
        children: [
          if (pc == null || _pages.isEmpty)
            const Center(child: CircularProgressIndicator())
          else
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onTapUp: _onTapUp,
              child: PageView.builder(
                key: const Key('reader-page-view'),
                controller: pc,
                itemCount: _pages.length,
                onPageChanged: _onPageChanged,
                itemBuilder: (context, idx) {
                  final p = _pages[idx];
                  return Padding(
                    key: ValueKey('reader-page-$idx'),
                    padding: const EdgeInsets.fromLTRB(26, 46, 26, 46),
                    child: Align(
                      alignment: Alignment.topLeft,
                      child: ClipRect(
                        child: MarkdownBody(
                          data: p.markdown,
                          shrinkWrap: true,
                          selectable: false,
                          styleSheet: buildMarkdownStyleSheet(
                            context,
                            fontSize: _fontSize,
                            textColor: _paperFg,
                          ),
                          imageBuilder: buildDigestImageBuilder(images),
                          onTapLink: onMarkdownLinkTap,
                        ),
                      ),
                    ),
                  );
                },
              ),
            ),
          if (_ready && _pages.isNotEmpty)
            Positioned(
              left: 0,
              right: 0,
              bottom: 10,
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
                    padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 4),
                    child: Row(
                      children: [
                        IconButton(
                          icon: const Icon(Icons.arrow_back),
                          tooltip: '返回文件列表',
                          onPressed: () => Navigator.of(context).maybePop(),
                        ),
                        Expanded(
                          child: Text(
                            currentPage.chapterTitle,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(fontFamily: kFontFamily, color: _paperFg, fontSize: 15),
                          ),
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
                        onPressed: _pageIndex > 0 ? () => _goToPage(_pageIndex - 1) : null,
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
                        label: const Text('下一页', textDirection: TextDirection.rtl),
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
