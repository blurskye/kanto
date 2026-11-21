import 'dart:async';
import 'dart:convert';
import 'package:flutter/material.dart';

import '../bridge.dart';
import 'focus_settings_dialog.dart' show focusSettingsBackground;
import '../color_tokens.dart';
import '../composer/advanced_model_settings_page.dart';
import '../rust/api.dart' as api;
import 'phone_settings_shell.dart';
import 'settings_widgets.dart';
import 'settings_icon.dart';
import 'phone_preferences.dart';
import 'phone_settings_detail.dart'
    show
        PhoneSettingsDetail,
        PhoneSettingsMachinePicker,
        SettingsRead,
        PhoneSettingsTile;

/// The ready accounts' models, opening the existing model-default editor.
class ModelOverridesPage extends StatefulWidget {
  const ModelOverridesPage({
    super.key,
    required this.bridge,
    required this.machineId,
    this.browse = false,
  });

  final KantoBridge bridge;
  final String? machineId;
  final bool browse;

  @override
  State<ModelOverridesPage> createState() => _ModelOverridesPageState();
}

class _ModelOverridesPageState extends State<ModelOverridesPage> {
  late String? _machineId = widget.machineId;
  final _models = SettingsRead<List<api.ProviderModels>>();
  StreamSubscription<void>? _modelUpdates;
  final _settings = SettingsRead<Map<String, dynamic>>();
  final _feedback = PhoneSettingsFeedback();
  Map<String, dynamic>? _configuration;
  int _resource = 0;
  bool _saving = false;

  @override
  void initState() {
    super.initState();
    _watchModels();
    _refresh();
  }

  @override
  void didUpdateWidget(ModelOverridesPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge != widget.bridge ||
        oldWidget.machineId != widget.machineId) {
      _select(widget.machineId);
    }
  }

  @override
  void dispose() {
    _modelUpdates?.cancel();
    _models.cancel();
    _settings.cancel();
    _feedback.clear();
    super.dispose();
  }

  void _watchModels() {
    _modelUpdates?.cancel();
    final id = _machineId;
    if (id == null) return;
    final bridge = widget.bridge;
    var baseline = true;
    _modelUpdates = bridge
        .watchProviderAccountChanges(id, () async {
          // The initial read is shared with pull-to-refresh below.
          if (baseline) {
            baseline = false;
            return;
          }
          await _models.load(() => bridge.modelMenu(id), () => setState(() {}));
        })
        .listen((_) {});
  }

  Future<void> _refresh() async {
    final id = _machineId;
    if (id == null) return;
    final bridge = widget.bridge;
    await Future.wait([
      _models.load(() => bridge.modelMenu(id), () => setState(() {})),
      if (!_saving && !widget.browse) _loadConfiguration(),
    ]);
  }

  Future<void> _loadConfiguration() {
    final id = _machineId!;
    final bridge = widget.bridge;
    return _settings.load(
      () async =>
          jsonDecode(await bridge.editorSettings(id)) as Map<String, dynamic>,
      () => setState(() => _configuration = _settings.value),
    );
  }

  void _select(String? id) {
    _resource++;
    _settings.cancel(clear: true);
    _models.cancel(clear: true);
    _feedback.clear();
    setState(() {
      _machineId = id;
      _configuration = null;
      _saving = false;
    });
    _watchModels();
    _refresh();
  }

  Future<void> _allModels() async {
    final id = _machineId!;
    final resource = _resource;
    var choice =
        _configuration!['preferences']['codemode'] as String? ?? 'only';
    await showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      sheetAnimationStyle: AnimationStyle.noAnimation,
      builder: (_) => StatefulBuilder(
        builder: (context, update) => Padding(
          padding: const EdgeInsets.all(18),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Row(
                children: [
                  const Expanded(child: Text('All models')),
                  IconButton(
                    onPressed: () => Navigator.pop(context),
                    icon: const Icon(Icons.close),
                  ),
                ],
              ),
              DropdownButtonFormField<String>(
                initialValue: choice,
                decoration: const InputDecoration(labelText: 'Codemode'),
                items: const [
                  DropdownMenuItem(value: 'off', child: Text('Off')),
                  DropdownMenuItem(value: 'on', child: Text('On')),
                  DropdownMenuItem(value: 'only', child: Text('Only')),
                ],
                onChanged: _saving || resource != _resource
                    ? null
                    : (value) async {
                        if (value == null || _saving || resource != _resource) {
                          return;
                        }
                        final finish = _feedback.begin(
                          context,
                          aboveSheet: true,
                        );
                        final bridge = widget.bridge;
                        final next =
                            jsonDecode(jsonEncode(_configuration))
                                as Map<String, dynamic>;
                        next['preferences']['codemode'] = value;
                        _settings.cancel();
                        setState(() => _saving = true);
                        update(() => choice = value);
                        String response;
                        try {
                          response = await bridge.saveEditorSettings(
                            id,
                            jsonEncode(next),
                          );
                        } catch (_) {
                          if (!mounted || resource != _resource) return;
                          setState(() => _saving = false);
                          if (context.mounted) update(() {});
                          finish(
                            "Couldn't save the codemode setting. Try again.",
                          );
                          _loadConfiguration();
                          return;
                        }
                        if (!mounted || resource != _resource) return;
                        setState(() {
                          _saving = false;
                          try {
                            final saved = jsonDecode(response);
                            if (saved is Map<String, dynamic>) {
                              _configuration = saved;
                            }
                          } on FormatException {
                            // The write was acknowledged. Read the value again.
                          }
                        });
                        if (context.mounted) update(() {});
                        _loadConfiguration();
                      },
              ),
            ],
          ),
        ),
      ),
    );
    _feedback.clear();
  }

  String _query = '';

  Future<void> _open(api.ProviderModels account, api.ModelChoice model) async {
    final id = _machineId!;
    await showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      showDragHandle: true,
      backgroundColor: phoneSettingsBackground(context),
      builder: (context) => FractionallySizedBox(
        heightFactor: .9,
        child: SingleChildScrollView(
          padding: EdgeInsets.fromLTRB(
            12,
            0,
            12,
            16 + MediaQuery.viewInsetsOf(context).bottom,
          ),
          child: AdvancedModelSettingsPage(
            bridge: widget.bridge,
            machineId: id,
            model: account.select(model),
            chatId: null,
            onBack: () => Navigator.of(context).pop(),
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return PhoneSettingsDetail(
      referenceStyle: true,
      title: widget.browse ? 'Browse models' : 'Model overrides',
      surfaceColor: focusSettingsBackground(context),
      onRefresh: _refresh,
      machinePicker: PhoneSettingsMachinePicker(
        bridge: widget.bridge,
        value: _machineId,
        referenceStyle: true,
        onChanged: _saving ? null : _select,
      ),
      children: [
        if (!widget.browse) ...[
          PhoneSettingsCard(
            children: [
              PhoneSettingsTile(
                referenceStyle: true,
                title: 'All models',
                subtitle: _configuration == null
                    ? null
                    : 'Codemode ${_configuration!['preferences']['codemode'] ?? 'only'}',
                iconWidget: const SettingsIcon('Pools & models'),
                onTap: _configuration == null || _saving ? null : _allModels,
              ),
            ],
          ),
          const SizedBox(height: 26),
        ],
        TextField(
          onChanged: (value) =>
              setState(() => _query = value.trim().toLowerCase()),
          style: TextStyle(color: colors.textPrimary, fontSize: 13),
          decoration: InputDecoration(
            hintText: 'Search models',
            isDense: true,
            filled: false,
            constraints: const BoxConstraints.tightFor(height: 44),
            contentPadding: const EdgeInsets.symmetric(
              horizontal: 10,
              vertical: 12,
            ),
            border: OutlineInputBorder(borderRadius: BorderRadius.circular(8)),
          ),
        ),
        const SizedBox(height: 12),
        if (_machineId == null)
          const SettingsNote('No machine is chosen.')
        else
          Builder(
            builder: (context) {
              final providers = _models.value;
              if (providers == null) return const SizedBox.shrink();
              final filtered = [
                for (final provider in providers)
                  (
                    provider,
                    [
                      for (final model in provider.models)
                        if ('${model.label} ${model.id} ${provider.accountLabel}'
                            .toLowerCase()
                            .contains(_query))
                          model,
                    ],
                  ),
              ].where((group) => group.$2.isNotEmpty).toList();
              if (filtered.isEmpty) {
                return Text(
                  'No models found.',
                  style: TextStyle(
                    color: colors.textMuted,
                    fontSize: 11,
                    height: 1.5,
                  ),
                );
              }
              return Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  for (final (provider, models) in filtered)
                    PhoneSettingsSection(
                      title: provider.accountLabel,
                      child: PhoneSettingsCard(
                        iconRows: true,
                        children: [
                          for (final model in models)
                            SettingsRow(
                              label: model.label,
                              icon: Icons.layers_outlined,
                              onTap: () => _open(provider, model),
                            ),
                        ],
                      ),
                    ),
                ],
              );
            },
          ),
      ],
    );
  }
}
