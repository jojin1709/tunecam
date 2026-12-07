import 'dart:typed_data';

import 'package:flutter/material.dart';

class BeforeAfterSlider extends StatefulWidget {
  final Uint8List beforeBytes;
  final Uint8List afterBytes;

  const BeforeAfterSlider({
    super.key,
    required this.beforeBytes,
    required this.afterBytes,
  });

  @override
  State<BeforeAfterSlider> createState() => _BeforeAfterSliderState();
}

class _BeforeAfterSliderState extends State<BeforeAfterSlider> {
  double _splitRatio = 0.5;

  void _updatePosition(double localX, double width) {
    if (width <= 0) return;
    setState(() {
      _splitRatio = (localX / width).clamp(0.02, 0.98);
    });
  }

  @override
  Widget build(BuildContext context) {
    return LayoutBuilder(
      builder: (context, constraints) {
        final width = constraints.maxWidth;
        final dividerX = width * _splitRatio;

        return GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTapDown: (d) => _updatePosition(d.localPosition.dx, width),
          onHorizontalDragUpdate: (d) =>
              _updatePosition(d.localPosition.dx, width),
          child: ClipRRect(
            borderRadius: BorderRadius.circular(18),
            child: Stack(
              fit: StackFit.expand,
              children: [
                // Full "After" (Enhanced) image underneath
                Image.memory(
                  widget.afterBytes,
                  fit: BoxFit.contain,
                  gaplessPlayback: true,
                ),

                // Clipped "Before" (Original) image on the left
                ClipRect(
                  clipper: _LeftClipper(_splitRatio),
                  child: Image.memory(
                    widget.beforeBytes,
                    fit: BoxFit.contain,
                    gaplessPlayback: true,
                  ),
                ),

                // Labels
                const Positioned(
                  top: 12,
                  left: 12,
                  child: _TagBadge(text: 'BEFORE'),
                ),
                const Positioned(
                  top: 12,
                  right: 12,
                  child: _TagBadge(text: 'AFTER', highlight: true),
                ),

                // Vertical split line
                Positioned(
                  left: dividerX - 1,
                  top: 0,
                  bottom: 0,
                  child: Container(
                    width: 2,
                    color: Colors.white.withValues(alpha: 0.9),
                  ),
                ),

                // Draggable handle
                Positioned(
                  left: dividerX - 18,
                  top: constraints.maxHeight / 2 - 18,
                  child: Container(
                    width: 36,
                    height: 36,
                    decoration: BoxDecoration(
                      shape: BoxShape.circle,
                      color: const Color(0xFFF5B971),
                      boxShadow: [
                        BoxShadow(
                          color: Colors.black.withValues(alpha: 0.45),
                          blurRadius: 8,
                        ),
                      ],
                    ),
                    child: const Icon(
                      Icons.compare_arrows_rounded,
                      color: Colors.black,
                      size: 20,
                    ),
                  ),
                ),
              ],
            ),
          ),
        );
      },
    );
  }
}

class _LeftClipper extends CustomClipper<Rect> {
  final double ratio;
  _LeftClipper(this.ratio);

  @override
  Rect getClip(Size size) {
    return Rect.fromLTWH(0, 0, size.width * ratio, size.height);
  }

  @override
  bool shouldReclip(_LeftClipper oldClipper) => oldClipper.ratio != ratio;
}

class _TagBadge extends StatelessWidget {
  final String text;
  final bool highlight;

  const _TagBadge({required this.text, this.highlight = false});

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
      decoration: BoxDecoration(
        color: highlight
            ? const Color(0xFFF5B971).withValues(alpha: 0.88)
            : Colors.black.withValues(alpha: 0.6),
        borderRadius: BorderRadius.circular(6),
      ),
      child: Text(
        text,
        style: TextStyle(
          fontSize: 10,
          fontWeight: FontWeight.w700,
          letterSpacing: 0.8,
          color: highlight ? Colors.black : Colors.white,
        ),
      ),
    );
  }
}
