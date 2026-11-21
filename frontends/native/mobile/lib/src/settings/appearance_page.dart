import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';
import 'dart:io';
import 'dart:math' as math;

import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../rust/api.dart' as api;
import 'appearance_colors.dart';
import 'focus_settings_dialog.dart';
import 'phone_preferences.dart';
import 'phone_settings_detail.dart'
    show PhoneSettingsDetail, PhoneSettingsSection;
import 'phone_settings_shell.dart' hide PhoneSettingsSection;

class AppearancePage extends StatefulWidget {
  const AppearancePage({
    super.key,
    required this.bridge,
    this.pickImage = _pickImage,
  });
  final KantoBridge bridge;
  final Future<Uint8List?> Function() pickImage;

  static Future<Uint8List?> _pickImage() async {
    final result = await FilePicker.pickFiles(
      type: FileType.custom,
      allowedExtensions: ['png', 'jpg', 'jpeg', 'gif', 'webp'],
    );
    final path = result.isEmpty ? null : result.single.path;
    if (path == null) return null;
    return File(path).readAsBytes();
  }

  @override
  State<AppearancePage> createState() => _AppearancePageState();
}

class _AppearancePageState extends State<AppearancePage> {
  final _feedback = PhoneSettingsFeedback();
  api.AppearanceOptions? _options;
  Timer? _optionsRetry;
  int _optionsRead = 0;

  @override
  void initState() {
    super.initState();
    _loadOptions(++_optionsRead, 1);
  }

  @override
  void didUpdateWidget(AppearancePage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!identical(oldWidget.bridge, widget.bridge)) {
      _optionsRetry?.cancel();
      _options = null;
      _loadOptions(++_optionsRead, 1);
    }
  }

  @override
  void dispose() {
    _optionsRetry?.cancel();
    super.dispose();
  }

  Future<void> _loadOptions(int read, int delay) async {
    bool current() => mounted && read == _optionsRead;
    if (!current()) return;
    try {
      final options = await widget.bridge.appearanceOptions();
      if (current()) setState(() => _options = options);
    } catch (_) {
      if (!current()) return;
      _optionsRetry = Timer(Duration(seconds: delay), () {
        _loadOptions(read, delay < 16 ? delay * 2 : delay);
      });
    }
  }

  Future<void> _image(PhonePreferences preferences) async {
    final finish = _feedback.begin(context);
    const unreadable = "Couldn't read that image.";
    final Uint8List? bytes;
    try {
      bytes = await widget.pickImage();
    } catch (_) {
      finish(unreadable);
      return;
    }
    if (!mounted || bytes == null) return;
    if (bytes.length > 4 * 1024 * 1024) {
      finish('Choose an image smaller than 4 MB.');
      return;
    }
    final mime = bytes.length > 12 && bytes[0] == 0x89 && bytes[1] == 0x50
        ? 'png'
        : bytes.length > 3 && bytes[0] == 0xff && bytes[1] == 0xd8
        ? 'jpeg'
        : bytes.length > 6 &&
              ascii.decode(bytes.sublist(0, 3), allowInvalid: true) == 'GIF'
        ? 'gif'
        : bytes.length > 12 &&
              ascii.decode(bytes.sublist(0, 4), allowInvalid: true) == 'RIFF' &&
              ascii.decode(bytes.sublist(8, 12), allowInvalid: true) == 'WEBP'
        ? 'webp'
        : null;
    if (mime == null) {
      finish('Choose a PNG, JPEG, WebP or GIF image.');
      return;
    }
    final saved = await preferences.update(
      preferences.value!.copyWith(
        background: 'data:image/$mime;base64,${base64Encode(bytes)}',
        backgroundOpacity: 30,
      ),
    );
    finish(saved ? null : PhoneSettingsFeedback.saveFailure);
  }

  Future<void> _customAccent(PhonePreferences preferences) async {
    final text = TextEditingController(
      text: (preferences.value!.accent ?? 0x2f80ed)
          .toRadixString(16)
          .padLeft(6, '0'),
    );
    String? error;
    _feedback.begin(context);
    final color = await showFocusSettingsDialog<int>(
      context,
      builder: (context) => StatefulBuilder(
        builder: (context, update) => AlertDialog(
          title: const Text('Custom accent color'),
          content: TextField(
            controller: text,
            maxLength: 7,
            decoration: InputDecoration(
              labelText: 'Hex color',
              prefixText: '#',
              errorText: error,
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(context),
              child: const Text('Cancel'),
            ),
            TextButton(
              onPressed: () {
                final raw = text.text.replaceFirst('#', '');
                final color = RegExp(r'^[0-9a-fA-F]{6}$').hasMatch(raw)
                    ? int.tryParse(raw, radix: 16)
                    : null;
                if (color == null) {
                  update(() => error = 'Enter six hexadecimal digits.');
                  return;
                }
                Navigator.pop(context, color);
              },
              child: const Text('Save'),
            ),
          ],
        ),
      ),
    );
    text.dispose();
    if (mounted && color != null) {
      await _feedback.save(
        context,
        preferences,
        preferences.value!.copyWith(accent: color),
      );
    }
  }

  Widget _control(String title, Widget child, {bool colorRow = false}) =>
      Padding(
        padding: colorRow
            ? const EdgeInsets.symmetric(horizontal: 11, vertical: 8)
            : const EdgeInsets.all(11),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              title,
              style: TextStyle(
                fontSize: colorRow ? 12.6 : 13,
                height: colorRow ? 1.5 : null,
                fontWeight: colorRow ? FontWeight.w400 : FontWeight.w500,
              ),
            ),
            SizedBox(height: colorRow ? 7.2 : 8),
            child,
          ],
        ),
      );

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final preferences = PhonePreferencesScope.of(context);
    final value = preferences.value;
    final dark = Theme.of(context).brightness == Brightness.dark;
    final options = _options;
    Future<void> save(api.DevicePreferences next) =>
        _feedback.save(context, preferences, next);
    return PhoneSettingsDetail(
      title: 'Appearance',
      referenceStyle: true,
      topPadding: 16,
      surfaceColor: focusSettingsBackground(context),
      children: [
        if (value == null && !preferences.loaded)
          const Center(child: CircularProgressIndicator(strokeWidth: 2)),
        if (value != null) ...[
          PhoneSettingsSection(
            title: 'Color scheme',
            referenceStyle: true,
            bottomSpacing: 22,
            child: Row(
              children: [
                for (final (theme, label) in const [
                  (api.PhoneTheme.system, 'System'),
                  (api.PhoneTheme.light, 'Light'),
                  (api.PhoneTheme.dark, 'Dark'),
                ]) ...[
                  if (theme != api.PhoneTheme.system) const SizedBox(width: 5),
                  Expanded(
                    child: Semantics(
                      button: true,
                      selected: value.theme == theme,
                      child: InkWell(
                        borderRadius: BorderRadius.circular(12),
                        hoverColor: colors.hover,
                        mouseCursor: SystemMouseCursors.click,
                        onTap: () => save(value.copyWith(theme: theme)),
                        child: Ink(
                          padding: const EdgeInsets.all(7),
                          decoration: BoxDecoration(
                            color: colors.panel,
                            borderRadius: BorderRadius.circular(12),
                            border: Border.all(
                              color: value.theme == theme
                                  ? colors.textPrimary
                                  : colors.border,
                            ),
                          ),
                          child: Column(
                            children: [
                              SizedBox(
                                height: 58,
                                child: _SchemePreview(theme: theme),
                              ),
                              const SizedBox(height: 7),
                              Text(
                                label,
                                style: TextStyle(
                                  fontSize: 13,
                                  fontWeight: FontWeight.w400,
                                  height: 1.5,
                                  color: value.theme == theme
                                      ? colors.textPrimary
                                      : colors.textMuted,
                                ),
                              ),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
                ],
              ],
            ),
          ),
          PhoneSettingsSection(
            title: 'Themes',
            referenceStyle: true,
            bottomSpacing: 22,
            child: Column(
              children: [
                for (var row = 0; row < 3; row++) ...[
                  if (row > 0) const SizedBox(height: 11),
                  Row(
                    children: [
                      for (var col = 0; col < 2; col++) ...[
                        if (col > 0) const SizedBox(width: 10),
                        Expanded(
                          child: _PaletteCard(
                            index: row * 2 + col,
                            value: value,
                            save: save,
                          ),
                        ),
                      ],
                    ],
                  ),
                ],
              ],
            ),
          ),
          PhoneSettingsSection(
            title: 'Colors',
            referenceStyle: true,
            child: PhoneSettingsCard(
              children: [
                _control(
                  'Accent color',
                  Wrap(
                    spacing: 3.5,
                    runSpacing: 3.5,
                    children: [
                      for (final accent in [
                        null,
                        0x3b82f6,
                        0x8b5cf6,
                        0xec4899,
                        0xef4444,
                        0xf59e0b,
                        0x10b981,
                      ])
                        _AccentSwatch(
                          label: accent == null
                              ? 'Theme accent'
                              : 'Accent #${accent.toRadixString(16)}',
                          selected: value.accent == accent,
                          color: accent == null
                              ? paletteAccent(
                                  dark ? value.themeDark : value.themeLight,
                                  dark,
                                )
                              : Color(0xff000000 | accent),
                          onPressed: () => save(
                            value.copyWith(
                              accent: accent,
                              clearAccent: accent == null,
                            ),
                          ),
                        ),
                      _AccentSwatch(
                        label: 'Custom accent color',
                        selected:
                            value.accent != null &&
                            !const [
                              0x3b82f6,
                              0x8b5cf6,
                              0xec4899,
                              0xef4444,
                              0xf59e0b,
                              0x10b981,
                            ].contains(value.accent),
                        color: value.accent == null
                            ? null
                            : Color(0xff000000 | value.accent!),
                        custom: true,
                        onPressed: () => _customAccent(preferences),
                      ),
                    ],
                  ),
                  colorRow: true,
                ),
                _control(
                  'Diff colors',
                  PhoneSettingsChoices<int>(
                    value: value.diffColors ?? 0,
                    fontSize: 10.8,
                    segmentSpacing: 1.8,
                    groupPadding: 1.8,
                    letterSpacing: -.063,
                    options: const [
                      (0, 'Default'),
                      (1, 'Colorblind'),
                      (2, 'High contrast'),
                    ],
                    onChanged: (v) => save(value.copyWith(diffColors: v)),
                  ),
                  colorRow: true,
                ),
              ],
            ),
          ),
          PhoneSettingsSection(
            title: 'Chat background',
            child: PhoneSettingsCard(
              children: [
                if (value.background != null)
                  Padding(
                    padding: const EdgeInsets.all(11),
                    child: Image.memory(
                      base64Decode(value.background!.split(',').last),
                      height: 120,
                      fit: BoxFit.cover,
                      opacity: AlwaysStoppedAnimation(
                        (value.backgroundOpacity ?? 30) / 100,
                      ),
                    ),
                  ),
                Padding(
                  padding: const EdgeInsets.all(11),
                  child: OutlinedButton.icon(
                    onPressed: () => _image(preferences),
                    icon: const Icon(Icons.image_outlined, size: 18),
                    label: Text(
                      value.background == null
                          ? 'Choose an image or GIF'
                          : 'Replace image or GIF',
                    ),
                  ),
                ),
                if (value.background != null) ...[
                  _control(
                    'Opacity',
                    Slider(
                      min: 10,
                      max: 100,
                      divisions: 18,
                      label: '${value.backgroundOpacity ?? 30}%',
                      value: (value.backgroundOpacity ?? 30).toDouble(),
                      onChanged: (v) => save(
                        preferences.value!.copyWith(
                          backgroundOpacity: v.round(),
                        ),
                      ),
                    ),
                  ),
                  TextButton(
                    onPressed: () =>
                        save(value.copyWith(clearBackground: true)),
                    child: const Text('Remove'),
                  ),
                ],
              ],
            ),
          ),
          if (options != null)
            PhoneSettingsSection(
              title: 'Interface',
              child: PhoneSettingsCard(
                children: [
                  _control(
                    'Interface scale',
                    PhoneSettingsChoices<int>(
                      value: value.scale,
                      options: [
                        for (final scale in options.scales) (scale, '$scale%'),
                      ],
                      onChanged: (v) => save(value.copyWith(scale: v)),
                    ),
                  ),
                  _control(
                    'Code size',
                    Row(
                      children: [
                        IconButton(
                          tooltip: 'Decrease code size',
                          icon: const Icon(Icons.remove, size: 16),
                          onPressed: value.codeSize > options.codeSizeMin
                              ? () => save(
                                  value.copyWith(codeSize: value.codeSize - 1),
                                )
                              : null,
                        ),
                        Text('${value.codeSize}px'),
                        IconButton(
                          tooltip: 'Increase code size',
                          icon: const Icon(Icons.add, size: 16),
                          onPressed: value.codeSize < options.codeSizeMax
                              ? () => save(
                                  value.copyWith(codeSize: value.codeSize + 1),
                                )
                              : null,
                        ),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          PhoneSettingsSection(
            title: 'Reduced motion',
            child: PhoneSettingsCard(
              children: [
                _control(
                  'Reduced motion',
                  PhoneSettingsChoices<api.PhoneMotion>(
                    value: value.motion,
                    options: const [
                      (api.PhoneMotion.system, 'System'),
                      (api.PhoneMotion.reduced, 'On'),
                      (api.PhoneMotion.full, 'Off'),
                    ],
                    onChanged: (v) => save(value.copyWith(motion: v)),
                  ),
                ),
              ],
            ),
          ),
          PhoneSettingsSection(
            title: 'Density and layout',
            child: PhoneSettingsCard(
              children: [
                _control(
                  'Density',
                  PhoneSettingsChoices<bool>(
                    value: value.compact ?? false,
                    options: const [(false, 'Comfortable'), (true, 'Compact')],
                    onChanged: (v) => save(value.copyWith(compact: v)),
                  ),
                ),
              ],
            ),
          ),
        ],
      ],
    );
  }
}

class _PaletteCard extends StatelessWidget {
  const _PaletteCard({
    required this.index,
    required this.value,
    required this.save,
  });
  final int index;
  final api.DevicePreferences value;
  final ValueChanged<api.DevicePreferences> save;
  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return SizedBox(
      height: 113,
      child: Ink(
        decoration: BoxDecoration(
          color: colors.panel,
          border: Border.all(color: colors.border),
          borderRadius: BorderRadius.circular(12),
        ),
        child: InkWell(
          borderRadius: BorderRadius.circular(12),
          hoverColor: colors.hover,
          mouseCursor: SystemMouseCursors.click,
          onTap: () =>
              save(value.copyWith(themeLight: index, themeDark: index)),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(11, 13, 11, 10),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Row(
                  mainAxisAlignment: MainAxisAlignment.center,
                  children: [
                    for (final dark in [false, true]) ...[
                      if (dark) const SizedBox(width: 10),
                      Semantics(
                        selected:
                            (dark ? value.themeDark : value.themeLight) ==
                                index ||
                            (dark ? value.themeDark : value.themeLight) ==
                                    null &&
                                index == 0,
                        child: InkWell(
                          customBorder: const CircleBorder(),
                          onTap: () => save(
                            dark
                                ? value.copyWith(themeDark: index)
                                : value.copyWith(themeLight: index),
                          ),
                          child: _Orb(
                            index: index,
                            dark: dark,
                            selected:
                                ((dark ? value.themeDark : value.themeLight) ??
                                    0) ==
                                index,
                          ),
                        ),
                      ),
                    ],
                  ],
                ),
                const SizedBox(height: 8),
                Text(
                  paletteNames[index],
                  style: const TextStyle(
                    fontSize: 12,
                    height: 1.5,
                    fontWeight: FontWeight.w400,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _Orb extends StatelessWidget {
  const _Orb({required this.index, required this.dark, required this.selected});
  final int index;
  final bool dark;
  final bool selected;
  @override
  Widget build(BuildContext context) {
    final accent = paletteAccent(index, dark);
    final colors = KantoColors.of(context);
    return Tooltip(
      message: 'Use ${paletteNames[index]} in ${dark ? 'dark' : 'light'} mode',
      child: SizedBox(
        width: 60,
        height: 60,
        child: Stack(
          children: [
            Container(
              padding: const EdgeInsets.all(5),
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                border: selected
                    ? Border.all(color: colors.textPrimary, width: 2)
                    : null,
              ),
              child: Container(
                decoration: BoxDecoration(
                  shape: BoxShape.circle,
                  gradient: RadialGradient(
                    center: const Alignment(-.36, -.44),
                    radius: 1,
                    colors: dark
                        ? [
                            accent,
                            Color.lerp(accent, const Color(0xff101014), .6)!,
                            const Color(0xff0c0c10),
                          ]
                        : [
                            Colors.white,
                            Color.lerp(accent, Colors.white, .78)!,
                            Color.lerp(accent, Colors.white, .3)!,
                          ],
                    stops: dark ? const [0, .55, 1] : const [0, .45, 1],
                  ),
                ),
              ),
            ),
            if (selected)
              Positioned(
                right: 0,
                bottom: 0,
                child: Container(
                  width: 18,
                  height: 18,
                  decoration: BoxDecoration(
                    color: colors.panel,
                    shape: BoxShape.circle,
                  ),
                  child: Icon(
                    dark ? Icons.dark_mode_outlined : Icons.light_mode_outlined,
                    size: 12,
                  ),
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class _SchemePreview extends StatelessWidget {
  const _SchemePreview({required this.theme});
  final api.PhoneTheme theme;
  @override
  Widget build(BuildContext context) {
    if (theme == api.PhoneTheme.system) {
      return ClipRRect(
        borderRadius: BorderRadius.circular(7),
        child: Stack(
          fit: StackFit.expand,
          children: [
            const _SchemePreview(theme: api.PhoneTheme.light),
            ClipRect(
              clipper: _DarkHalf(),
              child: const _SchemePreview(theme: api.PhoneTheme.dark),
            ),
          ],
        ),
      );
    }
    final dark = theme == api.PhoneTheme.dark;
    final bar = Color(dark ? 0xff3a3d44 : 0xffc6cbd3);
    Widget line(double width, {Color? color}) => Container(
      width: width,
      height: 4,
      decoration: BoxDecoration(
        color: color ?? bar,
        borderRadius: BorderRadius.circular(2),
      ),
    );
    return ClipRRect(
      borderRadius: BorderRadius.circular(7),
      child: ColoredBox(
        color: Color(dark ? 0xff17181b : 0xffffffff),
        child: Row(
          children: [
            Expanded(
              child: Container(
                color: Color(dark ? 0xff101114 : 0xffe9ecf1),
                padding: const EdgeInsets.symmetric(horizontal: 5, vertical: 7),
                child: Column(
                  children: [
                    for (var i = 0; i < 3; i++) ...[
                      if (i > 0) const SizedBox(height: 4),
                      Container(
                        height: 5,
                        decoration: BoxDecoration(
                          color: bar,
                          borderRadius: BorderRadius.circular(2),
                        ),
                      ),
                    ],
                  ],
                ),
              ),
            ),
            Expanded(
              flex: 3,
              child: LayoutBuilder(
                builder: (context, constraints) => Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 6,
                    vertical: 8,
                  ),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Align(
                        alignment: Alignment.centerRight,
                        child: line(
                          (constraints.maxWidth - 12) * .34,
                          color: KantoColors.of(
                            context,
                          ).textPrimary.withValues(alpha: .7),
                        ),
                      ),
                      const SizedBox(height: 4),
                      line((constraints.maxWidth - 12) * .7),
                      const SizedBox(height: 4),
                      line((constraints.maxWidth - 12) * .45),
                      const Spacer(),
                      Container(
                        height: 16,
                        padding: const EdgeInsets.symmetric(horizontal: 5),
                        decoration: BoxDecoration(
                          border: Border.all(
                            color: Color(dark ? 0xff2c2e33 : 0xffd3d7de),
                          ),
                          borderRadius: BorderRadius.circular(5),
                        ),
                        child: Row(
                          mainAxisAlignment: MainAxisAlignment.spaceBetween,
                          children: [
                            Flexible(
                              child: line((constraints.maxWidth - 24) * .4),
                            ),
                            Container(
                              width: 7,
                              height: 7,
                              decoration: BoxDecoration(
                                color: KantoColors.of(context).textPrimary,
                                shape: BoxShape.circle,
                              ),
                            ),
                          ],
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
}

class _DarkHalf extends CustomClipper<Rect> {
  @override
  Rect getClip(Size size) =>
      Rect.fromLTWH(size.width / 2, 0, size.width / 2, size.height);
  @override
  bool shouldReclip(_DarkHalf oldClipper) => false;
}

class _AccentSwatch extends StatefulWidget {
  const _AccentSwatch({
    required this.label,
    required this.selected,
    required this.color,
    required this.onPressed,
    this.custom = false,
  });
  final String label;
  final bool selected;
  final Color? color;
  final VoidCallback onPressed;
  final bool custom;
  @override
  State<_AccentSwatch> createState() => _AccentSwatchState();
}

class _AccentSwatchState extends State<_AccentSwatch> {
  bool _hovered = false;
  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Semantics(
      selected: widget.selected,
      child: Tooltip(
        message: widget.label,
        child: TextButton(
          onPressed: widget.onPressed,
          onHover: (hovered) => setState(() => _hovered = hovered),
          style: TextButton.styleFrom(
            fixedSize: const Size(44, 44),
            minimumSize: const Size(44, 44),
            padding: EdgeInsets.zero,
            tapTargetSize: MaterialTapTargetSize.shrinkWrap,
            overlayColor: Colors.transparent,
            enabledMouseCursor: SystemMouseCursors.click,
            shape: const CircleBorder(),
          ),
          child: AnimatedScale(
            scale: _hovered ? 1.22 : 1,
            duration: Duration(
              milliseconds: phoneSettingsReducedMotion(context) ? 0 : 140,
            ),
            curve: const Cubic(.25, .1, .25, 1),
            child: Container(
              width: 34,
              height: 34,
              padding: const EdgeInsets.all(2),
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                border: Border.all(
                  color: widget.selected
                      ? colors.textPrimary
                      : Colors.transparent,
                ),
              ),
              child: DecoratedBox(
                decoration: BoxDecoration(
                  color: widget.custom && !widget.selected
                      ? null
                      : widget.color,
                  shape: BoxShape.circle,
                  gradient: widget.custom && !widget.selected
                      ? const SweepGradient(
                          transform: GradientRotation(-math.pi / 2),
                          colors: [
                            Color(0xffef4444),
                            Color(0xfff59e0b),
                            Color(0xffeab308),
                            Color(0xff10b981),
                            Color(0xff3b82f6),
                            Color(0xff8b5cf6),
                            Color(0xffec4899),
                            Color(0xffef4444),
                          ],
                        )
                      : null,
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
