import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:image_picker/image_picker.dart';

import '../src/rust/api.dart';
import '../src/rust/processor.dart';
import 'camera_screen.dart';
import 'result_screen.dart';

class CapturedSessionItem {
  final Uint8List rawBytes;
  final EnhanceOutput output;
  final EnhancePreset preset;
  final DateTime timestamp;

  const CapturedSessionItem({
    required this.rawBytes,
    required this.output,
    required this.preset,
    required this.timestamp,
  });
}

class HomeShell extends StatefulWidget {
  const HomeShell({super.key});

  @override
  State<HomeShell> createState() => _HomeShellState();
}

class _HomeShellState extends State<HomeShell> {
  final ImagePicker _picker = ImagePicker();

  int _tabIndex = 0; // 0 = Home, 1 = Gallery, 2 = About
  EnhancePreset _selectedPreset = EnhancePreset.natural;
  int _galleryFilter = 0; // 0 = All, 1 = AI Auto-Light, 2 = Portraits
  final List<CapturedSessionItem> _recentCaptures = [];

  bool _isImporting = false;

  Future<void> _openCamera({EnhancePreset? preset}) async {
    final activePreset = preset ?? _selectedPreset;
    final result = await Navigator.of(context).push<CapturedSessionItem>(
      MaterialPageRoute(
        builder: (_) => CameraScreen(initialPreset: activePreset),
      ),
    );
    if (result != null && mounted) {
      setState(() {
        _recentCaptures.insert(0, result);
      });
    }
  }

  Future<void> _pickFromGallery({EnhancePreset? preset}) async {
    if (_isImporting) return;
    final activePreset = preset ?? _selectedPreset;
    try {
      final picked = await _picker.pickImage(source: ImageSource.gallery);
      if (picked == null) return;
      setState(() => _isImporting = true);
      final bytes = await picked.readAsBytes();
      final output = await enhancePhoto(
        imageBytes: bytes,
        preset: activePreset,
        strength: 0.85,
        useAiAutoLight: true,
        manual: const ManualAdjustments(
          exposure: 0,
          contrast: 0,
          warmth: 0,
          sharpen: 0,
        ),
      );
      if (!mounted) return;
      setState(() => _isImporting = false);
      final item = CapturedSessionItem(
        rawBytes: bytes,
        output: output,
        preset: activePreset,
        timestamp: DateTime.now(),
      );
      setState(() => _recentCaptures.insert(0, item));
      await Navigator.of(context).push(
        MaterialPageRoute(
          builder: (_) => ResultScreen(
            rawInputBytes: bytes,
            initialOutput: output,
            initialPreset: activePreset,
            initialStrength: 0.85,
            initialUseAiAutoLight: true,
          ),
        ),
      );
    } catch (e) {
      if (mounted) {
        setState(() => _isImporting = false);
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text('Gallery import failed: $e')),
        );
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: const Color(0xFFF5F6F8),
      body: SafeArea(
        bottom: false,
        child: Stack(
          children: [
            IndexedStack(
              index: _tabIndex,
              children: [
                _buildHomeTab(),
                _buildGalleryTab(),
                _buildAboutTab(),
              ],
            ),

            // Curved Floating Bottom Navigation Bar with Elevated Center Capture Button
            Positioned(
              left: 0,
              right: 0,
              bottom: 0,
              child: _buildBottomNavBar(),
            ),

            if (_isImporting)
              Container(
                color: Colors.black.withValues(alpha: 0.45),
                child: Center(
                  child: Container(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 24,
                      vertical: 20,
                    ),
                    decoration: BoxDecoration(
                      color: Colors.white,
                      borderRadius: BorderRadius.circular(20),
                    ),
                    child: const Column(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        CircularProgressIndicator(color: Color(0xFF0F1115)),
                        SizedBox(height: 14),
                        Text(
                          'Enhancing offline in Rust...',
                          style: TextStyle(
                            color: Color(0xFF0F1115),
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
          ],
        ),
      ),
    );
  }

  Widget _buildHomeTab() {
    return SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(18, 12, 18, 118),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          // Top Header Bar
          Row(
            children: [
              Container(
                width: 38,
                height: 38,
                decoration: BoxDecoration(
                  color: const Color(0xFF0F1115),
                  borderRadius: BorderRadius.circular(11),
                ),
                child: const Icon(
                  Icons.camera_outlined,
                  color: Color(0xFFF5B971),
                  size: 20,
                ),
              ),
              const SizedBox(width: 10),
              const Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    'TuneCam',
                    style: TextStyle(
                      fontSize: 16,
                      fontWeight: FontWeight.w700,
                      color: Color(0xFF0F1115),
                    ),
                  ),
                  Row(
                    children: [
                      Icon(Icons.circle, size: 7, color: Color(0xFF22C55E)),
                      SizedBox(width: 5),
                      Text(
                        'OFFLINE AI READY',
                        style: TextStyle(
                          fontSize: 10,
                          fontWeight: FontWeight.w600,
                          letterSpacing: 0.6,
                          color: Color(0xFF6B7280),
                        ),
                      ),
                    ],
                  ),
                ],
              ),
              const Spacer(),
              Container(
                padding: const EdgeInsets.symmetric(
                  horizontal: 12,
                  vertical: 7,
                ),
                decoration: BoxDecoration(
                  color: Colors.white,
                  borderRadius: BorderRadius.circular(20),
                  border: Border.all(color: const Color(0xFFE5E7EB)),
                ),
                child: const Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Icon(
                      Icons.offline_bolt_rounded,
                      size: 15,
                      color: Color(0xFF0F1115),
                    ),
                    SizedBox(width: 5),
                    Text(
                      '100% Local',
                      style: TextStyle(
                        fontSize: 12,
                        fontWeight: FontWeight.w600,
                        color: Color(0xFF0F1115),
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),

          const SizedBox(height: 16),

          // Hero Studio Card
          Container(
            padding: const EdgeInsets.all(18),
            decoration: BoxDecoration(
              color: Colors.white,
              borderRadius: BorderRadius.circular(24),
              border: Border.all(color: const Color(0xFFE6E8EC)),
              boxShadow: [
                BoxShadow(
                  color: Colors.black.withValues(alpha: 0.04),
                  blurRadius: 16,
                  offset: const Offset(0, 6),
                ),
              ],
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                // Studio Lens Graphic Banner
                Container(
                  height: 132,
                  width: double.infinity,
                  decoration: BoxDecoration(
                    gradient: const LinearGradient(
                      colors: [Color(0xFFF3F4F6), Color(0xFFE5E7EB)],
                      begin: Alignment.topLeft,
                      end: Alignment.bottomRight,
                    ),
                    borderRadius: BorderRadius.circular(18),
                  ),
                  child: Stack(
                    alignment: Alignment.center,
                    children: [
                      const Text(
                        'TUNECAM',
                        style: TextStyle(
                          fontSize: 44,
                          fontWeight: FontWeight.w900,
                          letterSpacing: 6,
                          color: Color(0x140F1115),
                        ),
                      ),
                      Container(
                        width: 82,
                        height: 82,
                        decoration: BoxDecoration(
                          shape: BoxShape.circle,
                          color: const Color(0xFF0F1115),
                          border: Border.all(
                            color: const Color(0xFFF5B971),
                            width: 3,
                          ),
                          boxShadow: [
                            BoxShadow(
                              color: Colors.black.withValues(alpha: 0.18),
                              blurRadius: 16,
                              offset: const Offset(0, 8),
                            ),
                          ],
                        ),
                        child: const Icon(
                          Icons.camera_alt_rounded,
                          color: Color(0xFFF5B971),
                          size: 36,
                        ),
                      ),
                    ],
                  ),
                ),

                const SizedBox(height: 16),

                Row(
                  crossAxisAlignment: CrossAxisAlignment.center,
                  children: [
                    const Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            'READY TO SHOOT',
                            style: TextStyle(
                              fontSize: 18,
                              fontWeight: FontWeight.w800,
                              letterSpacing: 0.3,
                              color: Color(0xFF0F1115),
                            ),
                          ),
                          SizedBox(height: 3),
                          Text(
                            'Zero-DCE++ & face-safe Rust active.',
                            style: TextStyle(
                              fontSize: 12.5,
                              color: Color(0xFF6B7280),
                            ),
                          ),
                        ],
                      ),
                    ),
                    const SizedBox(width: 10),
                    FilledButton(
                      onPressed: () => _openCamera(),
                      style: FilledButton.styleFrom(
                        backgroundColor: const Color(0xFF0F1115),
                        foregroundColor: Colors.white,
                        padding: const EdgeInsets.symmetric(
                          horizontal: 18,
                          vertical: 12,
                        ),
                        shape: RoundedRectangleBorder(
                          borderRadius: BorderRadius.circular(24),
                        ),
                      ),
                      child: const Text(
                        'Open Camera',
                        style: TextStyle(
                          fontSize: 13,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ),
                  ],
                ),

                const SizedBox(height: 16),
                const Divider(height: 1, color: Color(0xFFEDEFF2)),
                const SizedBox(height: 14),

                // 3-Column Telemetry Strip
                const Row(
                  children: [
                    Expanded(
                      child: _TelemetryItem(
                        icon: Icons.hd_outlined,
                        label: 'Sensor',
                        value: 'Max Res',
                      ),
                    ),
                    Expanded(
                      child: _TelemetryItem(
                        icon: Icons.auto_fix_high_outlined,
                        label: 'AI Engine',
                        value: 'Zero-DCE++',
                      ),
                    ),
                    Expanded(
                      child: _TelemetryItem(
                        icon: Icons.face_retouching_natural,
                        label: 'Skin Mask',
                        value: 'Skin-Safe',
                      ),
                    ),
                  ],
                ),
              ],
            ),
          ),

          const SizedBox(height: 22),

          // Section Header: QUICK AI PRESETS
          const Row(
            children: [
              Text(
                'QUICK AI PRESETS',
                style: TextStyle(
                  fontSize: 14,
                  fontWeight: FontWeight.w800,
                  letterSpacing: 0.6,
                  color: Color(0xFF0F1115),
                ),
              ),
              Spacer(),
              Text(
                'One-Tap',
                style: TextStyle(
                  fontSize: 12.5,
                  color: Color(0xFF6B7280),
                  fontWeight: FontWeight.w500,
                ),
              ),
            ],
          ),

          const SizedBox(height: 12),

          // 2x2 Quick AI Presets Grid
          GridView.count(
            crossAxisCount: 2,
            shrinkWrap: true,
            physics: const NeverScrollableScrollPhysics(),
            mainAxisSpacing: 12,
            crossAxisSpacing: 12,
            childAspectRatio: 1.25,
            children: [
              _QuickPresetCard(
                icon: Icons.wb_sunny_outlined,
                title: 'Natural\nStudio',
                subtitle: 'Balanced light & clarity',
                selected: _selectedPreset == EnhancePreset.natural,
                onTap: () {
                  setState(() => _selectedPreset = EnhancePreset.natural);
                  _openCamera(preset: EnhancePreset.natural);
                },
              ),
              _QuickPresetCard(
                icon: Icons.face_outlined,
                title: 'Warm\nPortrait',
                subtitle: 'Skin-safe golden tone',
                selected: _selectedPreset == EnhancePreset.warmPortrait,
                onTap: () {
                  setState(() => _selectedPreset = EnhancePreset.warmPortrait);
                  _openCamera(preset: EnhancePreset.warmPortrait);
                },
              ),
              _QuickPresetCard(
                icon: Icons.contrast_rounded,
                title: 'Punchy\nHDR',
                subtitle: 'Deep contrast & pop',
                selected: _selectedPreset == EnhancePreset.punchy,
                onTap: () {
                  setState(() => _selectedPreset = EnhancePreset.punchy);
                  _openCamera(preset: EnhancePreset.punchy);
                },
              ),
              _QuickPresetCard(
                icon: Icons.photo_library_outlined,
                title: 'Import\nGallery',
                subtitle: 'Enhance existing photo',
                selected: false,
                onTap: () => _pickFromGallery(),
              ),
            ],
          ),
        ],
      ),
    );
  }

  Widget _buildGalleryTab() {
    final filtered = _recentCaptures.where((item) {
      if (_galleryFilter == 1) return item.output.aiAutoLightApplied;
      if (_galleryFilter == 2) return item.preset == EnhancePreset.warmPortrait;
      return true;
    }).toList();

    return SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(18, 12, 18, 118),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          // Gallery Hero Banner
          Container(
            width: double.infinity,
            padding: const EdgeInsets.all(20),
            decoration: BoxDecoration(
              gradient: const LinearGradient(
                colors: [Color(0xFF14161B), Color(0xFF232730)],
                begin: Alignment.topLeft,
                end: Alignment.bottomRight,
              ),
              borderRadius: BorderRadius.circular(24),
            ),
            child: Row(
              children: [
                const Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        'RECENT EDITS',
                        style: TextStyle(
                          fontSize: 20,
                          fontWeight: FontWeight.w800,
                          letterSpacing: 0.8,
                          color: Colors.white,
                        ),
                      ),
                      SizedBox(height: 4),
                      Text(
                        'This session\'s enhanced photos. Tap + to import from your phone gallery.',
                        style: TextStyle(
                          fontSize: 12.5,
                          color: Colors.white70,
                        ),
                      ),
                    ],
                  ),
                ),
                const SizedBox(width: 12),
                GestureDetector(
                  onTap: () => _pickFromGallery(),
                  child: Container(
                    width: 46,
                    height: 46,
                    decoration: const BoxDecoration(
                      shape: BoxShape.circle,
                      color: Color(0xFFF5B971),
                    ),
                    child: const Icon(
                      Icons.add_photo_alternate_outlined,
                      color: Colors.black,
                    ),
                  ),
                ),
              ],
            ),
          ),

          const SizedBox(height: 16),

          // Filter Chips
          SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Row(
              children: [
                _FilterPill(
                  label: 'See All',
                  selected: _galleryFilter == 0,
                  onTap: () => setState(() => _galleryFilter = 0),
                ),
                const SizedBox(width: 8),
                _FilterPill(
                  label: 'AI Auto-Light',
                  selected: _galleryFilter == 1,
                  onTap: () => setState(() => _galleryFilter = 1),
                ),
                const SizedBox(width: 8),
                _FilterPill(
                  label: 'Portraits',
                  selected: _galleryFilter == 2,
                  onTap: () => setState(() => _galleryFilter = 2),
                ),
              ],
            ),
          ),

          const SizedBox(height: 18),

          Row(
            children: [
              const Text(
                'RECENT EDITS',
                style: TextStyle(
                  fontSize: 14,
                  fontWeight: FontWeight.w800,
                  letterSpacing: 0.6,
                  color: Color(0xFF0F1115),
                ),
              ),
              const Spacer(),
              TextButton(
                onPressed: () => _pickFromGallery(),
                child: const Text(
                  'Import New',
                  style: TextStyle(
                    fontSize: 12.5,
                    fontWeight: FontWeight.w600,
                    color: Color(0xFF0F1115),
                  ),
                ),
              ),
            ],
          ),

          const SizedBox(height: 8),

          if (filtered.isEmpty)
            Container(
              width: double.infinity,
              padding: const EdgeInsets.symmetric(vertical: 42, horizontal: 20),
              decoration: BoxDecoration(
                color: Colors.white,
                borderRadius: BorderRadius.circular(20),
                border: Border.all(color: const Color(0xFFE6E8EC)),
              ),
              child: Column(
                children: [
                  const Icon(
                    Icons.photo_library_outlined,
                    size: 42,
                    color: Color(0xFF9CA3AF),
                  ),
                  const SizedBox(height: 12),
                  const Text(
                    'No recent edits yet',
                    style: TextStyle(
                      fontSize: 15,
                      fontWeight: FontWeight.w700,
                      color: Color(0xFF0F1115),
                    ),
                  ),
                  const SizedBox(height: 4),
                  const Text(
                    'Tap Capture below or Import from Gallery to enhance a photo offline.',
                    textAlign: TextAlign.center,
                    style: TextStyle(fontSize: 12.5, color: Color(0xFF6B7280)),
                  ),
                  const SizedBox(height: 16),
                  FilledButton.icon(
                    onPressed: () => _pickFromGallery(),
                    style: FilledButton.styleFrom(
                      backgroundColor: const Color(0xFF0F1115),
                      foregroundColor: Colors.white,
                    ),
                    icon: const Icon(Icons.photo_library_outlined, size: 18),
                    label: const Text('Pick from Gallery'),
                  ),
                ],
              ),
            )
          else
            GridView.builder(
              shrinkWrap: true,
              physics: const NeverScrollableScrollPhysics(),
              itemCount: filtered.length,
              gridDelegate: const SliverGridDelegateWithFixedCrossAxisCount(
                crossAxisCount: 2,
                mainAxisSpacing: 12,
                crossAxisSpacing: 12,
                childAspectRatio: 0.85,
              ),
              itemBuilder: (context, index) {
                final item = filtered[index];
                return GestureDetector(
                  onTap: () {
                    Navigator.of(context).push(
                      MaterialPageRoute(
                        builder: (_) => ResultScreen(
                          rawInputBytes: item.rawBytes,
                          initialOutput: item.output,
                          initialPreset: item.preset,
                          initialStrength: 0.85,
                          initialUseAiAutoLight:
                              item.output.aiAutoLightApplied,
                        ),
                      ),
                    );
                  },
                  child: ClipRRect(
                    borderRadius: BorderRadius.circular(20),
                    child: Stack(
                      fit: StackFit.expand,
                      children: [
                        Image.memory(
                          item.output.enhancedBytes,
                          fit: BoxFit.cover,
                        ),
                        Positioned(
                          top: 8,
                          right: 8,
                          child: Container(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 8,
                              vertical: 3,
                            ),
                            decoration: BoxDecoration(
                              color: Colors.black.withValues(alpha: 0.65),
                              borderRadius: BorderRadius.circular(10),
                            ),
                            child: Text(
                              item.output.aiAutoLightApplied ? 'AI' : 'HD',
                              style: const TextStyle(
                                fontSize: 10,
                                fontWeight: FontWeight.w700,
                                color: Color(0xFFF5B971),
                              ),
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                );
              },
            ),
        ],
      ),
    );
  }

  Widget _buildAboutTab() {
    return SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(18, 16, 18, 118),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const Text(
            'STUDIO ENGINE',
            style: TextStyle(
              fontSize: 18,
              fontWeight: FontWeight.w800,
              letterSpacing: 0.5,
              color: Color(0xFF0F1115),
            ),
          ),
          const SizedBox(height: 12),
          Container(
            padding: const EdgeInsets.all(18),
            decoration: BoxDecoration(
              color: Colors.white,
              borderRadius: BorderRadius.circular(22),
              border: Border.all(color: const Color(0xFFE6E8EC)),
            ),
            child: const Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  'TuneCam • 100% Offline',
                  style: TextStyle(
                    fontSize: 16,
                    fontWeight: FontWeight.w700,
                    color: Color(0xFF0F1115),
                  ),
                ),
                SizedBox(height: 4),
                Text(
                  'On-device Rust + Zero-DCE++ processing',
                  style: TextStyle(
                    fontSize: 13,
                    fontWeight: FontWeight.w500,
                    color: Color(0xFF6B7280),
                  ),
                ),
                SizedBox(height: 14),
                _SafeguardRow('1. EXIF Orientation Fix (kamadak-exif)'),
                _SafeguardRow('2. 4096px Memory Protection & Cache Freeing'),
                _SafeguardRow('3. Adaptive Luminance Histogram Check'),
                _SafeguardRow('4. Zero-DCE++ AI Auto-Light (tract-onnx)'),
                _SafeguardRow('5. Luminance-Only 8×8 Tiled CLAHE'),
                _SafeguardRow('6. Region-Aware Feathered YCbCr Skin Mask'),
                _SafeguardRow('7. Edge-Thresholded Unsharp Mask'),
              ],
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildBottomNavBar() {
    return Container(
      height: 86,
      padding: const EdgeInsets.fromLTRB(16, 8, 16, 12),
      decoration: BoxDecoration(
        color: Colors.white,
        borderRadius: const BorderRadius.vertical(top: Radius.circular(28)),
        boxShadow: [
          BoxShadow(
            color: Colors.black.withValues(alpha: 0.08),
            blurRadius: 20,
            offset: const Offset(0, -4),
          ),
        ],
      ),
      child: Row(
        mainAxisAlignment: MainAxisAlignment.spaceAround,
        children: [
          _NavItem(
            icon: Icons.home_rounded,
            label: 'Home',
            selected: _tabIndex == 0,
            onTap: () => setState(() => _tabIndex = 0),
          ),
          _NavItem(
            icon: Icons.photo_library_rounded,
            label: 'Edits',
            selected: _tabIndex == 1,
            onTap: () => setState(() => _tabIndex = 1),
          ),

          // Center Elevated Capture Button
          GestureDetector(
            onTap: () => _openCamera(),
            child: Container(
              width: 58,
              height: 58,
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                color: const Color(0xFF0F1115),
                border: Border.all(color: const Color(0xFFF5B971), width: 2.5),
                boxShadow: [
                  BoxShadow(
                    color: Colors.black.withValues(alpha: 0.22),
                    blurRadius: 12,
                    offset: const Offset(0, 4),
                  ),
                ],
              ),
              child: const Icon(
                Icons.camera_alt_rounded,
                color: Colors.white,
                size: 26,
              ),
            ),
          ),

          _NavItem(
            icon: Icons.tune_rounded,
            label: 'Studio',
            selected: _tabIndex == 2,
            onTap: () => setState(() => _tabIndex = 2),
          ),
        ],
      ),
    );
  }
}

class _TelemetryItem extends StatelessWidget {
  final IconData icon;
  final String label;
  final String value;

  const _TelemetryItem({
    required this.icon,
    required this.label,
    required this.value,
  });

  @override
  Widget build(BuildContext context) {
    return Row(
      children: [
        Icon(icon, size: 18, color: const Color(0xFF4B5563)),
        const SizedBox(width: 7),
        Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              label,
              style: const TextStyle(fontSize: 10.5, color: Color(0xFF6B7280)),
            ),
            Text(
              value,
              style: const TextStyle(
                fontSize: 12,
                fontWeight: FontWeight.w700,
                color: Color(0xFF0F1115),
              ),
            ),
          ],
        ),
      ],
    );
  }
}

class _QuickPresetCard extends StatelessWidget {
  final IconData icon;
  final String title;
  final String subtitle;
  final bool selected;
  final VoidCallback onTap;

  const _QuickPresetCard({
    required this.icon,
    required this.title,
    required this.subtitle,
    required this.selected,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      onTap: onTap,
      child: AnimatedContainer(
        duration: const Duration(milliseconds: 160),
        padding: const EdgeInsets.all(14),
        decoration: BoxDecoration(
          color: selected ? const Color(0xFF0F1115) : Colors.white,
          borderRadius: BorderRadius.circular(20),
          border: Border.all(
            color: selected ? const Color(0xFF0F1115) : const Color(0xFFE6E8EC),
          ),
          boxShadow: [
            BoxShadow(
              color: Colors.black.withValues(alpha: selected ? 0.14 : 0.03),
              blurRadius: 12,
              offset: const Offset(0, 4),
            ),
          ],
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Container(
                  width: 36,
                  height: 36,
                  decoration: BoxDecoration(
                    color: selected
                        ? Colors.white.withValues(alpha: 0.12)
                        : const Color(0xFFF3F4F6),
                    borderRadius: BorderRadius.circular(11),
                  ),
                  child: Icon(
                    icon,
                    size: 18,
                    color: selected ? Colors.white : const Color(0xFF0F1115),
                  ),
                ),
                const SizedBox(width: 10),
                Expanded(
                  child: Text(
                    title,
                    style: TextStyle(
                      fontSize: 13.5,
                      height: 1.15,
                      fontWeight: FontWeight.w700,
                      color: selected ? Colors.white : const Color(0xFF0F1115),
                    ),
                  ),
                ),
              ],
            ),
            const Spacer(),
            Row(
              children: [
                Expanded(
                  child: Text(
                    subtitle,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      fontSize: 11,
                      color: selected ? Colors.white70 : const Color(0xFF6B7280),
                    ),
                  ),
                ),
                const SizedBox(width: 6),
                Container(
                  width: 24,
                  height: 24,
                  decoration: BoxDecoration(
                    shape: BoxShape.circle,
                    color: selected ? Colors.white : const Color(0xFFF3F4F6),
                  ),
                  child: const Icon(
                    Icons.north_east_rounded,
                    size: 13,
                    color: Color(0xFF0F1115),
                  ),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _FilterPill extends StatelessWidget {
  final String label;
  final bool selected;
  final VoidCallback onTap;

  const _FilterPill({
    required this.label,
    required this.selected,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      onTap: onTap,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
        decoration: BoxDecoration(
          color: selected ? const Color(0xFF0F1115) : Colors.white,
          borderRadius: BorderRadius.circular(20),
          border: Border.all(
            color: selected ? const Color(0xFF0F1115) : const Color(0xFFE5E7EB),
          ),
        ),
        child: Text(
          label,
          style: TextStyle(
            fontSize: 12.5,
            fontWeight: FontWeight.w600,
            color: selected ? Colors.white : const Color(0xFF4B5563),
          ),
        ),
      ),
    );
  }
}

class _NavItem extends StatelessWidget {
  final IconData icon;
  final String label;
  final bool selected;
  final VoidCallback onTap;

  const _NavItem({
    required this.icon,
    required this.label,
    required this.selected,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      onTap: onTap,
      behavior: HitTestBehavior.opaque,
      child: SizedBox(
        width: 56,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(
              icon,
              size: 22,
              color:
                  selected ? const Color(0xFF0F1115) : const Color(0xFF9CA3AF),
            ),
            const SizedBox(height: 3),
            Text(
              label,
              style: TextStyle(
                fontSize: 11,
                fontWeight: selected ? FontWeight.w700 : FontWeight.w500,
                color: selected
                    ? const Color(0xFF0F1115)
                    : const Color(0xFF6B7280),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _SafeguardRow extends StatelessWidget {
  final String text;
  const _SafeguardRow(this.text);

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: Row(
        children: [
          const Icon(
            Icons.check_circle_rounded,
            size: 16,
            color: Color(0xFF22C55E),
          ),
          const SizedBox(width: 8),
          Expanded(
            child: Text(
              text,
              style: const TextStyle(fontSize: 13, color: Color(0xFF374151)),
            ),
          ),
        ],
      ),
    );
  }
}
