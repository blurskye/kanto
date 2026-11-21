import 'package:flutter/material.dart';

import '../color_tokens.dart';
import 'tool_style.dart' show codeFontFamily;
import '../rust/api.dart' as api;

const terminalFont = TextStyle(
  fontFamily: 'Phone Mono',
  fontSize: 12,
  height: 16 / 12,
  letterSpacing: 0,
);

double terminalCellWidth(BuildContext context) {
  final painter = TextPainter(
    text: TextSpan(text: 'M', style: terminalFont.copyWith(fontFamily: codeFontFamily(context))),
    textScaler: MediaQuery.textScalerOf(context),
    textDirection: TextDirection.ltr,
  )..layout();
  final width = painter.width;
  painter.dispose();
  return width;
}

class TerminalScreen extends StatelessWidget {
  const TerminalScreen({super.key, required this.view});
  final api.PhoneTerminalView view;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Semantics(
      label: view.rows
          .map(
            (row) => row
                .where((cell) => !cell.continuation)
                .map((cell) => cell.text)
                .join()
                .trimRight(),
          )
          .join('\n')
          .trimRight(),
      child: CustomPaint(
        painter: _ScreenPainter(
          view,
          codeFontFamily(context),
          terminalCellWidth(context),
          16 * MediaQuery.textScalerOf(context).scale(12) / 12,
          colors.textPrimary,
          colors.canvas,
          MediaQuery.textScalerOf(context),
        ),
        size: Size.infinite,
      ),
    );
  }
}

class _ScreenPainter extends CustomPainter {
  _ScreenPainter(
    this.view,
    this.fontFamily,
    this.cellWidth,
    this.lineHeight,
    this.foreground,
    this.background,
    this.scaler,
  );
  final api.PhoneTerminalView view;
  final String fontFamily;
  final double cellWidth;
  final double lineHeight;
  final Color foreground;
  final Color background;
  final TextScaler scaler;

  @override
  void paint(Canvas canvas, Size size) {
    canvas.save();
    canvas.clipRect(Offset.zero & size);
    for (var row = 0; row < view.rows.length; row++) {
      final cells = view.rows[row];
      for (var col = 0; col < cells.length; col++) {
        final cell = cells[col];
        if (cell.continuation) continue;
        var fg = cell.foreground == null ? foreground : Color(cell.foreground!);
        var bg = cell.background == null ? background : Color(cell.background!);
        if (cell.inverse) {
          final swap = fg;
          fg = bg;
          bg = swap;
        }
        final offset = Offset(col * cellWidth, row * lineHeight);
        if (cell.background != null || cell.inverse) {
          canvas.drawRect(
            offset & Size(cellWidth * (cell.wide ? 2 : 1), lineHeight),
            Paint()..color = bg,
          );
        }
        final painter = TextPainter(
          text: TextSpan(
            text: cell.text,
            style: terminalFont.copyWith(
              fontFamily: fontFamily,
              color: cell.dim ? fg.withValues(alpha: .5) : fg,
              fontWeight: cell.bold ? FontWeight.w700 : FontWeight.w400,
              fontStyle: cell.italic ? FontStyle.italic : FontStyle.normal,
              decoration: cell.underline
                  ? TextDecoration.underline
                  : TextDecoration.none,
            ),
          ),
          textDirection: TextDirection.ltr,
          textScaler: scaler,
        )..layout();
        painter.paint(canvas, offset);
        painter.dispose();
      }
    }
    if (view.cursorVisible && view.running) {
      canvas.drawRect(
        Rect.fromLTWH(
          view.cursorCol * cellWidth,
          view.cursorRow * lineHeight,
          1,
          lineHeight,
        ),
        Paint()..color = foreground,
      );
    }
    canvas.restore();
  }

  @override
  bool shouldRepaint(_ScreenPainter old) => true;
}
