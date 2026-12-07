import 'dart:async';
import 'dart:typed_data';

import 'package:camera/camera.dart';
import 'package:flutter/material.dart';
import 'package:image_picker/image_picker.dart';

import '../src/rust/api.dart';
import '../src/rust/processor.dart';
import 'home_shell.dart';
import 'result_screen.dart';

class CameraScreen extends StatefulWidget {
  final EnhancePreset initialPreset;

  const CameraScreen({
    super.key,
    this.initialPreset = EnhancePreset.natural,
  });

  @override
  State<CameraScreen> createState() => _CameraScreenState();
}

class _CameraScreenState extends State<CameraScreen>
    with WidgetsBindingObserver {
  final ImagePicker _picker = ImagePicker();

  List<CameraDescription> _cameras = [];
  int _selectedCameraIndex = 0;
  CameraController? _controller;
  FlashMode _flashMode = FlashMode.off;

  // Unlocked pro camera capabilities
  double _minZoom = 1.0;
  double _maxZoom = 1.0;
  double _currentZoom = 1.0;
  double _baseScaleZoom = 1.0;

  double _minExposure = 0.0;
  double _maxExposure = 0.0;
  double _currentExposure = 0.0;
  bool _showExposureSlider = false;

  bool _showGrid = true;
  bool _useAiAutoLight = true;
  int _timerSeconds = 0; // 0, 3, or 10
  int _countdownRemaining = 0;
  Timer? _countdownTimer;
  Offset? _focusPoint;
  Timer? _focusTimer;

  bool _isInitializing = true;
  String? _cameraError;

  // Immediate captured-photo review + live % enhancement state
  Uint8List? _capturedPreviewBytes;
  int _progressPercent = 0;
  String _progressStage = '';
  bool _cancelledProcessing = false;
  StreamSubscription<EnhanceProgress>? _progressSub;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _initCameras();
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _focusTimer?.cancel();
    _countdownTimer?.cancel();
    _progressSub?.cancel();
    _controller?.dispose();
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    final controller = _controller;
    if (controller == null || !controller.value.isInitialized) return;
    if (state == AppLifecycleState.inactive) {
      controller.dispose();
    } else if (state == AppLifecycleState.resumed) {
      if (_cameras.isNotEmpty) {
        _startCamera(_cameras[_selectedCameraIndex]);
      }
    }
  }

  Future<void> _initCameras() async {
    setState(() {
      _isInitializing = true;
      _cameraError = null;
    });
    try {
      _cameras = await availableCameras();
      if (_cameras.isEmpty) {
        setState(() {
          _isInitializing = false;
          _cameraError = 'No camera detected on this device.';
        });
        return;
      }
      await _startCamera(_cameras[_selectedCameraIndex]);
    } catch (e) {
      setState(() {
        _isInitializing = false;
        _cameraError = 'Camera unavailable: $e';
      });
    }
  }

  Future<void> _startCamera(CameraDescription camera) async {
    final prev = _controller;
    await prev?.dispose();

    // Unlock maximum supported sensor resolution (fallback to veryHigh if max throws).
    CameraController? next;
    for (final preset in [ResolutionPreset.max, ResolutionPreset.veryHigh]) {
      final candidate = CameraController(
        camera,
        preset,
        enableAudio: false,
        imageFormatGroup: ImageFormatGroup.jpeg,
      );
      try {
        await candidate.initialize();
        next = candidate;
        break;
      } catch (_) {
        await candidate.dispose();
      }
    }

    if (next == null) {
      if (!mounted) return;
      setState(() {
        _isInitializing = false;
        _cameraError = 'Could not initialize camera.';
      });
      return;
    }

    _controller = next;
    try {
      await next.setFlashMode(_flashMode);
    } catch (_) {}
    try {
      await next.setFocusMode(FocusMode.auto);
    } catch (_) {}

    double minZ = 1.0, maxZ = 1.0, minE = 0.0, maxE = 0.0;
    try {
      minZ = await next.getMinZoomLevel();
      maxZ = await next.getMaxZoomLevel();
    } catch (_) {}
    try {
      minE = await next.getMinExposureOffset();
      maxE = await next.getMaxExposureOffset();
    } catch (_) {}

    if (!mounted) return;
    setState(() {
      _minZoom = minZ;
      _maxZoom = maxZ.clamp(minZ, 8.0);
      _currentZoom = minZ;
      _minExposure = minE;
      _maxExposure = maxE;
      _currentExposure = 0.0;
      _isInitializing = false;
      _cameraError = null;
    });
  }

  Future<void> _setZoom(double zoom) async {
    final controller = _controller;
    if (controller == null || !controller.value.isInitialized) return;
    final clamped = zoom.clamp(_minZoom, _maxZoom);
    try {
      await controller.setZoomLevel(clamped);
      if (mounted) setState(() => _currentZoom = clamped);
    } catch (_) {}
  }

  Future<void> _setExposure(double ev) async {
    final controller = _controller;
    if (controller == null || !controller.value.isInitialized) return;
    final clamped = ev.clamp(_minExposure, _maxExposure);
    try {
      await controller.setExposureOffset(clamped);
      if (mounted) setState(() => _currentExposure = clamped);
    } catch (_) {}
  }

  Future<void> _onTapFocus(
    TapDownDetails details,
    BoxConstraints constraints,
  ) async {
    final controller = _controller;
    if (controller == null || !controller.value.isInitialized) return;
    final dx = (details.localPosition.dx / constraints.maxWidth).clamp(0.0, 1.0);
    final dy =
        (details.localPosition.dy / constraints.maxHeight).clamp(0.0, 1.0);

    setState(() => _focusPoint = details.localPosition);
    _focusTimer?.cancel();
    _focusTimer = Timer(const Duration(milliseconds: 1200), () {
      if (mounted) setState(() => _focusPoint = null);
    });

    try {
      await controller.setFocusPoint(Offset(dx, dy));
      await controller.setExposurePoint(Offset(dx, dy));
    } catch (_) {}
  }

  Future<void> _toggleFlash() async {
    final controller = _controller;
    if (controller == null || !controller.value.isInitialized) return;
    final nextMode = switch (_flashMode) {
      FlashMode.off => FlashMode.auto,
      FlashMode.auto => FlashMode.always,
      _ => FlashMode.off,
    };
    try {
      await controller.setFlashMode(nextMode);
      setState(() => _flashMode = nextMode);
    } catch (_) {}
  }

  Future<void> _switchCamera() async {
    if (_cameras.length < 2) return;
    _selectedCameraIndex = (_selectedCameraIndex + 1) % _cameras.length;
    setState(() => _isInitializing = true);
    await _startCamera(_cameras[_selectedCameraIndex]);
  }

  void _cycleTimer() {
    setState(() {
      _timerSeconds = switch (_timerSeconds) {
        0 => 3,
        3 => 10,
        _ => 0,
      };
    });
  }

  Future<void> _capturePhoto() async {
    final controller = _controller;
    if (controller == null ||
        !controller.value.isInitialized ||
        controller.value.isTakingPicture ||
        _capturedPreviewBytes != null ||
        _countdownRemaining > 0) {
      return;
    }

    if (_timerSeconds > 0) {
      setState(() => _countdownRemaining = _timerSeconds);
      _countdownTimer?.cancel();
      _countdownTimer = Timer.periodic(const Duration(seconds: 1), (t) async {
        if (!mounted) {
          t.cancel();
          return;
        }
        if (_countdownRemaining <= 1) {
          t.cancel();
          setState(() => _countdownRemaining = 0);
          await _executeCapture();
        } else {
          setState(() => _countdownRemaining--);
        }
      });
      return;
    }

    await _executeCapture();
  }

  Future<void> _executeCapture() async {
    final controller = _controller;
    if (controller == null || !controller.value.isInitialized) return;
    try {
      final file = await controller.takePicture();
      final bytes = await file.readAsBytes();
      await _processAndOpenResult(bytes);
    } catch (e) {
      _showError('Capture failed: $e');
    }
  }

  Future<void> _pickFromGallery() async {
    if (_capturedPreviewBytes != null) return;
    try {
      final picked = await _picker.pickImage(source: ImageSource.gallery);
      if (picked == null) return;
      final bytes = await picked.readAsBytes();
      await _processAndOpenResult(bytes);
    } catch (e) {
      _showError('Gallery import failed: $e');
    }
  }

  void _retakeFromPreview() {
    _cancelledProcessing = true;
    _progressSub?.cancel();
    _progressSub = null;
    setState(() {
      _capturedPreviewBytes = null;
      _progressPercent = 0;
      _progressStage = '';
    });
  }

  Future<void> _processAndOpenResult(Uint8List rawBytes) async {
    _cancelledProcessing = false;
    setState(() {
      _capturedPreviewBytes = rawBytes;
      _progressPercent = 5;
      _progressStage = 'Preparing photo...';
    });

    final initialPreset = widget.initialPreset;
    const initialStrength = 0.85;

    final stream = enhancePhotoWithProgress(
      imageBytes: rawBytes,
      preset: initialPreset,
      strength: initialStrength,
      useAiAutoLight: _useAiAutoLight,
      manual: const ManualAdjustments(
        exposure: 0,
        contrast: 0,
        warmth: 0,
        sharpen: 0,
      ),
    );

    _progressSub?.cancel();
    _progressSub = stream.listen(
      (event) async {
        if (!mounted || _cancelledProcessing) return;
        setState(() {
          _progressPercent = event.percent;
          _progressStage = event.stage;
        });
        final out = event.output;
        if (out != null) {
          _progressSub?.cancel();
          _progressSub = null;
          setState(() => _capturedPreviewBytes = null);
          await Navigator.of(context).push(
            MaterialPageRoute(
              builder: (_) => ResultScreen(
                rawInputBytes: rawBytes,
                initialOutput: out,
                initialPreset: initialPreset,
                initialStrength: initialStrength,
                initialUseAiAutoLight: _useAiAutoLight,
              ),
            ),
          );
          if (mounted) {
            Navigator.of(context).pop(
              CapturedSessionItem(
                rawBytes: rawBytes,
                output: out,
                preset: initialPreset,
                timestamp: DateTime.now(),
              ),
            );
          }
        }
      },
      onError: (e) {
        if (!mounted || _cancelledProcessing) return;
        setState(() => _capturedPreviewBytes = null);
        _showError('Enhancement failed: $e');
      },
    );
  }

  void _showError(String message) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text(message),
        backgroundColor: const Color(0xFF2B1D1D),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: const Color(0xFF0A0A0C),
      body: SafeArea(
        child: _capturedPreviewBytes != null
            ? _buildCapturedReviewOverlay()
            : _buildLiveCameraView(),
      ),
    );
  }

  Widget _buildCapturedReviewOverlay() {
    return Stack(
      fit: StackFit.expand,
      children: [
        // Show the exact photo the user just clicked so they can verify focus/framing
        ClipRRect(
          borderRadius: BorderRadius.circular(24),
          child: Image.memory(
            _capturedPreviewBytes!,
            fit: BoxFit.contain,
          ),
        ),

        // Top Retake bar
        Positioned(
          top: 14,
          left: 16,
          right: 16,
          child: Row(
            children: [
              GestureDetector(
                onTap: _retakeFromPreview,
                child: Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 14,
                    vertical: 8,
                  ),
                  decoration: BoxDecoration(
                    color: Colors.black.withValues(alpha: 0.68),
                    borderRadius: BorderRadius.circular(22),
                    border: Border.all(color: Colors.white24),
                  ),
                  child: const Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Icon(Icons.refresh_rounded, size: 17, color: Colors.white),
                      SizedBox(width: 6),
                      Text(
                        'Retake',
                        style: TextStyle(
                          fontSize: 13,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ],
          ),
        ),

        // Bottom live percentage progress card
        Positioned(
          left: 20,
          right: 20,
          bottom: 24,
          child: Container(
            padding: const EdgeInsets.all(16),
            decoration: BoxDecoration(
              color: const Color(0xFF141418).withValues(alpha: 0.92),
              borderRadius: BorderRadius.circular(20),
              border: Border.all(color: Colors.white12),
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                Row(
                  children: [
                    const Icon(
                      Icons.auto_awesome,
                      size: 16,
                      color: Color(0xFFF5B971),
                    ),
                    const SizedBox(width: 8),
                    Expanded(
                      child: Text(
                        _progressStage,
                        style: const TextStyle(
                          fontSize: 13,
                          fontWeight: FontWeight.w500,
                          color: Colors.white,
                        ),
                      ),
                    ),
                    Text(
                      '$_progressPercent%',
                      style: const TextStyle(
                        fontSize: 14,
                        fontWeight: FontWeight.w700,
                        color: Color(0xFFF5B971),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 10),
                ClipRRect(
                  borderRadius: BorderRadius.circular(6),
                  child: LinearProgressIndicator(
                    value: (_progressPercent / 100.0).clamp(0.0, 1.0),
                    minHeight: 6,
                    backgroundColor: Colors.white12,
                    valueColor: const AlwaysStoppedAnimation<Color>(
                      Color(0xFFF5B971),
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildLiveCameraView() {
    return Stack(
      fit: StackFit.expand,
      children: [
        // Camera Viewfinder with tap-to-focus & pinch-to-zoom
        _buildViewfinder(),

        // Rule-of-thirds 3x3 grid overlay
        if (_showGrid &&
            _controller != null &&
            _controller!.value.isInitialized)
          IgnorePointer(
            child: CustomPaint(painter: _GridPainter()),
          ),

        // Tap-to-focus reticle
        if (_focusPoint != null)
          Positioned(
            left: _focusPoint!.dx - 28,
            top: _focusPoint!.dy - 28,
            child: IgnorePointer(
              child: Container(
                width: 56,
                height: 56,
                decoration: BoxDecoration(
                  border: Border.all(
                    color: const Color(0xFFF5B971),
                    width: 1.8,
                  ),
                  borderRadius: BorderRadius.circular(10),
                ),
              ),
            ),
          ),

        // Self-timer countdown overlay
        if (_countdownRemaining > 0)
          Center(
            child: Container(
              width: 96,
              height: 96,
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                color: Colors.black.withValues(alpha: 0.68),
                border: Border.all(color: const Color(0xFFF5B971), width: 2),
              ),
              alignment: Alignment.center,
              child: Text(
                '$_countdownRemaining',
                style: const TextStyle(
                  fontSize: 44,
                  fontWeight: FontWeight.w800,
                  color: Color(0xFFF5B971),
                ),
              ),
            ),
          ),

        // Top Controls
        Positioned(
          top: 12,
          left: 16,
          right: 16,
          child: Row(
            children: [
              _CircleIconButton(
                icon: Icons.arrow_back_ios_new_rounded,
                onTap: () => Navigator.of(context).pop(),
              ),
              const SizedBox(width: 8),
              Container(
                padding: const EdgeInsets.symmetric(
                  horizontal: 12,
                  vertical: 6,
                ),
                decoration: BoxDecoration(
                  color: Colors.black.withValues(alpha: 0.58),
                  borderRadius: BorderRadius.circular(20),
                  border: Border.all(color: Colors.white12),
                ),
                child: const Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Icon(
                      Icons.auto_awesome,
                      size: 16,
                      color: Color(0xFFF5B971),
                    ),
                    SizedBox(width: 6),
                    Text(
                      'TuneCam',
                      style: TextStyle(
                        fontSize: 13,
                        fontWeight: FontWeight.w600,
                        letterSpacing: 0.3,
                      ),
                    ),
                  ],
                ),
              ),
              const SizedBox(width: 8),
              // AI Auto-Light toggle pill
              GestureDetector(
                onTap: () => setState(() => _useAiAutoLight = !_useAiAutoLight),
                child: Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 10,
                    vertical: 6,
                  ),
                  decoration: BoxDecoration(
                    color: _useAiAutoLight
                        ? const Color(0xFFF5B971).withValues(alpha: 0.22)
                        : Colors.black.withValues(alpha: 0.55),
                    borderRadius: BorderRadius.circular(20),
                    border: Border.all(
                      color: _useAiAutoLight
                          ? const Color(0xFFF5B971)
                          : Colors.white12,
                    ),
                  ),
                  child: Text(
                    _useAiAutoLight ? 'AI Light ON' : 'AI Light OFF',
                    style: TextStyle(
                      fontSize: 11,
                      fontWeight: FontWeight.w600,
                      color: _useAiAutoLight
                          ? const Color(0xFFF5B971)
                          : Colors.white60,
                    ),
                  ),
                ),
              ),
              const Spacer(),
              _CircleIconButton(
                icon: _timerSeconds == 0
                    ? Icons.timer_off_outlined
                    : (_timerSeconds == 3 ? Icons.timer_3 : Icons.timer_10),
                active: _timerSeconds > 0,
                onTap: _cycleTimer,
              ),
              const SizedBox(width: 8),
              _CircleIconButton(
                icon: _showGrid ? Icons.grid_on : Icons.grid_off,
                onTap: () => setState(() => _showGrid = !_showGrid),
              ),
              if (_maxExposure > _minExposure) ...[
                const SizedBox(width: 8),
                _CircleIconButton(
                  icon: Icons.exposure,
                  active: _showExposureSlider,
                  onTap: () =>
                      setState(() => _showExposureSlider = !_showExposureSlider),
                ),
              ],
              if (_controller != null && _controller!.value.isInitialized) ...[
                const SizedBox(width: 8),
                _CircleIconButton(
                  icon: switch (_flashMode) {
                    FlashMode.auto => Icons.flash_auto,
                    FlashMode.always => Icons.flash_on,
                    _ => Icons.flash_off,
                  },
                  onTap: _toggleFlash,
                ),
              ],
              if (_cameras.length > 1) ...[
                const SizedBox(width: 8),
                _CircleIconButton(
                  icon: Icons.cameraswitch_outlined,
                  onTap: _switchCamera,
                ),
              ],
            ],
          ),
        ),

        // Exposure slider + Zoom pills above shutter
        Positioned(
          left: 20,
          right: 20,
          bottom: 122,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              if (_showExposureSlider && _maxExposure > _minExposure)
                Container(
                  margin: const EdgeInsets.only(bottom: 10),
                  padding: const EdgeInsets.symmetric(
                    horizontal: 14,
                    vertical: 4,
                  ),
                  decoration: BoxDecoration(
                    color: Colors.black.withValues(alpha: 0.65),
                    borderRadius: BorderRadius.circular(20),
                    border: Border.all(color: Colors.white12),
                  ),
                  child: Row(
                    children: [
                      const Text(
                        'EV',
                        style: TextStyle(
                          fontSize: 12,
                          fontWeight: FontWeight.w600,
                          color: Color(0xFFF5B971),
                        ),
                      ),
                      Expanded(
                        child: Slider(
                          value: _currentExposure,
                          min: _minExposure,
                          max: _maxExposure,
                          activeColor: const Color(0xFFF5B971),
                          inactiveColor: Colors.white24,
                          onChanged: _setExposure,
                        ),
                      ),
                      Text(
                        _currentExposure.toStringAsFixed(1),
                        style: const TextStyle(fontSize: 12),
                      ),
                    ],
                  ),
                ),
              if (_maxZoom > _minZoom)
                Row(
                  mainAxisAlignment: MainAxisAlignment.center,
                  children: [
                    for (final z in [1.0, 2.0, 3.0])
                      if (z <= _maxZoom + 0.05)
                        Padding(
                          padding: const EdgeInsets.symmetric(horizontal: 5),
                          child: GestureDetector(
                            onTap: () => _setZoom(z),
                            child: Container(
                              padding: const EdgeInsets.symmetric(
                                horizontal: 11,
                                vertical: 5,
                              ),
                              decoration: BoxDecoration(
                                color: (_currentZoom - z).abs() < 0.25
                                    ? const Color(0xFFF5B971)
                                    : Colors.black.withValues(alpha: 0.55),
                                borderRadius: BorderRadius.circular(14),
                                border: Border.all(color: Colors.white12),
                              ),
                              child: Text(
                                '${z.toInt()}×',
                                style: TextStyle(
                                  fontSize: 12,
                                  fontWeight: FontWeight.w700,
                                  color: (_currentZoom - z).abs() < 0.25
                                      ? Colors.black
                                      : Colors.white,
                                ),
                              ),
                            ),
                          ),
                        ),
                  ],
                ),
            ],
          ),
        ),

        // Bottom Shutter & Gallery Bar
        Positioned(
          left: 0,
          right: 0,
          bottom: 24,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 28),
            child: Row(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              children: [
                _LabeledActionButton(
                  icon: Icons.photo_library_outlined,
                  label: 'Gallery',
                  onTap: _pickFromGallery,
                ),
                GestureDetector(
                  onTap: _capturePhoto,
                  child: Container(
                    width: 78,
                    height: 78,
                    padding: const EdgeInsets.all(4),
                    decoration: BoxDecoration(
                      shape: BoxShape.circle,
                      border: Border.all(
                        color: const Color(0xFFF5B971),
                        width: 3,
                      ),
                    ),
                    child: Container(
                      decoration: const BoxDecoration(
                        shape: BoxShape.circle,
                        color: Colors.white,
                      ),
                    ),
                  ),
                ),
                const SizedBox(
                  width: 68,
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Icon(
                        Icons.offline_bolt_outlined,
                        color: Colors.white54,
                        size: 20,
                      ),
                      SizedBox(height: 3),
                      Text(
                        'Offline',
                        style: TextStyle(
                          fontSize: 11,
                          color: Colors.white54,
                        ),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildViewfinder() {
    if (_isInitializing) {
      return const Center(
        child: CircularProgressIndicator(color: Color(0xFFF5B971)),
      );
    }
    if (_cameraError != null ||
        _controller == null ||
        !_controller!.value.isInitialized) {
      return Center(
        child: Padding(
          padding: const EdgeInsets.all(32),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              const Icon(
                Icons.no_photography_outlined,
                size: 48,
                color: Colors.white38,
              ),
              const SizedBox(height: 16),
              Text(
                _cameraError ?? 'Camera not ready',
                textAlign: TextAlign.center,
                style: const TextStyle(color: Colors.white70, fontSize: 14),
              ),
              const SizedBox(height: 20),
              OutlinedButton.icon(
                onPressed: _initCameras,
                icon: const Icon(Icons.refresh),
                label: const Text('Retry Camera'),
              ),
            ],
          ),
        ),
      );
    }

    return LayoutBuilder(
      builder: (context, constraints) {
        return GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTapDown: (d) => _onTapFocus(d, constraints),
          onScaleStart: (_) => _baseScaleZoom = _currentZoom,
          onScaleUpdate: (details) {
            if (details.scale != 1.0) {
              _setZoom(_baseScaleZoom * details.scale);
            }
          },
          child: ClipRRect(
            borderRadius: BorderRadius.circular(24),
            child: FittedBox(
              fit: BoxFit.cover,
              child: SizedBox(
                width: _controller!.value.previewSize?.height ?? 1080,
                height: _controller!.value.previewSize?.width ?? 1920,
                child: CameraPreview(_controller!),
              ),
            ),
          ),
        );
      },
    );
  }
}

class _GridPainter extends CustomPainter {
  @override
  void paint(Canvas canvas, Size size) {
    final paint = Paint()
      ..color = Colors.white.withValues(alpha: 0.18)
      ..strokeWidth = 0.8;
    for (int i = 1; i <= 2; i++) {
      final x = size.width * (i / 3.0);
      final y = size.height * (i / 3.0);
      canvas.drawLine(Offset(x, 0), Offset(x, size.height), paint);
      canvas.drawLine(Offset(0, y), Offset(size.width, y), paint);
    }
  }

  @override
  bool shouldRepaint(covariant CustomPainter oldDelegate) => false;
}

class _CircleIconButton extends StatelessWidget {
  final IconData icon;
  final VoidCallback onTap;
  final bool active;

  const _CircleIconButton({
    required this.icon,
    required this.onTap,
    this.active = false,
  });

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      onTap: onTap,
      child: Container(
        width: 38,
        height: 38,
        decoration: BoxDecoration(
          shape: BoxShape.circle,
          color: active
              ? const Color(0xFFF5B971).withValues(alpha: 0.25)
              : Colors.black.withValues(alpha: 0.55),
          border: Border.all(
            color: active ? const Color(0xFFF5B971) : Colors.white12,
          ),
        ),
        child: Icon(
          icon,
          size: 18,
          color: active ? const Color(0xFFF5B971) : Colors.white,
        ),
      ),
    );
  }
}

class _LabeledActionButton extends StatelessWidget {
  final IconData icon;
  final String label;
  final VoidCallback onTap;

  const _LabeledActionButton({
    required this.icon,
    required this.label,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      onTap: onTap,
      child: SizedBox(
        width: 68,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Container(
              width: 48,
              height: 48,
              decoration: BoxDecoration(
                color: Colors.white.withValues(alpha: 0.12),
                borderRadius: BorderRadius.circular(14),
                border: Border.all(color: Colors.white12),
              ),
              child: Icon(icon, color: Colors.white, size: 24),
            ),
            const SizedBox(height: 4),
            Text(
              label,
              style: const TextStyle(fontSize: 11, color: Colors.white70),
            ),
          ],
        ),
      ),
    );
  }
}
