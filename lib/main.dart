import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'screens/home_shell.dart';
import 'src/rust/api.dart';
import 'src/rust/frb_generated.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  await SystemChrome.setPreferredOrientations([
    DeviceOrientation.portraitUp,
  ]);
  SystemChrome.setSystemUIOverlayStyle(
    const SystemUiOverlayStyle(
      statusBarColor: Colors.transparent,
      statusBarIconBrightness: Brightness.dark,
      systemNavigationBarColor: Colors.white,
      systemNavigationBarIconBrightness: Brightness.dark,
    ),
  );

  await RustLib.init();
  try {
    final modelData = await rootBundle.load('assets/models/zero_dce.onnx');
    await initAiModel(modelBytes: modelData.buffer.asUint8List());
  } catch (_) {
    // Graceful fallback to classical pipeline if model asset fails to load.
  }
  runApp(const TuneCamApp());
}

class TuneCamApp extends StatelessWidget {
  const TuneCamApp({super.key});

  @override
  Widget build(BuildContext context) {
    const accent = Color(0xFFF5B971);
    return MaterialApp(
      title: 'TuneCam',
      debugShowCheckedModeBanner: false,
      theme: ThemeData(
        brightness: Brightness.light,
        scaffoldBackgroundColor: const Color(0xFFF5F6F8),
        colorScheme: const ColorScheme.light(
          primary: Color(0xFF0F1115),
          secondary: accent,
          surface: Colors.white,
        ),
        useMaterial3: true,
      ),
      home: const HomeShell(),
    );
  }
}
