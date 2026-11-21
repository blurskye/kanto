import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../color_tokens.dart';
import '../rust/api.dart' as api;

/// Missing measurements stay gaps, not zeroes. A chart never combines currencies.
class UsageChart extends StatelessWidget {
  const UsageChart({
    super.key,
    required this.buckets,
    required this.tokens,
    this.currency,
    this.days = 30,
  });
  final List<api.UsageBucket> buckets;
  final bool tokens;
  final String? currency;
  final int days;

  double? value(api.UsageBucket bucket) {
    if (tokens) {
      if (bucket.inputTokens == null || bucket.outputTokens == null) {
        return null;
      }
      return (bucket.inputTokens! + bucket.outputTokens!).toDouble();
    }
    final costs = bucket.costs.where((cost) => cost.currency == currency);
    return costs.isEmpty
        ? null
        : costs.fold<double>(0, (sum, cost) => sum + cost.millionths / 1000000);
  }

  @override
  Widget build(BuildContext context) {
    final points = [for (final bucket in buckets) value(bucket)];
    final colors = KantoColors.of(context);
    return Semantics(
      label: tokens
          ? 'Tokens over time. See the numbers below.'
          : '${currency ?? ''} cost over time. See the numbers below.',
      child: SizedBox(
        height: 230,
        width: double.infinity,
        child: Stack(
          children: [
            Positioned.fill(
              child: CustomPaint(
                painter: _UsageChartPainter(
                  buckets: buckets,
                  points: points,
                  colors: colors,
                  tokens: tokens,
                  currency: currency,
                  days: days,
                ),
              ),
            ),
            if (!points.any((point) => point != null))
              Positioned(
                top: 72,
                left: 0,
                right: 0,
                child: Text(
                  'No data in this range',
                  textAlign: TextAlign.center,
                  style: TextStyle(color: colors.textMuted, fontSize: 11),
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class _UsageChartPainter extends CustomPainter {
  _UsageChartPainter({
    required this.buckets,
    required this.points,
    required this.colors,
    required this.tokens,
    required this.currency,
    required this.days,
  });
  final List<api.UsageBucket> buckets;
  final List<double?> points;
  final KantoColors colors;
  final bool tokens;
  final String? currency;
  final int days;

  String number(double value) {
    if (tokens) {
      if (value >= 1000000) return '${(value / 1000000).toStringAsFixed(1)}M';
      if (value >= 1000) return '${(value / 1000).toStringAsFixed(1)}k';
      return value.toStringAsFixed(0);
    }
    return '${currency == 'USD' ? '\$' : '${currency ?? ''} '}${value.toStringAsFixed(value < 1 ? 2 : 0)}';
  }

  void label(Canvas canvas, String text, Offset offset, {bool right = false}) {
    final painter = TextPainter(
      text: TextSpan(
        text: text,
        style: TextStyle(
          color: colors.textMuted,
          fontSize: 10,
          fontFamily: 'Phone Sans',
        ),
      ),
      textDirection: TextDirection.ltr,
    )..layout();
    painter.paint(
      canvas,
      Offset(right ? offset.dx - painter.width : offset.dx, offset.dy),
    );
  }

  @override
  void paint(Canvas canvas, Size size) {
    // Match the web's 690×230 SVG, including its horizontally scaled labels.
    canvas.scale(size.width / 690, 216 / 230);
    canvas.translate(0, 4);
    const plot = Rect.fromLTRB(42, 20, 680, 200);
    final maximum = points.whereType<double>().fold<double>(0, math.max);
    final ceiling = maximum == 0 ? 1.0 : maximum * 1.1;
    final grid = Paint()
      ..color = colors.border
      ..strokeWidth = 1;
    for (var i = 0; i <= 2; i++) {
      final y = plot.bottom - plot.height * i / 2;
      canvas.drawLine(Offset(plot.left, y), Offset(plot.right, y), grid);
      label(
        canvas,
        i == 0
            ? '0'
            : (!points.any((point) => point != null)
                  ? '—'
                  : number(ceiling * i / 2)),
        Offset(plot.left - 6, y - 5),
        right: true,
      );
    }
    final until = DateTime.now().toUtc();
    final first = buckets.isEmpty
        ? until.subtract(Duration(days: days)).millisecondsSinceEpoch ~/ 1000
        : buckets.first.startsAt;
    final last = buckets.isEmpty
        ? until.millisecondsSinceEpoch ~/ 1000
        : buckets.last.startsAt;
    final duration = math.max(1, last - first);
    final path = Path();
    bool started = false;
    for (var i = 0; i < points.length; i++) {
      final value = points[i];
      if (value == null) {
        started = false;
        continue;
      }
      final x =
          plot.left + (buckets[i].startsAt - first) / duration * plot.width;
      final y = plot.bottom - value / ceiling * plot.height;
      if (started) {
        path.lineTo(x, y);
      } else {
        path.moveTo(x, y);
        started = true;
      }
      canvas.drawCircle(Offset(x, y), 1.5, Paint()..color = colors.link);
    }
    canvas.drawPath(
      path,
      Paint()
        ..color = colors.link
        ..style = PaintingStyle.stroke
        ..strokeWidth = 1.5,
    );
    for (final (time, right) in [(first, false), (last, true)]) {
      final date = DateTime.fromMillisecondsSinceEpoch(
        time * 1000,
        isUtc: true,
      );
      const months = [
        'JAN',
        'FEB',
        'MAR',
        'APR',
        'MAY',
        'JUN',
        'JUL',
        'AUG',
        'SEP',
        'OCT',
        'NOV',
        'DEC',
      ];
      label(
        canvas,
        '${months[date.month - 1]} ${date.day}',
        Offset(right ? plot.right : plot.left, plot.bottom + 9),
        right: right,
      );
    }
  }

  @override
  bool shouldRepaint(_UsageChartPainter oldDelegate) =>
      oldDelegate.buckets != buckets ||
      oldDelegate.tokens != tokens ||
      oldDelegate.currency != currency ||
      oldDelegate.colors != colors;
}
