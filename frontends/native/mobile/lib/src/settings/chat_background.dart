import 'dart:async';
import 'dart:convert';
import 'dart:math' as math;
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter/widgets.dart';

import '../color_tokens.dart';
import '../phone_motion.dart';
import '../rust/api.dart' as api;
import 'phone_preferences.dart';

class ChatBackground extends StatelessWidget {
  const ChatBackground({super.key, required this.child});
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final value = PhonePreferencesScope.maybeOf(context)?.value;
    final image = value?.background;
    return Stack(
      fit: StackFit.expand,
      children: [
        if (image != null)
          Positioned.fill(
            child: IgnorePointer(
              child: LayoutBuilder(
                builder: (context, constraints) {
                  final effect = value?.backgroundEffect;
                  final dpr = MediaQuery.devicePixelRatioOf(context);
                  final pixel = effect == null
                      ? 1
                      : (jsonDecode(effect) as Map<String, dynamic>)['pixel']
                            as int? ?? 3;
                  final size = math.max(1, (pixel * dpr).round()) / dpr;
                  return Opacity(
                    opacity: (value?.backgroundOpacity ?? 30) / 100,
                    child: _Frames(
                      source: image,
                      effect: effect,
                      width: constraints.maxWidth,
                      height: constraints.maxHeight,
                      cell: size,
                      ink: KantoColors.of(context).textPrimary.toARGB32(),
                      still: phoneReducedMotion(context),
                    ),
                  );
                },
              ),
            ),
          ),
        child,
      ],
    );
  }
}

class _Frames extends StatefulWidget {
  const _Frames({
    required this.source,
    required this.effect,
    required this.width,
    required this.height,
    required this.cell,
    required this.ink,
    required this.still,
  });
  final String source;
  final String? effect;
  final double width, height, cell;
  final int ink;
  final bool still;

  @override
  State<_Frames> createState() => _FramesState();
}

class _FramesState extends State<_Frames> with WidgetsBindingObserver {
  ui.Image? _frame;
  Timer? _next;
  Completer<void>? _waiting;
  int _generation = 0;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _restart();
  }

  @override
  void didUpdateWidget(_Frames old) {
    super.didUpdateWidget(old);
    if (old.source != widget.source ||
        old.effect != widget.effect ||
        old.width != widget.width ||
        old.height != widget.height ||
        old.cell != widget.cell ||
        old.ink != widget.ink ||
        old.still != widget.still) {
      if (old.source != widget.source) {
        _frame?.dispose();
        _frame = null;
      }
      _restart();
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) => _restart();

  void _cancelDelay() {
    _next?.cancel();
    _next = null;
    _waiting?.complete();
    _waiting = null;
  }

  void _restart() {
    _cancelDelay();
    final generation = ++_generation;
    unawaited(_play(widget, generation));
  }

  Future<ui.Codec> _decode(String source) async {
    final buffer = await ui.ImmutableBuffer.fromUint8List(
      base64Decode(source.split(',').last),
    );
    try {
      final descriptor = await ui.ImageDescriptor.encoded(buffer);
      try {
        final scale = math.min(
          1.0,
          1600 / math.max(descriptor.width, descriptor.height),
        );
        return await descriptor.instantiateCodec(
          targetWidth: math.max(1, (descriptor.width * scale).round()),
          targetHeight: math.max(1, (descriptor.height * scale).round()),
        );
      } finally {
        descriptor.dispose();
      }
    } finally {
      buffer.dispose();
    }
  }

  Future<ui.Image?> _process(ui.Image image, _Frames options) async {
    final effect = options.effect;
    if (effect == null) return image.clone();
    if (!options.width.isFinite || !options.height.isFinite ||
        options.width <= 0 || options.height <= 0) {
      return null;
    }
    final columns = (options.width / options.cell).ceil();
    final rows = (options.height / options.cell).ceil();
    if (columns * rows > 4000000) return null;
    final recorder = ui.PictureRecorder();
    final canvas = Canvas(recorder);
    final scale = math.max(
      options.width / image.width,
      options.height / image.height,
    ) / options.cell;
    final width = image.width * scale;
    final height = image.height * scale;
    canvas.drawImageRect(
      image,
      Rect.fromLTWH(0, 0, image.width.toDouble(), image.height.toDouble()),
      Rect.fromLTWH(
        (options.width / options.cell - width) / 2,
        (options.height / options.cell - height) / 2,
        width,
        height,
      ),
      Paint()..filterQuality = FilterQuality.low,
    );
    final picture = recorder.endRecording();
    final sampled = await picture.toImage(columns, rows);
    picture.dispose();
    try {
      final bytes = await sampled.toByteData(format: ui.ImageByteFormat.rawStraightRgba);
      if (bytes == null) return null;
      final rgba = await api.backgroundFrame(
        rgba: bytes.buffer.asUint8List(bytes.offsetInBytes, bytes.lengthInBytes),
        columns: columns,
        rows: rows,
        effectJson: effect,
        ink: options.ink & 0xffffff,
        gif: options.source.startsWith('data:image/gif;'),
      );
      if (rgba == null) return null;
      // Flutter's raw RGBA decoder expects premultiplied alpha.
      final premul = Uint8List.fromList(rgba);
      for (var i = 0; i < premul.length; i += 4) {
        for (var c = 0; c < 3; c++) {
          premul[i + c] = (premul[i + c] * premul[i + 3] / 255).round();
        }
      }
      final decoded = Completer<ui.Image>();
      ui.decodeImageFromPixels(premul, columns, rows, ui.PixelFormat.rgba8888, decoded.complete);
      return await decoded.future;
    } finally {
      sampled.dispose();
    }
  }

  Future<void> _play(_Frames options, int generation) async {
    bool current() => mounted && generation == _generation;
    ui.Codec? codec;
    try {
      codec = await _decode(options.source);
      while (current()) {
        final decoded = await codec.getNextFrame();
        ui.Image? painted;
        try {
          if (current()) painted = await _process(decoded.image, options);
        } finally {
          decoded.image.dispose();
        }
        if (!current()) {
          painted?.dispose();
          return;
        }
        if (painted != null) {
          setState(() {
            _frame?.dispose();
            _frame = painted;
          });
        }
        final lifecycle = WidgetsBinding.instance.lifecycleState;
        if (options.still || codec.frameCount < 2 ||
            (lifecycle != null && lifecycle != AppLifecycleState.resumed)) {
          return;
        }
        final wait = decoded.duration.inMilliseconds;
        final pending = _waiting = Completer<void>();
        _next = Timer(Duration(milliseconds: math.max(20, wait == 0 ? 100 : wait)), () {
          _waiting = null;
          _next = null;
          pending.complete();
        });
        await pending.future;
      }
    } catch (_) {
      // Decorative art stays quiet if decoding or painting fails.
    } finally {
      codec?.dispose();
    }
  }

  @override
  Widget build(BuildContext context) => RawImage(
    image: _frame,
    fit: widget.effect == null ? BoxFit.cover : BoxFit.fill,
    filterQuality: widget.effect == null ? FilterQuality.low : FilterQuality.none,
  );

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    ++_generation;
    _cancelDelay();
    _frame?.dispose();
    super.dispose();
  }
}
