import 'dart:async';

import 'package:flutter/material.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../rust/api.dart' as api;

/// This phone's own settings. The app root loads them once; pages and chat views
/// read them from [PhonePreferencesScope], and a change rebuilds them.
class PhonePreferences extends ChangeNotifier {
  PhonePreferences(this._bridge);

  final KantoBridge _bridge;
  api.DevicePreferences? _value;
  api.DevicePreferences? _savedValue;
  Future<void> _save = Future.value();
  Timer? _retry;
  int _read = 0;
  int _edit = 0;
  bool _disposed = false;

  api.DevicePreferences? get value => _value;

  bool get loaded => _savedValue != null;

  Future<void> load() {
    _retry?.cancel();
    return _load(++_read, 1);
  }

  Future<void> _load(int read, int delay) async {
    final edit = _edit;
    await _save;
    bool current() => !_disposed && read == _read && edit == _edit;
    if (!current()) return;
    try {
      final saved = await _bridge.devicePreferences();
      if (!current()) return;
      _savedValue = _value = saved;
      notifyListeners();
    } catch (_) {
      if (!current()) return;
      _retry = Timer(Duration(seconds: delay), () {
        _load(read, delay < 16 ? delay * 2 : delay);
      });
    }
  }

  void rememberChat(String machineId, int chatId) {
    final current = value;
    if (current == null || chatId <= 0) return;
    final chats = current.lastChats ?? const <api.RememberedChat>[];
    if (chats.any(
      (chat) => chat.machineId == machineId && chat.chatId == chatId,
    )) {
      return;
    }
    unawaited(
      update(
        current.copyWith(
          lastChats: [
            for (final chat in chats)
              if (chat.machineId != machineId) chat,
            api.RememberedChat(machineId: machineId, chatId: chatId),
          ],
        ),
      ),
    );
  }

  List<api.PhoneModelSelection> get modelFavorites =>
      _savedValue?.modelFavorites ?? const [];

  /// Returns false if the change cannot be saved. The picker only sees saved choices.
  Future<bool> toggleModelFavorite(api.PhoneModelSelection choice) {
    final saved = _save.then((_) async {
      if (_disposed) return false;
      _edit++;
      final current = _savedValue;
      if (current == null) return false;
      final favorites = [...modelFavorites];
      if (!favorites.remove(choice)) {
        if (favorites.length >= 128) return false;
        favorites.add(choice);
      }
      final next = List<api.PhoneModelSelection>.unmodifiable(favorites);
      final updated = current.copyWith(modelFavorites: next);
      try {
        await _bridge.saveDevicePreferences(updated);
      } catch (_) {
        return false;
      }
      _savedValue = updated;
      if (!_disposed) {
        _value = _value?.copyWith(modelFavorites: next);
        notifyListeners();
      }
      return true;
    });
    _save = saved.then((_) {});
    return saved;
  }

  /// Shows [next] at once. A rejection only rolls back its own optimistic value.
  Future<bool> update(api.DevicePreferences next) async {
    if (_disposed) return false;
    _edit++;
    final optimistic = next.copyWith(modelFavorites: modelFavorites);
    _value = optimistic;
    final pending = _save.then((_) async {
      final updated = next.copyWith(modelFavorites: modelFavorites);
      await _bridge.saveDevicePreferences(updated);
      _savedValue = updated;
    });
    _save = pending.catchError((Object _) {});
    notifyListeners();
    try {
      await pending;
      return true;
    } catch (_) {
      if (!_disposed && identical(_value, optimistic)) {
        _value = _savedValue;
        notifyListeners();
      }
      return false;
    }
  }

  @override
  void dispose() {
    _disposed = true;
    _retry?.cancel();
    super.dispose();
  }
}

/// Keeps feedback with the page action that started it, not with listeners.
class PhoneSettingsFeedback {
  int _action = 0;
  OverlayEntry? _toast;

  void clear() {
    _action++;
    _hide();
  }

  void _hide() {
    _toast?.remove();
    _toast?.dispose();
    _toast = null;
  }

  void Function(String?) begin(
    BuildContext context, {
    bool aboveSheet = false,
  }) {
    clear();
    final action = _action;
    return (message) {
      if (message == null || action != _action || !context.mounted) return;
      final route = ModalRoute.of(context);
      if (route?.isCurrent == false) return;
      final colors = KantoColors.of(context);
      final theme = Theme.of(context);
      double? sheetTop;
      if (aboveSheet) {
        // A modal sheet can put a drag handle above its builder's content.
        BuildContext anchor = context;
        if (route is ModalBottomSheetRoute) {
          context.visitAncestorElements((element) {
            if (element.widget is! BottomSheet) return true;
            anchor = element;
            return false;
          });
        }
        final box = anchor.findRenderObject();
        if (box is RenderBox) sheetTop = box.localToGlobal(Offset.zero).dy;
      }
      late final OverlayEntry toast;
      toast = OverlayEntry(
        builder: (_) => PhoneSettingsToast(
          message: message,
          colors: colors,
          textStyle: theme.textTheme.bodySmall,
          shadowOpacity: theme.brightness == Brightness.dark ? .12 : .05,
          sheetTop: sheetTop,
          route: route,
          onDismiss: () {
            if (identical(_toast, toast)) _hide();
          },
        ),
      );
      _toast = toast;
      Overlay.of(context, rootOverlay: true).insert(toast);
    };
  }

  Future<void> save(
    BuildContext context,
    PhonePreferences preferences,
    api.DevicePreferences next,
  ) async {
    final finish = begin(context);
    finish(await preferences.update(next) ? null : saveFailure);
  }

  static const saveFailure = "Couldn't save. Try again.";
}

/// Action feedback sits above the current page or sheet, without moving it.
class PhoneSettingsToast extends StatefulWidget {
  const PhoneSettingsToast({
    super.key,
    required this.message,
    required this.colors,
    required this.textStyle,
    required this.shadowOpacity,
    required this.sheetTop,
    required this.route,
    required this.onDismiss,
  });

  final String message;
  final KantoColors colors;
  final TextStyle? textStyle;
  final double shadowOpacity;
  final double? sheetTop;
  final ModalRoute<dynamic>? route;
  final VoidCallback onDismiss;

  @override
  State<PhoneSettingsToast> createState() => _PhoneSettingsToastState();
}

class _PhoneSettingsToastState extends State<PhoneSettingsToast> {
  late final Timer _timer;

  @override
  void initState() {
    super.initState();
    _timer = Timer(const Duration(seconds: 4), widget.onDismiss);
    widget.route?.animation?.addStatusListener(_routeChanged);
  }

  void _routeChanged(AnimationStatus status) {
    if (status == AnimationStatus.reverse) widget.onDismiss();
  }

  @override
  void dispose() {
    _timer.cancel();
    widget.route?.animation?.removeStatusListener(_routeChanged);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final colors = widget.colors;
    final insets = MediaQuery.of(context);
    final bottom = 18 + insets.viewInsets.bottom + insets.padding.bottom;
    final sheetTop = widget.sheetTop;
    return Positioned(
      left: 16,
      right: 16,
      bottom: sheetTop != null && sheetTop > insets.padding.top + 60
          ? (insets.size.height - sheetTop + 12).clamp(bottom, double.infinity)
          : bottom,
      child: IgnorePointer(
        child: Align(
          alignment: Alignment.bottomCenter,
          child: Semantics(
            liveRegion: true,
            child: DecoratedBox(
              decoration: BoxDecoration(
                color: colors.raised,
                border: Border.all(color: colors.border),
                borderRadius: BorderRadius.circular(10),
                boxShadow: [
                  BoxShadow(
                    color: Colors.black.withValues(alpha: widget.shadowOpacity),
                    offset: const Offset(0, 2),
                    blurRadius: 6,
                  ),
                ],
              ),
              child: Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: 17,
                  vertical: 11,
                ),
                child: Text(
                  widget.message,
                  style: (widget.textStyle ?? const TextStyle()).copyWith(
                    color: colors.textPrimary,
                    fontSize: 11,
                    letterSpacing: 0,
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Provides [PhonePreferences] to the app, and rebuilds dependants when it changes.
class PhonePreferencesScope extends InheritedNotifier<PhonePreferences> {
  const PhonePreferencesScope({
    super.key,
    required PhonePreferences preferences,
    required super.child,
  }) : super(notifier: preferences);

  /// The phone's settings, or null where none are provided, as in a test of one
  /// chat view. Views fall back to the defaults then.
  static PhonePreferences? maybeOf(BuildContext context) => context
      .dependOnInheritedWidgetOfExactType<PhonePreferencesScope>()
      ?.notifier;

  static PhonePreferences? read(BuildContext context) =>
      context.getInheritedWidgetOfExactType<PhonePreferencesScope>()?.notifier;

  static PhonePreferences of(BuildContext context) => maybeOf(context)!;
}

extension DevicePreferencesCopy on api.DevicePreferences {
  api.DevicePreferences copyWith({
    bool? developerMode,
    bool? showStats,
    bool? showContextInjection,
    api.PhoneTheme? theme,
    int? scale,
    int? codeSize,
    api.PhoneCodeFont? codeFont,
    bool? codeWrap,
    api.PhoneMotion? motion,
    api.PhoneToolCallView? toolCalls,
    api.PhoneThinkingView? thinking,
    bool? expandReasoning,
    bool? confirmDelete,
    api.PhoneChatWidth? chatWidth,
    api.PhoneCodemodeCallView? codemodeCalls,
    api.PhoneSendShortcut? sendShortcut,
    bool? clipboardCopy,
    bool? pasteFiles,
    int? themeLight,
    int? themeDark,
    int? accent,
    bool clearAccent = false,
    int? diffColors,
    bool? compact,
    String? background,
    bool clearBackground = false,
    int? backgroundOpacity,
    String? backgroundEffect,
    String? audioInput,
    String? audioOutput,
    bool clearAudioInput = false,
    bool clearAudioOutput = false,
    api.PhoneNotifications? notifications,
    api.PhoneStartupDestination? startupDestination,
    List<api.RememberedChat>? lastChats,
    List<api.PhoneModelSelection>? modelFavorites,
  }) => api.DevicePreferences(
    developerMode: developerMode ?? this.developerMode,
    showStats: showStats ?? this.showStats,
    showContextInjection: showContextInjection ?? this.showContextInjection,
    theme: theme ?? this.theme,
    scale: scale ?? this.scale,
    codeSize: codeSize ?? this.codeSize,
    codeFont: codeFont ?? this.codeFont,
    codeWrap: codeWrap ?? this.codeWrap,
    motion: motion ?? this.motion,
    toolCalls: toolCalls ?? this.toolCalls,
    thinking: thinking ?? this.thinking,
    expandReasoning: expandReasoning ?? this.expandReasoning,
    confirmDelete: confirmDelete ?? this.confirmDelete,
    chatWidth: chatWidth ?? this.chatWidth,
    codemodeCalls: codemodeCalls ?? this.codemodeCalls,
    sendShortcut: sendShortcut ?? this.sendShortcut,
    clipboardCopy: clipboardCopy ?? this.clipboardCopy,
    pasteFiles: pasteFiles ?? this.pasteFiles,
    themeLight: themeLight ?? this.themeLight,
    themeDark: themeDark ?? this.themeDark,
    accent: clearAccent ? null : accent ?? this.accent,
    diffColors: diffColors ?? this.diffColors,
    compact: compact ?? this.compact,
    background: clearBackground ? null : background ?? this.background,
    backgroundOpacity: backgroundOpacity ?? this.backgroundOpacity,
    backgroundEffect: backgroundEffect ?? this.backgroundEffect,
    audioInput: clearAudioInput ? null : audioInput ?? this.audioInput,
    audioOutput: clearAudioOutput ? null : audioOutput ?? this.audioOutput,
    notifications: notifications ?? this.notifications,
    startupDestination: startupDestination ?? this.startupDestination,
    lastChats: lastChats ?? this.lastChats,
    modelFavorites: modelFavorites ?? this.modelFavorites,
  );
}
