import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../rust/api.dart' as api;
import 'account_model_settings.dart';
import 'choice_page.dart' show ComposerActionToast;

/// The composer's Advanced page: the model default, or this chat's settings,
/// with the controls the model supports.
class AdvancedModelSettingsPage extends StatefulWidget {
  const AdvancedModelSettingsPage({
    super.key,
    required this.bridge,
    required this.machineId,
    required this.model,
    required this.chatId,
    required this.onBack,
  });

  final KantoBridge bridge;
  final String machineId;
  final api.PhoneModelSelection_Direct model;
  final int? chatId;

  /// Returns to the sheet's main page.
  final VoidCallback onBack;

  @override
  State<AdvancedModelSettingsPage> createState() =>
      _AdvancedModelSettingsPageState();
}

/// Each numeric field's index in the state's controllers, in the web's order.
const _outputLimit = 0;
const _temperature = 1;
const _topP = 2;
const _presencePenalty = 3;
const _frequencyPenalty = 4;

const _numberLabels = [
  'Output limit',
  'Temperature',
  'Top P',
  'Presence penalty',
  'Frequency penalty',
];

const _verbosityLabels = {
  'low': 'Concise',
  'medium': 'Balanced',
  'high': 'Detailed',
};

class _AdvancedModelSettingsPageState extends State<AdvancedModelSettingsPage> {
  api.ModelSettingsPage? _page;
  StreamSubscription<api.ModelSettingsPage>? _updates;
  int _resource = 0;
  Timer? _retry;
  bool _saving = false;
  bool _detailsOpen = false;
  final _toast = ComposerActionToast();

  /// True edits the model default; false edits this chat.
  bool _scopeModelDefault = false;
  bool _scopeAccount = false, _resetAccount = false;
  AccountModelSettings? _account;
  Map<String, dynamic>? _inheritance;
  int _defaultsRead = 0;
  bool _inheritModel = false;

  bool get _inheriting => !_scopeAccount &&
      (_scopeModelDefault ? _inheritModel : _inherit);

  api.ModelSettingsValues _effectiveModel(api.ModelSettingsPage page) =>
      _inheritance == null ? page.modelDefault : modelSettingValues(
        _inheritance!['effective_model_default'] as Map<String, dynamic>,
      );

  /// For this chat: true makes it follow the model default.
  bool _inherit = false;
  String _format = 'default';
  String? _verbosity;
  final List<TextEditingController> _numbers = List.generate(
    _numberLabels.length,
    (_) => TextEditingController(),
  );
  final TextEditingController _stops = TextEditingController();
  final TextEditingController _schemaName = TextEditingController();
  final TextEditingController _schema = TextEditingController();

  @override
  void initState() {
    super.initState();
    _watch();
  }

  @override
  void didUpdateWidget(AdvancedModelSettingsPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge == widget.bridge &&
        oldWidget.machineId == widget.machineId &&
        oldWidget.chatId == widget.chatId &&
        oldWidget.model == widget.model) {
      return;
    }
    _resource++;
    _retry?.cancel();
    unawaited(_updates?.cancel());
    _toast.clear();
    _page = null;
    _scopeAccount = false;
    _account = null;
    _inheritance = null;
    _inheritModel = false;
    _resetAccount = false;
    _saving = false;
    _detailsOpen = false;
    _watch();
  }

  void _watch({int delay = 500}) {
    final resource = _resource;
    final bridge = widget.bridge;
    final machine = widget.machineId;
    final model = widget.model;
    final chat = widget.chatId;
    _updates = bridge
        .watchProviderAccountChanges(machine, () async {
          try {
            return await bridge.loadModelSettings(machine, model, chat);
          } catch (_) {
            if (mounted && resource == _resource) {
              _retry?.cancel();
              _retry = Timer(Duration(milliseconds: delay), () {
                unawaited(_updates?.cancel());
                _watch(delay: delay < 8000 ? delay * 2 : delay);
              });
            }
            rethrow;
          }
        }, also: const {api.PhoneChangeDomain.configuration})
        .listen((page) {
          if (mounted && resource == _resource) {
            _retry?.cancel();
            _applyPage(page);
            unawaited(_readDefaults(page));
          }
        });
  }

  Future<void> _readDefaults(api.ModelSettingsPage page) async {
    final resource = _resource;
    final read = ++_defaultsRead;
    final bridge = widget.bridge;
    final machine = widget.machineId;
    final target = page.target;
    bool current() => mounted && resource == _resource && read == _defaultsRead &&
        _page?.target == target && _page?.revision == page.revision;
    await Future.wait<void>([
      () async {
        try {
          final account = AccountModelSettings.decode(await bridge.phoneLoadAccountModelSettings(
            machine, jsonEncode(accountModelTarget(target)),
          ));
          if (current() && !_scopeAccount) setState(() => _account = account);
        } catch (_) {}
      }(),
      () async {
        try {
          final view = jsonDecode(await bridge.phoneLoadModelSettingsInheritance(
            machine, jsonEncode({
              ...accountModelTarget(target), 'model_id': target.modelId, 'chat_id': target.chatId,
            }),
          )) as Map<String, dynamic>;
          if (current() && view['revision'] == page.revision) {
            setState(() {
              final first = _inheritance == null;
              _inheritance = view['inheritance'] as Map<String, dynamic>;
              if (first && !_saving && !_scopeAccount) {
                if (_scopeModelDefault && _formValues() == page.modelDefault) {
                  _inheritModel = _inheritance?['model_has_override'] == false;
                  if (_inheritModel) _show(_effectiveModel(page));
                }
              }
            });
          }
        } catch (_) {}
      }(),
    ]);
  }

  @override
  void dispose() {
    _retry?.cancel();
    _updates?.cancel();
    _toast.clear();
    for (final controller in [..._numbers, _stops, _schemaName, _schema]) {
      controller.dispose();
    }
    super.dispose();
  }

  void _applyPage(api.ModelSettingsPage page) {
    final previous = _page;
    if (_saving || _scopeAccount ||
        (previous != null &&
            (_formValues() !=
                    (_scopeModelDefault
                        ? previous.modelDefault
                        : previous.effective) ||
                (!_scopeModelDefault &&
                    _inherit == previous.hasChatOverride)))) {
      return;
    }
    setState(() {
      _page = page;
      if (previous == null || page.target.chatId == null) {
        _scopeModelDefault = page.target.chatId == null;
      }
      _inherit = !page.hasChatOverride;
      _show(_scopeModelDefault ? page.modelDefault : page.effective);
    });
  }

  /// Fills the form from one set of settings. Scope and the inherit switch
  /// are left as they are.
  void _show(api.ModelSettingsValues values) {
    _numbers[_outputLimit].text = values.maxOutputTokens;
    _numbers[_temperature].text = values.temperature;
    _numbers[_topP].text = values.topP;
    _numbers[_presencePenalty].text = values.presencePenalty;
    _numbers[_frequencyPenalty].text = values.frequencyPenalty;
    _stops.text = values.stops;
    _verbosity = values.verbosity;
    _format = values.format;
    _schemaName.text = values.schemaName;
    _schema.text = values.schema;
  }

  api.ModelSettingsValues _formValues() => api.ModelSettingsValues(
    maxOutputTokens: _numbers[_outputLimit].text,
    temperature: _numbers[_temperature].text,
    topP: _numbers[_topP].text,
    presencePenalty: _numbers[_presencePenalty].text,
    frequencyPenalty: _numbers[_frequencyPenalty].text,
    stops: _stops.text,
    verbosity: _verbosity,
    format: _format,
    schemaName: _schemaName.text,
    schema: _schema.text,
  );

  /// Every setting left to the provider.
  api.ModelSettingsValues _blankValues() => api.ModelSettingsValues(
    maxOutputTokens: '',
    temperature: '',
    topP: '',
    presencePenalty: '',
    frequencyPenalty: '',
    stops: '',
    format: 'default',
    schemaName: '',
    schema: '',
  );

  void _pickScope(String? scope) {
    final page = _page;
    final account = _account;
    if (page == null || _saving || (scope == 'account' && account == null)) return;
    if (scope == (_scopeAccount ? 'account' : _scopeModelDefault ? 'model' : 'chat')) return;
    _edit(() {
      _scopeModelDefault = scope == 'model';
      _scopeAccount = scope == 'account';
      _inheritModel = scope == 'model' && _inheritance?['model_has_override'] == false;
      _resetAccount = false;
      _inherit = !page.hasChatOverride;
      _show(_scopeAccount ? account!.values : _scopeModelDefault
          ? (_inheritModel ? _effectiveModel(page) : page.modelDefault)
          : page.effective);
    });
  }

  void _setInherit(api.ModelSettingsPage page, bool value) {
    _edit(() {
      _inherit = value;
      if (value) _show(_effectiveModel(page));
    });
  }

  void _resetAll() => _edit(() {
    _inherit = false;
    _inheritModel = false;
    if (_scopeAccount) _resetAccount = true;
    _show(_blankValues());
  });

  void _edit(VoidCallback change) {
    _toast.clear();
    setState(change);
  }

  Future<void> _save(api.ModelSettingsPage page) async {
    if (_saving) return;
    final resource = _resource;
    _toast.clear();
    setState(() => _saving = true);
    try {
      if (_scopeAccount) {
        await widget.bridge.phoneSaveAccountModelSettings(
          widget.machineId, _account!.save(page.target, _formValues(), reset: _resetAccount),
        );
      } else {
        await widget.bridge.saveModelSettings(
          widget.machineId,
          api.ModelSettingsSave(
            target: page.target,
            revision: page.revision,
            scopeModelDefault: _scopeModelDefault,
            inherit: _scopeModelDefault ? _inheritModel : _inherit,
            values: _formValues(),
          ),
        );
      }
    } catch (_) {
      if (!mounted || resource != _resource) return;
      setState(() => _saving = false);
      if (ModalRoute.of(context)?.isCurrent != false) {
        _toast.show(context, _scopeAccount
            ? "Couldn't save. Try again."
            : "Couldn't save the model settings. Try again.");
      }
      return;
    }
    if (!mounted || resource != _resource) return;
    setState(() => _saving = false);
    if (ModalRoute.of(context)?.isCurrent != false) widget.onBack();
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final page = _page;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Align(
          alignment: Alignment.centerLeft,
          child: TextButton(
            key: const ValueKey('advanced-back'),
            onPressed: _saving ? null : widget.onBack,
            style: TextButton.styleFrom(
              foregroundColor: colors.textMuted,
              padding: const EdgeInsets.symmetric(horizontal: 8),
            ),
            child: const Text(
              '‹ Back',
              style: TextStyle(fontSize: 12, fontWeight: FontWeight.w400),
            ),
          ),
        ),
        if (page != null) _form(page),
      ],
    );
  }

  Widget _form(api.ModelSettingsPage page) {
    final colors = KantoColors.of(context);
    final caps = page.capabilities;
    final hasChat = page.target.chatId != null;
    final inheriting = _inheriting;
    final numbers = <Widget>[
      if (caps.maxOutputTokens != null)
        _numberField(
          _outputLimit,
          min: 1,
          max: caps.maxOutputTokens!.toDouble(),
          whole: true,
        ),
      if (caps.temperature != null)
        _limitField(_temperature, caps.temperature!),
      if (caps.topP != null) _limitField(_topP, caps.topP!),
      if (caps.presencePenalty != null)
        _limitField(_presencePenalty, caps.presencePenalty!),
      if (caps.frequencyPenalty != null)
        _limitField(_frequencyPenalty, caps.frequencyPenalty!),
    ];
    final unsupported =
        numbers.isEmpty &&
        caps.verbosity.isEmpty &&
        caps.stopLimit == null &&
        !caps.text &&
        !caps.json &&
        !caps.jsonSchema;
    final levels = <({String? value, String label, bool enabled})>[
      (value: null, label: 'Default', enabled: !_saving),
      for (final level in caps.verbosity)
        (
          value: level,
          label: _verbosityLabels[level] ?? level,
          enabled: !_saving,
        ),
    ];
    final formats = <({String? value, String label, bool enabled})>[
      (value: 'default', label: 'Default', enabled: !_saving),
      if (caps.text) (value: 'text', label: 'Text', enabled: !_saving),
      if (caps.json) (value: 'json', label: 'JSON', enabled: !_saving),
      if (caps.jsonSchema)
        (value: 'schema', label: 'Schema', enabled: !_saving),
    ];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: const EdgeInsets.only(bottom: 4),
          child: Text(
            '${page.target.modelId} · ${page.target.providerId}',
            style: TextStyle(color: colors.textMuted, fontSize: 11),
          ),
        ),
        _setting(
          'Apply to',
          _segments(
            [
              (value: 'chat', label: 'This chat', enabled: hasChat && !_saving),
              (value: 'model', label: 'Model default', enabled: !_saving),
              if (_account != null)
                (value: 'account', label: 'Account default', enabled: !_saving),
            ],
            _scopeAccount ? 'account' : _scopeModelDefault ? 'model' : 'chat',
            _pickScope,
            stretch: true,
          ),
        ),
        if (!_scopeAccount && _scopeModelDefault && _inheritance != null)
          _settingRow(
            'Use account default',
            Switch(
              value: _inheritModel,
              onChanged: _saving ? null : (value) => _edit(() {
                _inheritModel = value;
                _show(value ? (_account?.values ?? _effectiveModel(page)) : page.modelDefault);
              }),
            ),
          ),
        if (!hasChat && !_scopeAccount)
          _note(
            'Send a message first to customize this chat.',
            colors.textMuted,
          )
        else if (!_scopeAccount && !_scopeModelDefault)
          _inheritRow(page),
        if (unsupported)
          _note('This model has no advanced settings.', colors.textMuted),
        IgnorePointer(
          ignoring: inheriting || _saving,
          child: Opacity(
            opacity: inheriting || _saving ? 0.6 : 1,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                ...numbers,
                if (caps.verbosity.isNotEmpty)
                  _settingRow(
                    'Verbosity',
                    _segments(
                      levels,
                      _verbosity,
                      (value) => _edit(() => _verbosity = value),
                    ),
                  ),
                if (caps.text || caps.json || caps.jsonSchema)
                  _settingRow(
                    'Output format',
                    _segments(
                      formats,
                      _format,
                      (value) => _edit(() => _format = value ?? 'default'),
                    ),
                  ),
                if (_format == 'schema') ...[
                  _setting(
                    'Schema name',
                    TextField(
                      key: const ValueKey('model-setting-schema-name'),
                      controller: _schemaName,
                      readOnly: _saving || inheriting,
                      onChanged: (_) => _toast.clear(),
                    ),
                  ),
                  _setting(
                    'JSON schema',
                    TextField(
                      key: const ValueKey('model-setting-schema'),
                      controller: _schema,
                      readOnly: _saving || inheriting,
                      onChanged: (_) => _toast.clear(),
                      minLines: 4,
                      maxLines: 10,
                    ),
                  ),
                ],
                if (caps.stopLimit != null)
                  _setting(
                    'Stop sequences · one per line, up to ${caps.stopLimit}',
                    TextField(
                      key: const ValueKey('model-setting-stops'),
                      controller: _stops,
                      minLines: 2,
                      maxLines: 6,
                      readOnly: _saving || inheriting,
                      onChanged: (_) => _edit(() {}),
                    ),
                    action: TextButton(
                      onPressed: _stops.text.isEmpty
                          ? null
                          : () => _edit(_stops.clear),
                      child: const Text('Reset'),
                    ),
                  ),
              ],
            ),
          ),
        ),
        Padding(
          padding: const EdgeInsets.only(top: 14),
          child: InkWell(
            onTap: () => setState(() => _detailsOpen = !_detailsOpen),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(
                  _detailsOpen
                      ? Icons.arrow_drop_down_rounded
                      : Icons.play_arrow_rounded,
                  size: 14,
                  color: colors.textMuted,
                ),
                Text(
                  'Control details',
                  style: TextStyle(color: colors.textMuted, fontSize: 11),
                ),
              ],
            ),
          ),
        ),
        if (_detailsOpen) ...[
          _note(
            'Only settings this model supports are shown. Changes apply to new runs.',
            colors.textMuted,
          ),
          _note('Set Temperature or Top P, not both.', colors.textMuted),
        ],
        Padding(
          padding: const EdgeInsets.only(top: 12),
          child: Divider(height: 1, thickness: 1, color: colors.border),
        ),
        Padding(
          padding: const EdgeInsets.only(top: 11),
          child: Wrap(
            alignment: WrapAlignment.spaceBetween,
            crossAxisAlignment: WrapCrossAlignment.center,
            spacing: 8,
            runSpacing: 4,
            children: [
              TextButton(
                onPressed: _saving ? null : _resetAll,
                child: const Text('Reset all', style: TextStyle(fontSize: 12)),
              ),
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  TextButton(
                    onPressed: _saving ? null : widget.onBack,
                    style: TextButton.styleFrom(
                      foregroundColor: colors.textSecondary,
                    ),
                    child: const Text('Cancel', style: TextStyle(fontSize: 12)),
                  ),
                  const SizedBox(width: 8),
                  _saveButton(page),
                ],
              ),
            ],
          ),
        ),
      ],
    );
  }

  Widget _inheritRow(api.ModelSettingsPage page) {
    final colors = KantoColors.of(context);
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 4),
      child: Row(
        children: [
          Expanded(
            child: Text(
              'Use saved model default',
              style: TextStyle(color: colors.textPrimary, fontSize: 14.4),
            ),
          ),
          Switch(
            value: _inherit,
            onChanged: _saving ? null : (value) => _setInherit(page, value),
          ),
        ],
      ),
    );
  }

  Widget _limitField(int index, api.ModelSettingsLimit limit) => _numberField(
    index,
    min: limit.min,
    max: limit.max,
    hint: limit.defaultHint,
  );

  /// A numeric setting: a slider beside a typed value. A blank value means the
  /// provider default, and the hint shows what that default is.
  Widget _numberField(
    int index, {
    required double min,
    required double max,
    String? hint,
    bool whole = false,
  }) {
    final controller = _numbers[index];
    final typed = double.tryParse(controller.text.trim());
    final fallback = double.tryParse(hint ?? '') ?? min;
    final shown = (typed != null && typed.isFinite ? typed : fallback)
        .clamp(min, max)
        .toDouble();
    return _setting(
      _numberLabels[index],
      Row(
        children: [
          Expanded(
            child: max > min
                ? Slider(
                    value: shown,
                    min: min,
                    max: max,
                    onChanged: _saving
                        ? null
                        : (value) => _edit(
                            () => controller.text = _sliderText(
                              value,
                              whole: whole,
                            ),
                          ),
                  )
                : const SizedBox.shrink(),
          ),
          SizedBox(
            width: 88,
            child: TextField(
              key: ValueKey('model-setting-$index'),
              controller: controller,
              keyboardType: const TextInputType.numberWithOptions(
                decimal: true,
                signed: true,
              ),
              decoration: InputDecoration(
                isDense: true,
                hintText: hint ?? 'Default',
              ),
              readOnly: _saving || _inheriting,
              onChanged: (_) => _edit(() {}),
            ),
          ),
        ],
      ),
      action: TextButton(
        onPressed: controller.text.isEmpty || _saving
            ? null
            : () => _edit(controller.clear),
        child: const Text('Reset'),
      ),
    );
  }

  Widget _setting(String label, Widget control, {Widget? action}) {
    final colors = KantoColors.of(context);
    return Padding(
      padding: const EdgeInsets.fromLTRB(0, 8, 0, 4),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Expanded(
                child: Text(
                  label,
                  style: TextStyle(color: colors.textSecondary, fontSize: 13),
                ),
              ),
              ?action,
            ],
          ),
          control,
        ],
      ),
    );
  }

  /// A label and its control on one row, as the web's Apply to and option rows.
  Widget _settingRow(String label, Widget control) {
    final colors = KantoColors.of(context);
    return Padding(
      padding: const EdgeInsets.fromLTRB(0, 18, 0, 6),
      child: Wrap(
        alignment: WrapAlignment.spaceBetween,
        crossAxisAlignment: WrapCrossAlignment.center,
        spacing: 12,
        runSpacing: 8,
        children: [
          Text(
            label,
            style: TextStyle(color: colors.textPrimary, fontSize: 12),
          ),
          control,
        ],
      ),
    );
  }

  /// The web's segmented choice: a bordered track with the selected option raised.
  Widget _segments(
    List<({String? value, String label, bool enabled})> options,
    String? selected,
    ValueChanged<String?> onPicked, {
    bool stretch = false,
  }) {
    final colors = KantoColors.of(context);
    return DecoratedBox(
      decoration: BoxDecoration(
        color: colors.input,
        border: Border.all(color: colors.border),
        borderRadius: BorderRadius.circular(9),
      ),
      child: Padding(
        padding: const EdgeInsets.all(3),
        child: stretch
            ? Row(
                children: [
                  for (final option in options)
                    Expanded(child: _segment(option, option.value == selected, onPicked)),
                ],
              )
            : Wrap(
                runSpacing: 3,
                children: [
                  for (final option in options)
                    _segment(option, option.value == selected, onPicked),
                ],
              ),
      ),
    );
  }

  Widget _segment(
    ({String? value, String label, bool enabled}) option,
    bool selected,
    ValueChanged<String?> onPicked,
  ) {
    final colors = KantoColors.of(context);
    final textColor = !option.enabled
        ? colors.textMuted
        : selected
        ? colors.textPrimary
        : colors.textSecondary;
    return Material(
      color: selected ? colors.selected : Colors.transparent,
      borderRadius: BorderRadius.circular(7),
      child: InkWell(
        borderRadius: BorderRadius.circular(7),
        onTap: option.enabled ? () => onPicked(option.value) : null,
        child: Container(
          constraints: const BoxConstraints(minHeight: 44),
          padding: const EdgeInsets.symmetric(horizontal: 10),
          child: Align(
            alignment: Alignment.center,
            widthFactor: 1,
            heightFactor: 1,
            child: Text(
              option.label,
              textAlign: TextAlign.center,
              style: TextStyle(color: textColor, fontSize: 12),
            ),
          ),
        ),
      ),
    );
  }

  /// The web's Save button: a dark block with a light label.
  Widget _saveButton(api.ModelSettingsPage page) {
    final colors = KantoColors.of(context);
    return Material(
      color: colors.textPrimary,
      borderRadius: BorderRadius.circular(8),
      child: InkWell(
        borderRadius: BorderRadius.circular(8),
        onTap: _saving ? null : () => _save(page),
        child: Container(
          constraints: const BoxConstraints(minWidth: 46, minHeight: 44),
          alignment: Alignment.center,
          padding: const EdgeInsets.symmetric(horizontal: 6),
          child: Text(
            _saving ? 'Saving…' : 'Save',
            style: TextStyle(
              color: colors.textInverse,
              fontSize: 12,
              fontWeight: FontWeight.w600,
            ),
          ),
        ),
      ),
    );
  }

  Widget _note(String text, Color color) => Padding(
    padding: EdgeInsets.zero,
    child: Text(
      text,
      style: TextStyle(color: color, fontSize: 11, height: 1.6),
    ),
  );
}

/// Whole numbers print without a decimal point; other values keep two places,
/// as the web's slider does.
String _sliderText(double value, {required bool whole}) {
  if (whole) return '${value.round()}';
  return value.toStringAsFixed(2).replaceFirst(RegExp(r'\.?0+$'), '');
}
