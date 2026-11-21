import 'dart:async';
import 'dart:convert';
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../composer/choice_page.dart';
import '../icons.dart';
import '../phone_motion.dart';
import '../rust/api.dart' as api;
import 'browser_profiles.dart';
import 'browser_recents.dart';
import 'tool_style.dart';

class PhoneBrowser extends StatefulWidget {
  const PhoneBrowser({
    super.key,
    required this.bridge,
    required this.machineId,
    this.visible = true,
    this.onChanged,
  });
  final KantoBridge bridge;
  final String machineId;
  final bool visible;

  /// The page, its tabs or what it can take changed: the tools frame's bar
  /// and sheets redraw.
  final VoidCallback? onChanged;

  @override
  State<PhoneBrowser> createState() => PhoneBrowserState();
}

class PhoneBrowserState extends State<PhoneBrowser>
    with WidgetsBindingObserver {
  static const _audio = MethodChannel('bot.kanto.flutter/browser_audio');
  final _address = TextEditingController();
  final _addressFocus = FocusNode();
  final _pageText = TextEditingController();
  final _pageFocus = FocusNode();
  bool _wantsAudio = false;
  bool _unmuted = false;
  bool _audioBusy = false;
  bool _appActive = true;
  bool _controls = false;
  bool _busy = false;
  bool _autoTakeAttempted = false;
  String _profile = '';
  BrowserProfiles? _profiles;
  late BrowserRecents _recents;
  String? _addressDraft;
  final _toast = ComposerActionToast();
  bool _connectionEnded = false;
  StreamSubscription<api.PhoneBrowserUpdate>? _watch;
  Timer? _watchRetry;
  int _watchDelay = 1;
  int _watchId = 0;
  int _browserId = 0;
  int _audioId = 0;
  Timer? _audioBackoff;
  int _audioDelay = 1;
  api.PhoneBrowserView? _view;
  ui.Image? _frame;
  bool _decoding = false;
  ({int watch, String data, int width, int height})? _pendingFrame;
  double _width = 1;
  double _height = 1;

  List<api.PhoneBrowserTab> get tabs => _view?.tabs ?? const [];
  String? get url => _view?.url;
  String? get title => _view?.title;

  api.PhoneBrowserTab? get _activeTab =>
      tabs.where((tab) => tab.active && tab.id > 0).firstOrNull;

  // Require a confirmed history entry on the active remote tab.
  bool get canGoBack => _canTraverse(_activeTab, forward: false);
  bool get canGoForward => _canTraverse(_activeTab, forward: true);

  bool _canTraverse(api.PhoneBrowserTab? tab, {required bool forward}) =>
      _canAct &&
      tab != null &&
      (forward ? tab.canGoForward : tab.canGoBack) == true;

  Future<void> back() => _traverse(forward: false);
  Future<void> forward() => _traverse(forward: true);

  Future<void> _traverse({required bool forward}) async {
    final tab = _activeTab;
    if (!_canTraverse(tab, forward: forward)) return;
    await _act(
      forward ? api.PhoneBrowserAction.forward : api.PhoneBrowserAction.back,
      text: '${_view!.session}:${tab!.id}',
    );
  }

  Future<void> newTab() => _act(api.PhoneBrowserAction.newTab);
  Future<void> selectTab(int id) =>
      _act(api.PhoneBrowserAction.selectTab, text: '$id');
  Future<void> closeTab(int id) =>
      _act(api.PhoneBrowserAction.closeTab, text: '$id');
  bool get _canAct => !_busy && _view?.lease.isNotEmpty == true;
  bool get _running => _view?.running ?? (_view != null && !_home);
  bool get _home =>
      _view == null || _view!.url.isEmpty || _view!.url == 'about:blank';

  bool _notifying = false;

  /// The blank tab whose address field already took focus.
  int? _focusedBlank;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _addressFocus.addListener(_addressFocusChanged);
    _followRecents();
    _connect();
  }

  @override
  void setState(VoidCallback fn) {
    super.setState(fn);
    // After the frame: this may run while the tools frame itself builds.
    if (widget.onChanged == null || _notifying) return;
    _notifying = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      _notifying = false;
      if (mounted) widget.onChanged?.call();
    });
  }

  void _followRecents() {
    _recents = BrowserRecents.of(widget.bridge, widget.machineId, _profile);
    _recents.addListener(_recentsChanged);
  }

  void _recentsChanged() {
    if (mounted) setState(() {});
  }

  /// At rest the field shows the short address; typing starts from the whole
  /// one, selected.
  void _addressFocusChanged() {
    final url = _home ? '' : _view!.url;
    if (_addressDraft == null) {
      if (_addressFocus.hasFocus) {
        _address.value = TextEditingValue(
          text: url,
          selection: TextSelection(baseOffset: 0, extentOffset: url.length),
        );
      } else {
        _address.text = shownUrl(url);
      }
    }
    setState(() {});
  }

  /// A new tab opens with its address field ready to type.
  void _focusBlank() {
    if (!widget.visible || !_home || _view == null) return;
    final id = tabs.where((tab) => tab.active).firstOrNull?.id ?? 0;
    if (_focusedBlank == id) return;
    _focusedBlank = id;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && widget.visible && _home) _addressFocus.requestFocus();
    });
  }

  @override
  void didUpdateWidget(PhoneBrowser oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.machineId != widget.machineId ||
        oldWidget.bridge != widget.bridge) {
      _release(oldWidget.bridge, oldWidget.machineId, _profile, _view);
      _profile = '';
      _profiles = null;
      _resetBrowser();
    }
    if (!widget.visible && oldWidget.visible) {
      _clearNotice();
      _stopAudio(forget: true);
    } else if (!oldWidget.visible) {
      _focusBlank();
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    _appActive = state == AppLifecycleState.resumed;
    if (!_appActive) _stopAudio(forget: true);
  }

  void _stopAudio({bool forget = false}) {
    _audioId++;
    _unmuted = false;
    _audioBusy = false;
    _audioBackoff?.cancel();
    _audioBackoff = null;
    if (forget) {
      _wantsAudio = false;
      _audioDelay = 1;
    }
    unawaited(_audio.invokeMethod<void>('stop').catchError((Object _) {}));
  }

  void _audioInterrupted() {
    _stopAudio();
    _audioBackoff = Timer(Duration(seconds: _audioDelay), () {
      _audioBackoff = null;
    });
    if (_audioDelay < 16) _audioDelay *= 2;
  }

  // The next audio packet can start the player again; never resend a packet.
  Future<void> _playAudio([
    String? data,
    int? sampleRate,
    int? channels,
  ]) async {
    if (defaultTargetPlatform != TargetPlatform.android ||
        !_wantsAudio ||
        !widget.visible ||
        !_appActive ||
        _connectionEnded ||
        _audioBusy ||
        _audioBackoff != null) {
      return;
    }
    final id = _audioId;
    _audioBusy = true;
    try {
      final pcm = data == null ? null : base64Decode(data);
      if (pcm != null && (sampleRate != 48000 || channels != 2)) {
        _audioInterrupted();
        return;
      }
      if (!_unmuted) {
        await _audio.invokeMethod<void>('start');
        if (id != _audioId) return;
        _unmuted = true;
      }
      if (pcm != null) {
        await _audio.invokeMethod<void>('push', pcm);
        if (id == _audioId) _audioDelay = 1;
      }
    } catch (_) {
      if (id == _audioId) _audioInterrupted();
    } finally {
      if (id == _audioId) _audioBusy = false;
    }
  }

  Future<void> _flushAudio() async {
    if (!_unmuted) return;
    final id = _audioId;
    try {
      await _audio.invokeMethod<void>('flush');
    } catch (_) {
      if (id == _audioId) _audioInterrupted();
    }
  }

  void _showView(api.PhoneBrowserView view) {
    final moved = view.url != _view?.url;
    _view = view;
    if (moved) _recents.visit(view.url, notify: false);
    if (view.lease.isNotEmpty) _autoTakeAttempted = false;
    if (_addressDraft == null && !_addressFocus.hasFocus) {
      _address.text = _home ? '' : shownUrl(view.url);
    }
    if (_home) {
      _focusBlank();
    } else {
      _focusedBlank = null;
    }
  }

  Future<void> _readProfiles(int watch, String machine) async {
    try {
      final roster = BrowserProfiles.decode(await widget.bridge.phoneBrowserProfiles(machine));
      if (!mounted || watch != _watchId) return;
      setState(() {
        _profiles = roster;
        _profile = roster.defaultProfile;
        _resetBrowser();
      });
    } catch (_) {
      if (!mounted || watch != _watchId) return;
      _watchRetry = Timer(Duration(seconds: _watchDelay), _connect);
      if (_watchDelay < 16) _watchDelay *= 2;
    }
  }

  void _connect() {
    final watch = ++_watchId;
    _watchRetry?.cancel();
    unawaited(_watch?.cancel());
    _watch = null;
    _pendingFrame = null;
    final machine = widget.machineId;
    final profile = _profile;
    if (profile.isEmpty) {
      unawaited(_readProfiles(watch, machine));
      return;
    }

    void ended() {
      if (!mounted || watch != _watchId) return;
      ++_watchId;
      unawaited(_watch?.cancel());
      _watch = null;
      _pendingFrame = null;
      _stopAudio();
      setState(() => _connectionEnded = true);
      _watchRetry = Timer(Duration(seconds: _watchDelay), _connect);
      if (_watchDelay < 16) _watchDelay *= 2;
    }

    try {
      _watch = widget.bridge
          .phoneWatchBrowser(machine, profile: profile)
          .listen(
            (update) {
              if (!mounted || watch != _watchId) return;
              switch (update) {
                case api.PhoneBrowserUpdate_View(:final view):
                  setState(() {
                    _connectionEnded = false;
                    _showView(view);
                  });
                  if (view.lease.isEmpty &&
                      view.running == true &&
                      view.heldElsewhere != true &&
                      view.agentGrant != 'full' &&
                      !_busy &&
                      !_autoTakeAttempted) {
                    unawaited(_takeControl(explicit: false));
                  }
                case api.PhoneBrowserUpdate_Frame(
                  :final data,
                  :final width,
                  :final height,
                ):
                  _pendingFrame = (
                    watch: watch,
                    data: data,
                    width: width,
                    height: height,
                  );
                  unawaited(_decodeFrames());
                case api.PhoneBrowserUpdate_Audio(
                  :final data,
                  :final sampleRate,
                  :final channels,
                ):
                  unawaited(_playAudio(data, sampleRate, channels));
                case api.PhoneBrowserUpdate_Gap():
                  unawaited(_flushAudio());
                case api.PhoneBrowserUpdate_Error():
                  ended();
              }
            },
            onError: (Object _) => ended(),
            onDone: ended,
          );
    } catch (_) {
      ended();
    }
  }

  // Keep at most the newest waiting frame while one is being decoded.
  Future<void> _decodeFrames() async {
    if (_decoding) return;
    _decoding = true;
    while (true) {
      final frame = _pendingFrame;
      if (frame == null) break;
      _pendingFrame = null;
      if (frame.width <= 0 || frame.height <= 0) continue;
      try {
        final codec = await ui.instantiateImageCodec(base64Decode(frame.data));
        try {
          final decoded = await codec.getNextFrame();
          if (!mounted || frame.watch != _watchId) {
            decoded.image.dispose();
            continue;
          }
          _watchDelay = 1;
          setState(() {
            _frame?.dispose();
            _frame = decoded.image;
            _width = frame.width.toDouble();
            _height = frame.height.toDouble();
          });
        } finally {
          codec.dispose();
        }
      } catch (_) {
        // A bad frame does not replace the last good one.
      }
    }
    _decoding = false;
  }

  void _release(
    KantoBridge bridge,
    String machine,
    String profile,
    api.PhoneBrowserView? view,
  ) {
    if (view == null || view.lease.isEmpty) return;
    unawaited(
      bridge
          .phoneBrowserControl(machine, false, view.lease, profile: profile)
          .catchError((Object _) => view),
    );
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _recents.removeListener(_recentsChanged);
    _clearNotice();
    _stopAudio(forget: true);
    _release(widget.bridge, widget.machineId, _profile, _view);
    _watchId++;
    _watchRetry?.cancel();
    unawaited(_watch?.cancel());
    _pendingFrame = null;
    _frame?.dispose();
    _address.dispose();
    _addressFocus.removeListener(_addressFocusChanged);
    _addressFocus.dispose();
    _pageText.dispose();
    _pageFocus.dispose();
    super.dispose();
  }

  void _clearNotice() => _toast.clear();

  void _showNotice(String message) {
    if (widget.visible && _appActive) {
      _toast.show(context, message, bottomOffset: toolBar);
    }
  }

  bool _sameBrowser(int id) => mounted && _browserId == id;

  Future<bool> _act(
    api.PhoneBrowserAction action, {
    String text = '',
    double x = 0,
    double y = 0,
  }) async {
    if (_busy) return false;
    if (_profile.isEmpty) {
      _showNotice("Couldn't open the browser. Try again.");
      return false;
    }
    final browser = _browserId;
    final machine = widget.machineId;
    final profile = _profile;
    _clearNotice();
    setState(() {
      _busy = true;
    });
    _wantsAudio = widget.visible && _appActive;
    unawaited(_playAudio());
    try {
      var view = _view;
      if (view == null || view.lease.isEmpty) {
        _autoTakeAttempted = true;
        view = await widget.bridge.phoneBrowserControl(
          machine,
          true,
          const [],
          profile: profile,
        );
      }
      if (!_sameBrowser(browser)) return false;
      final result = await widget.bridge.phoneBrowserInput(
        machine,
        view.lease,
        action,
        profile: profile,
        text: text,
        x: x,
        y: y,
      );
      if (!_sameBrowser(browser)) return false;
      setState(() => _showView(result));
      return true;
    } catch (_) {
      if (_sameBrowser(browser)) {
        final message = switch (action) {
          api.PhoneBrowserAction.navigate ||
          api.PhoneBrowserAction.reload => "Couldn't open the page. Try again.",
          api.PhoneBrowserAction.back => "Couldn't go back. Try again.",
          api.PhoneBrowserAction.forward => "Couldn't go forward. Try again.",
          api.PhoneBrowserAction.newTab =>
            "Couldn't open a new tab. Try again.",
          api.PhoneBrowserAction.selectTab =>
            "Couldn't switch tabs. Try again.",
          api.PhoneBrowserAction.closeTab =>
            "Couldn't close the tab. Try again.",
          api.PhoneBrowserAction.type => "Couldn't type that. Try again.",
          api.PhoneBrowserAction.press ||
          api.PhoneBrowserAction.click => "Couldn't tap that. Try again.",
          api.PhoneBrowserAction.scrollUp ||
          api.PhoneBrowserAction.scrollDown => null,
        };
        if (message != null) _showNotice(message);
      }
      return false;
    } finally {
      if (_sameBrowser(browser)) {
        setState(() {
          _busy = false;
        });
      }
    }
  }

  Future<void> _navigate(String input) async {
    final value = input.trim();
    if (value.isEmpty || _busy) return;
    final browser = _browserId;
    _addressDraft = input;
    final host = value.split(RegExp(r'[/\?#]')).first.split(':').first;
    final local =
        host.toLowerCase() == 'localhost' ||
        RegExp(r'^\d+\.\d+\.\d+\.\d+$').hasMatch(host);
    final isHost =
        !value.contains(RegExp(r'\s')) &&
        !value.contains('://') &&
        (local ||
            (host.contains('.') && RegExp(r'^[a-zA-Z0-9.-]+$').hasMatch(host)));
    final url = value.startsWith('http://') || value.startsWith('https://')
        ? value
        : isHost
        ? '${local ? 'http' : 'https'}://$value'
        : 'https://www.google.com/search?q=${Uri.encodeComponent(value)}';
    FocusScope.of(context).unfocus();
    if (await _act(api.PhoneBrowserAction.navigate, text: url) &&
        _sameBrowser(browser) &&
        _addressDraft == input) {
      _addressDraft = null;
      if (!_addressFocus.hasFocus) {
        _address.text = _home ? '' : shownUrl(_view!.url);
      }
    }
  }

  Future<void> _sendText() async {
    final text = _pageText.text;
    final browser = _browserId;
    if (text.isEmpty) return;
    if (await _act(api.PhoneBrowserAction.type, text: text) &&
        _sameBrowser(browser) &&
        _pageText.text == text) {
      _pageText.clear();
      setState(() {});
    }
  }

  void _resetBrowser() {
    _recents.removeListener(_recentsChanged);
    _followRecents();
    _browserId++;
    _autoTakeAttempted = false;
    _busy = false;
    _clearNotice();
    _stopAudio(forget: true);
    _view = null;
    _frame?.dispose();
    _frame = null;
    _addressDraft = null;
    _address.clear();
    _pageText.clear();
    _controls = false;
    _focusedBlank = null;
    _connectionEnded = false;
    _watchDelay = 1;
    _connect();
  }

  void _selectProfile(String profile) {
    if (_busy || profile == _profile) return;
    _release(widget.bridge, widget.machineId, _profile, _view);
    setState(() {
      _profile = profile;
      _resetBrowser();
    });
  }

  Future<void> _setGrant(String grant) async {
    if (_busy || _profile.isEmpty) return;
    final browser = _browserId;
    final machine = widget.machineId;
    final profile = _profile;
    _clearNotice();
    setState(() => _busy = true);
    try {
      final view = await widget.bridge.phoneBrowserGrant(
        machine,
        profile,
        grant,
      );
      if (_sameBrowser(browser)) setState(() => _showView(view));
    } catch (_) {
      if (_sameBrowser(browser) && _view?.agentGrant != grant) {
        _showNotice("Couldn't change access. Try again.");
      }
    } finally {
      if (_sameBrowser(browser)) setState(() => _busy = false);
    }
  }

  Future<void> _takeControl({required bool explicit}) async {
    if (_busy || _profile.isEmpty) return;
    final browser = _browserId;
    final machine = widget.machineId;
    final profile = _profile;
    _autoTakeAttempted = true;
    if (explicit) _clearNotice();
    setState(() => _busy = true);
    try {
      final view = await widget.bridge.phoneBrowserControl(
        machine,
        true,
        const [],
        profile: profile,
      );
      if (_sameBrowser(browser)) setState(() => _showView(view));
    } catch (_) {
      if (explicit && _sameBrowser(browser)) {
        _showNotice("Couldn't take control. Try again.");
      }
    } finally {
      if (_sameBrowser(browser)) setState(() => _busy = false);
    }
  }

  Widget _button(
    String label,
    VoidCallback? onPressed, {
    bool selected = false,
    bool outlined = false,
  }) {
    final colors = KantoColors.of(context);
    return TextButton(
      style: TextButton.styleFrom(
        foregroundColor: colors.textSecondary,
        backgroundColor: selected
            ? colors.selected
            : outlined
            ? colors.raised
            : null,
        minimumSize: const Size(44, 30),
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(4),
          side: outlined ? BorderSide(color: colors.border) : BorderSide.none,
        ),
        textStyle: const TextStyle(fontSize: 13, letterSpacing: 0),
      ),
      onPressed: onPressed,
      child: Text(label),
    );
  }

  /// Browser-owned controls hosted by the tools frame's bottom More sheet.
  List<Widget> moreActions(Widget Function(String, VoidCallback?) action) {
    final colors = KantoColors.of(context);
    return [
      if (_running && _view?.lease.isEmpty == true)
        action(
          'Take control',
          _busy ? null : () => _takeControl(explicit: true),
        ),
      if (_connectionEnded || _view?.running == false)
        action(
          _connectionEnded ? 'Reconnect' : 'Refresh',
          _busy
              ? null
              : () {
                  _clearNotice();
                  _watchDelay = 1;
                  setState(_connect);
                },
        ),
      DefaultTextStyle(
        style: TextStyle(
          fontFamily: Theme.of(context).textTheme.bodyMedium?.fontFamily,
          color: colors.textSecondary,
          fontSize: 12,
          letterSpacing: 0,
        ),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 10.8, vertical: 10),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Row(
                mainAxisAlignment: MainAxisAlignment.spaceBetween,
                children: [
                  const Text('Profile'),
                  Container(
                    width: 120,
                    height: 30,
                    padding: const EdgeInsets.symmetric(horizontal: 6),
                    decoration: BoxDecoration(
                      color: colors.input,
                      border: Border.all(color: colors.border),
                      borderRadius: BorderRadius.circular(4),
                    ),
                    child: DropdownButtonHideUnderline(
                      child: DropdownButton<String>(
                        value: _profile.isEmpty ? null : _profile,
                        isExpanded: true,
                        isDense: true,
                        style: TextStyle(
                          fontSize: 12,
                          color: colors.textSecondary,
                          fontFamily: Theme.of(
                            context,
                          ).textTheme.bodyMedium?.fontFamily,
                        ),
                        dropdownColor: colors.raised,
                        icon: const WebIcon.chevronDown(size: 10),
                        hint: const Text('Browser profile'),
                        items: [
                          for (final (:id, name: label) in
                              _profiles?.profiles ?? <SavedBrowserProfile>[])
                            DropdownMenuItem(value: id, child: Text(label)),
                          if (_profiles != null)
                            const DropdownMenuItem(value: 'sandbox', child: Text('Sandbox')),
                        ],
                        onChanged: _busy
                            ? null
                            : (value) {
                                if (value != null) _selectProfile(value);
                              },
                      ),
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 10),
              Row(
                mainAxisAlignment: MainAxisAlignment.spaceBetween,
                children: [
                  const Expanded(child: Text('Agent access')),
                  Container(
                    decoration: BoxDecoration(
                      border: Border.all(color: colors.border),
                      borderRadius: BorderRadius.circular(6),
                    ),
                    clipBehavior: Clip.antiAlias,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        for (final entry in [
                          ('Off', 'none'),
                          ('Watch', 'read_only'),
                          ('Use', 'full'),
                        ])
                          Semantics(
                            label: 'Agent access: ${entry.$1}',
                            selected: _view?.agentGrant == entry.$2,
                            child: Container(
                              decoration: BoxDecoration(
                                border: entry.$1 == 'Off'
                                    ? null
                                    : Border(
                                        left: BorderSide(color: colors.border),
                                      ),
                              ),
                              child: TextButton(
                                onPressed: _busy || _view == null
                                    ? null
                                    : () => _setGrant(entry.$2),
                                style: TextButton.styleFrom(
                                  minimumSize: const Size(0, 30),
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 10,
                                    vertical: 4,
                                  ),
                                  tapTargetSize:
                                      MaterialTapTargetSize.shrinkWrap,
                                  shape: const RoundedRectangleBorder(),
                                  foregroundColor: colors.textSecondary,
                                  backgroundColor: _view?.agentGrant == entry.$2
                                      ? colors.selected
                                      : null,
                                  textStyle: const TextStyle(
                                    fontFamily: 'Phone Sans',
                                    fontSize: 12,
                                    letterSpacing: 0,
                                  ),
                                ),
                                child: Text(entry.$1),
                              ),
                            ),
                          ),
                      ],
                    ),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    ];
  }

  bool get hasPageKeyboard => _running;

  void togglePageKeyboard() {
    setState(() => _controls = !_controls);
    if (_controls) {
      _pageFocus.requestFocus();
    } else {
      _pageFocus.unfocus();
    }
  }

  Widget _pageInput() {
    final colors = KantoColors.of(context);
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        Container(
          color: colors.content,
          padding: const EdgeInsets.fromLTRB(12, 4, 12, 8),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              _button(
                'Send to page',
                _canAct && _pageText.text.isNotEmpty ? _sendText : null,
                outlined: true,
              ),
              const SizedBox(height: 4),
              SizedBox(
                height: 44,
                child: TextField(
                  controller: _pageText,
                  focusNode: _pageFocus,
                  autocorrect: false,
                  enableSuggestions: false,
                  textCapitalization: TextCapitalization.none,
                  onChanged: (_) {
                    _clearNotice();
                    setState(() {});
                  },
                  onSubmitted: (_) => _sendText(),
                  style: const TextStyle(fontSize: 14, letterSpacing: 0),
                  decoration: InputDecoration(
                    hintText: 'Text for the page',
                    filled: true,
                    fillColor: colors.workspaceCanvas,
                    contentPadding: const EdgeInsets.symmetric(horizontal: 12),
                    enabledBorder: OutlineInputBorder(
                      borderRadius: BorderRadius.circular(24),
                      borderSide: BorderSide(color: colors.border),
                    ),
                    focusedBorder: OutlineInputBorder(
                      borderRadius: BorderRadius.circular(24),
                      borderSide: BorderSide(color: colors.textPrimary),
                    ),
                  ),
                ),
              ),
            ],
          ),
        ),
        Container(
          width: double.infinity,
          padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
          decoration: BoxDecoration(
            border: Border(top: BorderSide(color: colors.border)),
          ),
          child: Semantics(
            label: 'Page keys',
            child: Wrap(
              spacing: 4,
              runSpacing: 4,
              children: [
                for (final entry in [
                  ('Esc', 'Escape'),
                  ('Tab', 'Tab'),
                  ('Enter', 'Enter'),
                  ('Backspace', 'Backspace'),
                  ('←', 'ArrowLeft'),
                  ('↑', 'ArrowUp'),
                  ('↓', 'ArrowDown'),
                  ('→', 'ArrowRight'),
                ])
                  Semantics(
                    label: entry.$2,
                    child: _button(
                      entry.$1,
                      _canAct
                          ? () => _act(
                              api.PhoneBrowserAction.press,
                              text: entry.$2,
                            )
                          : null,
                    ),
                  ),
                _button(
                  'Scroll up',
                  _canAct ? () => _act(api.PhoneBrowserAction.scrollUp) : null,
                ),
                _button(
                  'Scroll down',
                  _canAct
                      ? () => _act(api.PhoneBrowserAction.scrollDown)
                      : null,
                ),
              ],
            ),
          ),
        ),
      ],
    );
  }

  /// The phone's one address pill: the site and its address at rest; tap it
  /// to type. Reload sits at its end; More holds the other controls.
  Widget _top() {
    final colors = KantoColors.of(context);
    final editing = _addressFocus.hasFocus;
    final page = !_home;
    return Stack(
      children: [
        ToolTop(
          child: Row(
            children: [
              Expanded(
                child: GestureDetector(
                  onTap: _addressFocus.requestFocus,
                  child: Container(
                    height: toolTouch,
                    padding: const EdgeInsets.only(left: 12.6, right: 3.6),
                    decoration: BoxDecoration(
                      color: editing
                          ? Color.lerp(colors.raised, colors.textPrimary, .08)
                          : colors.raised,
                      borderRadius: BorderRadius.circular(12.6),
                    ),
                    child: Row(
                      children: [
                        ToolIcon(
                          editing || !page ? ToolGlyph.search : ToolGlyph.globe,
                          size: 14.4,
                          stroke: 1.8,
                          color: colors.textSecondary,
                        ),
                        const SizedBox(width: 9),
                        Expanded(
                          child: TextField(
                            controller: _address,
                            focusNode: _addressFocus,
                            onSubmitted: _navigate,
                            onChanged: (value) {
                              _addressDraft = value;
                              _clearNotice();
                              setState(() {});
                            },
                            textInputAction: TextInputAction.go,
                            keyboardType: TextInputType.url,
                            autocorrect: false,
                            enableSuggestions: false,
                            style: toolText(colors.textPrimary),
                            decoration: InputDecoration(
                              isCollapsed: true,
                              filled: false,
                              border: InputBorder.none,
                              enabledBorder: InputBorder.none,
                              focusedBorder: InputBorder.none,
                              hintText: 'Search or enter address',
                              hintStyle: toolText(colors.textMuted),
                            ),
                          ),
                        ),
                        if (editing && _address.text.isNotEmpty)
                          TextFieldTapRegion(
                            child: ToolPress(
                              label: 'Clear',
                              radius: 9,
                              onTap: () {
                                _clearNotice();
                                setState(() {
                                  _addressDraft = '';
                                  _address.clear();
                                });
                              },
                              child: ToolIcon(
                                ToolGlyph.x,
                                stroke: 1.8,
                                color: colors.textSecondary,
                              ),
                            ),
                          )
                        else if (!editing && page)
                          ToolPress(
                            label: 'Reload',
                            radius: 9,
                            onTap: _canAct
                                ? () => _act(api.PhoneBrowserAction.reload)
                                : null,
                            child: ToolIcon(
                              ToolGlyph.reload,
                              size: 15.3,
                              stroke: 1.8,
                              color: colors.textSecondary.withValues(
                                alpha: _canAct ? 1 : .45,
                              ),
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
        // The thin progress line at the foot of the top bar, only while the
        // page is busy.
        if (_busy)
          Positioned(
            left: 0,
            right: 0,
            bottom: 0,
            child: Opacity(
              opacity: phoneReducedMotion(context) ? .5 : 1,
              child: LinearProgressIndicator(
                minHeight: 2,
                value: phoneReducedMotion(context) ? 1 : null,
                color: colors.textPrimary,
                backgroundColor: Colors.transparent,
              ),
            ),
          ),
      ],
    );
  }

  Widget _recentPages(KantoColors colors) {
    final urls = _recents.urls;
    if (urls.isEmpty) return const SizedBox.expand();
    return ListView(
      padding: const EdgeInsets.fromLTRB(14.4, 18, 14.4, 12),
      children: [
        Semantics(
          header: true,
          child: Padding(
            padding: const EdgeInsets.only(bottom: 6),
            child: Text('Recent', style: toolText(colors.textMuted, size: 12)),
          ),
        ),
        for (final url in urls)
          TextFieldTapRegion(
            child: TextButton(
              onPressed: _busy ? null : () => _navigate(url),
              style: TextButton.styleFrom(
                minimumSize: const Size(0, 54),
                padding: const EdgeInsets.symmetric(horizontal: 7.2, vertical: 6),
                alignment: Alignment.centerLeft,
              ),
              child: Row(
                children: [
                  Container(
                    width: 32,
                    height: 32,
                    alignment: Alignment.center,
                    decoration: BoxDecoration(
                      color: colors.raised,
                      borderRadius: BorderRadius.circular(9),
                    ),
                    child: ToolIcon(ToolGlyph.globe, color: colors.textSecondary),
                  ),
                  const SizedBox(width: 12.6),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          Uri.parse(url).host,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: toolText(colors.textPrimary, weight: FontWeight.w600),
                        ),
                        Text(
                          shownUrl(url),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: toolText(colors.textMuted, size: 11.7),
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

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return CallbackShortcuts(
      bindings: {
        const SingleActivator(LogicalKeyboardKey.escape): () {
          if (_addressFocus.hasFocus) _addressFocus.unfocus();
        },
      },
      child: Column(
        children: [
          _top(),
          Expanded(
            child: ColoredBox(
              color: colors.workspaceCanvas,
              child: _home
                  ? _recentPages(colors)
                  : _frame == null
                  ? const SizedBox.expand()
                  : LayoutBuilder(
                      builder: (context, constraints) {
                        final width = constraints.maxWidth;
                        final height = width / (_width / _height);
                        return Align(
                          alignment: Alignment.topCenter,
                          child: SizedBox(
                            width: width,
                            height: height,
                            child: GestureDetector(
                              onTapUp: !_canAct
                                  ? null
                                  : (tap) => _act(
                                      api.PhoneBrowserAction.click,
                                      x: tap.localPosition.dx / width * _width,
                                      y:
                                          tap.localPosition.dy /
                                          height *
                                          _height,
                                    ),
                              onVerticalDragEnd: !_canAct
                                  ? null
                                  : (drag) => _act(
                                      (drag.primaryVelocity ?? 0) > 0
                                          ? api.PhoneBrowserAction.scrollUp
                                          : api.PhoneBrowserAction.scrollDown,
                                    ),
                              child: RawImage(
                                image: _frame,
                                fit: BoxFit.contain,
                              ),
                            ),
                          ),
                        );
                      },
                    ),
            ),
          ),
          if (_running && _controls) _pageInput(),
        ],
      ),
    );
  }
}
