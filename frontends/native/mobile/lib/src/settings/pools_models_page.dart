import 'package:flutter/material.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../phone_motion.dart';
import '../rust/api.dart' as api;
import 'settings_widgets.dart';
import 'phone_settings_detail.dart';
import 'phone_preferences.dart';
import 'model_overrides_page.dart';
import 'machine_defaults_section.dart';
import 'pool_create_dialog.dart';

class PoolsModelsPage extends StatefulWidget {
  const PoolsModelsPage({
    super.key,
    required this.bridge,
    required this.machineId,
  });
  final KantoBridge bridge;
  final String? machineId;
  @override
  State<PoolsModelsPage> createState() => _PoolsModelsPageState();
}

class _PoolsModelsPageState extends State<PoolsModelsPage> {
  late String? _machineId = widget.machineId;
  final _pools = SettingsRead<List<api.PoolRow>>();
  final _feedback = PhoneSettingsFeedback();
  bool _opening = false;
  int _selection = 0;
  String _query = '';
  final _createStates = WidgetStatesController();

  @override
  void initState() {
    super.initState();
    _refresh();
  }

  @override
  void didUpdateWidget(PoolsModelsPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.machineId != widget.machineId ||
        !identical(oldWidget.bridge, widget.bridge)) {
      _selectMachine(widget.machineId);
    }
  }

  @override
  void dispose() {
    _pools.cancel();
    _createStates.dispose();
    super.dispose();
  }

  void _selectMachine(String? id) {
    _pools.cancel(clear: true);
    _feedback.clear();
    setState(() {
      _selection++;
      _machineId = id;
      _query = '';
      _opening = false;
    });
    _refresh();
  }

  Future<void> _refresh() async {
    final machineId = _machineId;
    final bridge = widget.bridge;
    if (machineId == null) return;
    await _pools.load(() => bridge.poolRows(machineId), () => setState(() {}));
  }

  Future<void> _create() async {
    final machineId = _machineId;
    if (machineId == null || _opening) return;
    final selection = _selection;
    bool current() => mounted && selection == _selection;
    final finish = _feedback.begin(context);
    setState(() => _opening = true);
    final bool? saved;
    try {
      saved = await createPool(context, widget.bridge, machineId, current);
    } catch (_) {
      if (!current()) return;
      setState(() => _opening = false);
      finish("Couldn't open the pool. Try again.");
      return;
    }
    if (!current()) return;
    setState(() => _opening = false);
    if (saved == true) await _refresh();
  }

  String _poolSubtitle(api.PoolRow pool) => [
    ?poolRoutingLabel(pool.routing),
    '${pool.members} members',
    if (pool.paused) 'Paused',
    if (pool.retired) 'Retired',
  ].join(' · ');

  @override
  Widget build(BuildContext context) => PhoneSettingsDetail(
    title: 'Pools & models',
    referenceStyle: true,
    onRefresh: _refresh,
    machinePicker: PhoneSettingsMachinePicker(
      bridge: widget.bridge,
      value: _machineId,
      referenceStyle: true,
      onChanged: _opening ? null : _selectMachine,
    ),
    children: [
      if (_machineId == null)
        const SettingsNote('No machine is chosen.')
      else ...[
        PhoneSettingsSection(
          title: 'Pools',
          action: FilledButton(
            onPressed: _opening ? null : _create,
            child: const Text('+ New pool'),
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (_pools.value case final pools?)
                Builder(
                  builder: (context) {
                    final colors = KantoColors.of(context);
                    final rows = pools.where(
                      (pool) => pool.label.toLowerCase().contains(
                        _query.toLowerCase(),
                      ),
                    );
                    return Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        if (pools.length > 4 || _query.isNotEmpty) ...[
                          TextField(
                            onChanged: (value) {
                              _feedback.clear();
                              setState(() => _query = value);
                            },
                            style: TextStyle(
                              color: colors.textPrimary,
                              fontSize: 13,
                            ),
                            decoration: InputDecoration(
                              hintText: 'Search pools',
                              hintStyle: TextStyle(
                                color: colors.textMuted,
                                fontSize: 13,
                              ),
                              contentPadding: const EdgeInsets.symmetric(
                                horizontal: 10,
                                vertical: 6,
                              ),
                              constraints: const BoxConstraints(minHeight: 34),
                              enabledBorder: OutlineInputBorder(
                                borderRadius: BorderRadius.circular(8),
                                borderSide: BorderSide(color: colors.border),
                              ),
                              focusedBorder: OutlineInputBorder(
                                borderRadius: BorderRadius.circular(8),
                                borderSide: BorderSide(color: colors.textMuted),
                              ),
                            ),
                          ),
                          const SizedBox(height: 8),
                        ],
                        PhoneSettingsCard(
                          children: [
                            if (rows.isEmpty)
                              Padding(
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 16,
                                  vertical: 32,
                                ),
                                child: Column(
                                  children: [
                                    Text(
                                      'Share one model across several accounts',
                                      textAlign: TextAlign.center,
                                      style: TextStyle(
                                        color: colors.textMuted,
                                        fontSize: 13,
                                      ),
                                    ),
                                    const SizedBox(height: 8),
                                    ValueListenableBuilder<Set<WidgetState>>(
                                      valueListenable: _createStates,
                                      builder: (context, states, _) =>
                                          AnimatedContainer(
                                            duration: phoneMotionDuration(
                                              context,
                                              120,
                                            ),
                                            curve: const Cubic(.25, .1, .25, 1),
                                            decoration: BoxDecoration(
                                              color:
                                                  states.contains(
                                                    WidgetState.hovered,
                                                  )
                                                  ? colors.hover
                                                  : Colors.transparent,
                                              borderRadius:
                                                  BorderRadius.circular(8),
                                              border: Border.all(
                                                color:
                                                    states.contains(
                                                      WidgetState.focused,
                                                    )
                                                    ? colors.textPrimary
                                                    : colors.border,
                                                width:
                                                    states.contains(
                                                      WidgetState.focused,
                                                    )
                                                    ? 2
                                                    : 1,
                                              ),
                                            ),
                                            child: TextButton(
                                              statesController: _createStates,
                                              onPressed: _create,
                                              style: TextButton.styleFrom(
                                                foregroundColor:
                                                    colors.textPrimary,
                                                enabledMouseCursor:
                                                    SystemMouseCursors.click,
                                                minimumSize: const Size(44, 44),
                                                padding:
                                                    const EdgeInsets.symmetric(
                                                      horizontal: 12,
                                                    ),
                                                textStyle: Theme.of(context)
                                                    .textTheme
                                                    .labelLarge
                                                    ?.copyWith(
                                                      fontSize: 13,
                                                      fontWeight:
                                                          FontWeight.w400,
                                                      letterSpacing: 0,
                                                    ),
                                                overlayColor:
                                                    Colors.transparent,
                                                splashFactory:
                                                    NoSplash.splashFactory,
                                              ),
                                              child: const Text(
                                                'Create a pool',
                                              ),
                                            ),
                                          ),
                                    ),
                                  ],
                                ),
                              ),
                            for (final pool in rows)
                              PhoneSettingsTile(
                                title: pool.label,
                                subtitle: _poolSubtitle(pool),
                              ),
                          ],
                        ),
                      ],
                    );
                  },
                ),
            ],
          ),
        ),
        PhoneSettingsSection(
          title: 'Models',
          child: PhoneSettingsCard(
            children: [
              PhoneSettingsTile(
                title: 'Browse models',
                subtitle: 'See what each account offers',
                icon: Icons.search,
                onTap: () => Navigator.of(context).push<void>(
                  MaterialPageRoute(
                    builder: (_) => ModelOverridesPage(
                      bridge: widget.bridge,
                      machineId: _machineId,
                      browse: true,
                    ),
                  ),
                ),
              ),
            ],
          ),
        ),
        MachineDefaultsSection(
          key: ValueKey(_machineId),
          bridge: widget.bridge,
          machineId: _machineId!,
        ),
      ],
    ],
  );
}
