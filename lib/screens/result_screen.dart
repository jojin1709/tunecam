import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:gal/gal.dart';

import '../src/rust/api.dart';
import '../src/rust/processor.dart';
import '../widgets/before_after_slider.dart';

class ResultScreen extends StatefulWidget {
  final Uint8List rawInputBytes;
  final EnhanceOutput initialOutput;
  final EnhancePreset initialPreset;
  final double initialStrength;

  const ResultScreen({
    super.key,
    required this.rawInputBytes,
    required this.initialOutput,
    required this.initialPreset,
    required this.initialStrength,
  });

  @override
  State<ResultScreen> createState() => _ResultScreenState();
}

class _ResultScreenState extends State<ResultScreen> {
  late EnhanceOutput _output;
  late EnhancePreset _preset;
  late double _strength;

  bool _isReprocessing = false;
  bool _isSaving = false;

  @override
  void initState() {
    super.initState();
    _output = widget.initialOutput;
    _preset = widget.initialPreset;
    _strength = widget.initialStrength;
  }

  Future<void> _reprocess() async {
    setState(() => _isReprocessing = true);
    try {
      final next = await enhancePhoto(
        imageBytes: widget.rawInputBytes,
        preset: _preset,
        strength: _strength,
      );
      if (!mounted) return;
      setState(() => _output = next);
    } catch (e) {
      _showMessage('Failed to apply preset: $e', isError: true);
    } finally {
      if (mounted) setState(() => _isReprocessing = false);
    }
  }

  Future<void> _saveToGallery() async {
    if (_isSaving) return;
    setState(() => _isSaving = true);
    try {
      final hasAccess = await Gal.hasAccess(toAlbum: false);
      if (!hasAccess) {
        final granted = await Gal.requestAccess(toAlbum: false);
        if (!granted) {
          _showMessage('Gallery permission is required to save.', isError: true);
          return;
        }
      }
      final timestamp = DateTime.now().millisecondsSinceEpoch;
      await Gal.putImageBytes(
        _output.enhancedBytes,
        name: 'tunecam_$timestamp',
      );
      _showMessage('Saved full-quality photo to Gallery!');
    } catch (e) {
      _showMessage('Could not save photo: $e', isError: true);
    } finally {
      if (mounted) setState(() => _isSaving = false);
    }
  }

  void _showMessage(String msg, {bool isError = false}) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text(msg),
        backgroundColor:
            isError ? const Color(0xFF3A1D1D) : const Color(0xFF1F2B20),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: const Color(0xFF0A0A0C),
      appBar: AppBar(
        backgroundColor: Colors.transparent,
        elevation: 0,
        leading: IconButton(
          icon: const Icon(Icons.arrow_back_ios_new, size: 20),
          onPressed: () => Navigator.of(context).pop(),
        ),
        title: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Text(
              'Studio Enhance',
              style: TextStyle(fontSize: 16, fontWeight: FontWeight.w600),
            ),
            Text(
              '${_output.width}×${_output.height} • ${_output.processingMs}ms • Face-Safe',
              style: const TextStyle(fontSize: 11, color: Colors.white54),
            ),
          ],
        ),
        actions: [
          Padding(
            padding: const EdgeInsets.only(right: 12),
            child: FilledButton.icon(
              onPressed: _isSaving ? null : _saveToGallery,
              style: FilledButton.styleFrom(
                backgroundColor: const Color(0xFFF5B971),
                foregroundColor: Colors.black,
                padding: const EdgeInsets.symmetric(horizontal: 14),
              ),
              icon: _isSaving
                  ? const SizedBox(
                      width: 16,
                      height: 16,
                      child: CircularProgressIndicator(
                        strokeWidth: 2,
                        color: Colors.black,
                      ),
                    )
                  : const Icon(Icons.download_rounded, size: 18),
              label: const Text(
                'Save',
                style: TextStyle(fontWeight: FontWeight.w600),
              ),
            ),
          ),
        ],
      ),
      body: SafeArea(
        child: Column(
          children: [
            // Interactive Before / After Comparison Slider
            Expanded(
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
                child: Stack(
                  fit: StackFit.expand,
                  children: [
                    BeforeAfterSlider(
                      beforeBytes: _output.originalBytes,
                      afterBytes: _output.enhancedBytes,
                    ),
                    if (_output.aiAutoLightApplied)
                      Positioned(
                        bottom: 14,
                        left: 14,
                        child: Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 10,
                            vertical: 5,
                          ),
                          decoration: BoxDecoration(
                            color: Colors.black.withOpacity(0.72),
                            borderRadius: BorderRadius.circular(16),
                            border: Border.all(
                              color: const Color(0xFFF5B971).withOpacity(0.55),
                            ),
                          ),
                          child: const Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              Icon(
                                Icons.auto_fix_high,
                                size: 13,
                                color: Color(0xFFF5B971),
                              ),
                              SizedBox(width: 5),
                              Text(
                                'AI Auto-Light',
                                style: TextStyle(
                                  fontSize: 11,
                                  fontWeight: FontWeight.w600,
                                  color: Color(0xFFF5B971),
                                ),
                              ),
                            ],
                          ),
                        ),
                      ),
                    if (_isReprocessing)
                      Positioned(
                        top: 12,
                        right: 12,
                        child: Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 10,
                            vertical: 6,
                          ),
                          decoration: BoxDecoration(
                            color: Colors.black.withOpacity(0.7),
                            borderRadius: BorderRadius.circular(16),
                          ),
                          child: const Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              SizedBox(
                                width: 12,
                                height: 12,
                                child: CircularProgressIndicator(
                                  strokeWidth: 2,
                                  color: Color(0xFFF5B971),
                                ),
                              ),
                              SizedBox(width: 8),
                              Text(
                                'Updating...',
                                style: TextStyle(fontSize: 11),
                              ),
                            ],
                          ),
                        ),
                      ),
                  ],
                ),
              ),
            ),

            // Bottom Preset Switcher + Strength Slider
            Container(
              padding: const EdgeInsets.fromLTRB(16, 12, 16, 16),
              decoration: const BoxDecoration(
                color: Color(0xFF141418),
                borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
                border: Border(top: BorderSide(color: Colors.white10)),
              ),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  // Strength Slider
                  Row(
                    children: [
                      const Text(
                        'Strength',
                        style: TextStyle(
                          fontSize: 13,
                          color: Colors.white70,
                          fontWeight: FontWeight.w500,
                        ),
                      ),
                      Expanded(
                        child: Slider(
                          value: _strength,
                          min: 0.0,
                          max: 1.0,
                          activeColor: const Color(0xFFF5B971),
                          inactiveColor: Colors.white12,
                          onChanged: (v) => setState(() => _strength = v),
                          onChangeEnd: (_) => _reprocess(),
                        ),
                      ),
                      SizedBox(
                        width: 40,
                        child: Text(
                          '${(_strength * 100).round()}%',
                          textAlign: TextAlign.right,
                          style: const TextStyle(
                            fontSize: 13,
                            color: Colors.white,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: 8),

                  // 3 Studio Presets
                  Row(
                    children: [
                      _PresetChip(
                        label: 'Natural',
                        selected: _preset == EnhancePreset.natural,
                        onTap: () {
                          if (_preset == EnhancePreset.natural) return;
                          setState(() => _preset = EnhancePreset.natural);
                          _reprocess();
                        },
                      ),
                      const SizedBox(width: 10),
                      _PresetChip(
                        label: 'Warm Portrait',
                        selected: _preset == EnhancePreset.warmPortrait,
                        onTap: () {
                          if (_preset == EnhancePreset.warmPortrait) return;
                          setState(() => _preset = EnhancePreset.warmPortrait);
                          _reprocess();
                        },
                      ),
                      const SizedBox(width: 10),
                      _PresetChip(
                        label: 'Punchy',
                        selected: _preset == EnhancePreset.punchy,
                        onTap: () {
                          if (_preset == EnhancePreset.punchy) return;
                          setState(() => _preset = EnhancePreset.punchy);
                          _reprocess();
                        },
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _PresetChip extends StatelessWidget {
  final String label;
  final bool selected;
  final VoidCallback onTap;

  const _PresetChip({
    required this.label,
    required this.selected,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return Expanded(
      child: GestureDetector(
        onTap: onTap,
        child: AnimatedContainer(
          duration: const Duration(milliseconds: 160),
          padding: const EdgeInsets.symmetric(vertical: 12),
          decoration: BoxDecoration(
            color: selected
                ? const Color(0xFFF5B971)
                : Colors.white.withOpacity(0.06),
            borderRadius: BorderRadius.circular(14),
            border: Border.all(
              color: selected ? const Color(0xFFF5B971) : Colors.white12,
            ),
          ),
          child: Text(
            label,
            textAlign: TextAlign.center,
            style: TextStyle(
              fontSize: 13,
              fontWeight: FontWeight.w600,
              color: selected ? Colors.black : Colors.white70,
            ),
          ),
        ),
      ),
    );
  }
}
