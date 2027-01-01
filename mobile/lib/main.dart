import 'package:flutter/material.dart'; // ignore: deprecated_member_use
import 'package:flutter/services.dart';

import 'app_controller.dart';
import 'core/credential_store.dart';
import 'core/file_store.dart';
import 'core/prefs_store.dart';
import 'core/settings_store.dart';
import 'screens/file_list_screen.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  SystemChrome.setPreferredOrientations([
    DeviceOrientation.portraitUp,
    DeviceOrientation.portraitDown,
  ]);
  final prefs = await SharedPrefsStore.create();
  final app = AppController(
    fileStore: FileStore(),
    credentials: CredentialStore(KeystoreSecureStorageBackend(), prefs),
    settings: SettingsStore(prefs),
  );

  runApp(SafeWritingMobileApp(app: app));
  app.initialize(startSync: true).catchError((Object e) {
    app.showToast('初始化失败: $e', isError: true);
  });
}

class SafeWritingMobileApp extends StatefulWidget {
  final AppController app;

  const SafeWritingMobileApp({super.key, required this.app});

  @override
  State<SafeWritingMobileApp> createState() => _SafeWritingMobileAppState();
}

class _SafeWritingMobileAppState extends State<SafeWritingMobileApp>
    with WidgetsBindingObserver {
  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    widget.app.handleLifecycleState(state);
  }

  @override
  Widget build(BuildContext context) {
    const schemeSeed = Color(0xFF7C3AED);
    return ListenableBuilder(
      listenable: widget.app,
      builder: (context, _) => MaterialApp(
        title: 'Safe Writing',
        navigatorKey: widget.app.navigatorKey,
        scaffoldMessengerKey: widget.app.messengerKey,
        debugShowCheckedModeBanner: false,
        theme: ThemeData(
          useMaterial3: true,
          colorSchemeSeed: schemeSeed,
          brightness: Brightness.light,
        ),
        darkTheme: ThemeData(
          useMaterial3: true,
          colorSchemeSeed: schemeSeed,
          brightness: Brightness.dark,
        ),
        themeMode: widget.app.themeMode,
        home: FileListScreen(app: widget.app),
      ),
    );
  }
}
