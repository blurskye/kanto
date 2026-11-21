import 'package:flutter/material.dart';

import 'settings/phone_preferences.dart';
import 'settings/appearance_colors.dart';

/// The web app's `--kanto-*` color tokens, from `features/appearance/dark.css`
/// and `light.css` in the shared graphical frontend. `test/color_tokens_test.dart`
/// reads those files and fails when a value here differs.
class KantoColors {
  const KantoColors({
    required this.canvas,
    required this.sidebar,
    required this.panel,
    required this.content,
    required this.raised,
    required this.input,
    required this.selected,
    required this.hover,
    required this.border,
    required this.textPrimary,
    required this.textSecondary,
    required this.textMuted,
    required this.textInverse,
    required this.link,
    required this.danger,
    required this.warning,
    required this.success,
    required this.diffAdd,
    required this.diffRemove,
    required this.switchTrack,
  });

  static const dark = KantoColors(
    canvas: Color(0xFF0F0F0F),
    sidebar: Color(0xFF0F0F0F),
    panel: Color(0xFF1D1D1D),
    content: Color(0xFF232323),
    raised: Color(0xFF292929),
    input: Color(0xFF1D1D1D),
    selected: Color(0xFF303030),
    hover: Color(0xFF292929),
    border: Color(0xFF383838),
    textPrimary: Color(0xFFF8F8F8),
    textSecondary: Color(0xFFB4B4B4),
    textMuted: Color(0xFF989898),
    textInverse: Color(0xFF202020),
    link: Color(0xFF70A7F7),
    danger: Color(0xFFFF9DA6),
    warning: Color(0xFFE6BD79),
    success: Color(0xFF78C995),
    diffAdd: Color(0xFF173B27),
    diffRemove: Color(0xFF4A211F),
    switchTrack: Color(0xFF707070),
  );

  static const light = KantoColors(
    canvas: Color(0xFFF7F7F5),
    sidebar: Color(0xFFEFEFEC),
    panel: Color(0xFFF2F2EF),
    content: Color(0xFFFFFFFF),
    raised: Color(0xFFE9E9E5),
    input: Color(0xFFF3F3F0),
    selected: Color(0xFFE4E4DF),
    hover: Color(0xFFE8E8E4),
    border: Color(0xFFD8D8D3),
    textPrimary: Color(0xFF20201E),
    textSecondary: Color(0xFF5F5F5A),
    textMuted: Color(0xFF646460),
    textInverse: Color(0xFFF7F7F5),
    link: Color(0xFF1769C8),
    danger: Color(0xFFA9323B),
    warning: Color(0xFF855F15),
    success: Color(0xFF246F40),
    diffAdd: Color(0xFFDFF3E6),
    diffRemove: Color(0xFFF8DFDD),
    switchTrack: Color(0xFF85857F),
  );

  /// The tokens for the brightness the app is showing.
  static KantoColors of(BuildContext context) {
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final preferences = PhonePreferencesScope.maybeOf(context)?.value;
    return forAppearance(
      isDark,
      palette: isDark ? preferences?.themeDark : preferences?.themeLight,
      accent: preferences?.accent,
      diff: preferences?.diffColors,
    );
  }

  static KantoColors forAppearance(
    bool isDark, {
    int? palette,
    int? accent,
    int? diff,
  }) {
    final base = isDark ? dark : light;
    if ((palette ?? 0) == 0 && accent == null && (diff ?? 0) == 0) return base;
    Color surface(Color original, double darkL, double lightL) =>
        (palette ?? 0) == 0
        ? original
        : paletteSurface(palette!, isDark ? darkL : lightL);
    final difference = switch ((diff, isDark)) {
      (1, true) => [0x6cb6ff, 0xffad5c, 0x132f4c, 0x4a2d10],
      (1, false) => [0x1f63c4, 0xb35400, 0xdbeaff, 0xfde6cf],
      (2, true) => [0xa6f4c0, 0xffbcc2, 0x1e5b36, 0x6b2723],
      (2, false) => [0x0f5127, 0x86141f, 0xbfe9cd, 0xf5c4bf],
      _ => null,
    };
    Color differenceColor(int i, Color fallback) =>
        difference == null ? fallback : Color(0xff000000 | difference[i]);
    return KantoColors(
      canvas: surface(base.canvas, .215, .975),
      sidebar: surface(base.sidebar, .185, .95),
      panel: surface(base.panel, .23, .96),
      content: surface(base.content, .25, .995),
      raised: surface(base.raised, .275, .935),
      input: surface(base.input, .23, .995),
      selected: surface(base.selected, .31, .905),
      hover: surface(base.hover, .275, .935),
      border: surface(base.border, .345, .87),
      textPrimary: base.textPrimary,
      textSecondary: base.textSecondary,
      textMuted: base.textMuted,
      textInverse: base.textInverse,
      link: accent != null
          ? Color(0xff000000 | accent)
          : (palette ?? 0) == 0
          ? base.link
          : paletteAccent(palette, isDark),
      danger: differenceColor(1, base.danger),
      success: differenceColor(0, base.success),
      warning: base.warning,
      diffAdd: differenceColor(2, base.diffAdd),
      diffRemove: differenceColor(3, base.diffRemove),
      switchTrack: base.switchTrack,
    );
  }

  Color get chatCanvas => canvas;
  // The phone shell overrides these tokens without changing Settings.
  Color get navigationCanvas =>
      sidebar == dark.sidebar ? const Color(0xff141414) : sidebar;
  Color get workspaceCanvas =>
      canvas == dark.canvas ? const Color(0xff181818) : canvas;
  Color get workspaceHeader => canvas == dark.canvas
      ? const Color(0xff0d0d0d)
      : canvas == light.canvas
      ? const Color(0xffe2e2de)
      : sidebar;

  /// Main background.
  final Color canvas;

  /// Chat list background.
  final Color sidebar;

  /// Code blocks and tool details.
  final Color panel;

  /// Composer field.
  final Color content;

  /// User messages and other raised surfaces.
  final Color raised;

  /// Text fields.
  final Color input;

  /// Selected items and segmented choices.
  final Color selected;

  /// Pressed rows and small chips.
  final Color hover;

  /// Dividers, outlines and borders.
  final Color border;

  final Color textPrimary;
  final Color textSecondary;
  final Color textMuted;

  /// Text on filled buttons and the send button.
  final Color textInverse;

  final Color link;
  final Color danger;
  final Color warning;
  final Color success;
  final Color diffAdd;
  final Color diffRemove;

  /// The track of a switch and the account circle.
  final Color switchTrack;
}
