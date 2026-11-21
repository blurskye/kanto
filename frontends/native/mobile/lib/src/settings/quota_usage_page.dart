import 'package:flutter/material.dart';

import 'phone_settings_dropdown.dart';

import '../bridge.dart';
import 'focus_settings_dialog.dart' show focusSettingsBackground;
import '../color_tokens.dart';
import '../rust/api.dart' as api;
import '../icons.dart';
import 'phone_settings_detail.dart'
    show PhoneSettingsDetail, PhoneSettingsMachinePicker, SettingsRead;
import 'settings_disclosure.dart';
import 'phone_settings_shell.dart';
import 'settings_widgets.dart';
import 'usage_chart.dart';

class QuotaUsagePage extends StatefulWidget {
  const QuotaUsagePage({
    super.key,
    required this.bridge,
    required this.machineId,
  });
  final KantoBridge bridge;
  final String? machineId;

  @override
  State<QuotaUsagePage> createState() => _QuotaUsagePageState();
}

class _QuotaUsagePageState extends State<QuotaUsagePage> {
  final _ranges = SettingsRead<List<api.UsageRangeChoice>>();
  final _summary = SettingsRead<(int, api.UsageSummary)>();
  final _accountsRead = SettingsRead<List<api.UsageAccountRow>>();
  late String? _machineId = widget.machineId;
  int _days = 30;
  String _tab = 'Cost', _search = '';
  String? _providerId, _currency;
  List<api.UsageProviderTotal> _providers = [];
  int _resource = 0;

  @override
  void initState() {
    super.initState();
    _refresh();
  }

  @override
  void didUpdateWidget(QuotaUsagePage oldWidget) {
    super.didUpdateWidget(oldWidget);
    final bridgeChanged = oldWidget.bridge != widget.bridge;
    if (bridgeChanged || oldWidget.machineId != widget.machineId) {
      if (bridgeChanged) _ranges.cancel(clear: true);
      _select(widget.machineId);
    }
  }

  @override
  void dispose() {
    _ranges.cancel();
    _summary.cancel();
    _accountsRead.cancel();
    super.dispose();
  }

  void _select(String? id) {
    _resource++;
    _ranges.cancel();
    _summary.cancel(clear: true);
    _accountsRead.cancel(clear: true);
    setState(() {
      _machineId = id;
      _providerId = null;
      _search = '';
      _providers = [];
    });
    if (id != null) _refresh();
  }

  Future<void> _loadRanges() =>
      _ranges.load(widget.bridge.usageRanges, () => setState(() {}));

  Future<void> _refresh() async {
    final id = _machineId;
    if (id == null) return;
    final bridge = widget.bridge;
    await Future.wait([
      _loadRanges(),
      _loadSummary(),
      _accountsRead.load(() => bridge.usageAccounts(id), () => setState(() {})),
    ]);
  }

  Future<void> _loadSummary() {
    final id = _machineId!;
    final bridge = widget.bridge;
    final days = _days;
    final providerId = _providerId;
    final search = _search;
    return _summary.load(
      () async => (
        days,
        await bridge.usageSummary(
          machineId: id,
          days: days,
          providerId: providerId,
          search: search,
        ),
      ),
      () => setState(() {
        if (providerId == null && search.isEmpty) {
          _providers = _summary.value!.$2.providers;
        }
      }),
    );
  }

  Future<void> _filters() async {
    final resource = _resource;
    final filters = await showModalBottomSheet<(String?, String)>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      showDragHandle: true,
      backgroundColor: phoneSettingsBackground(context),
      builder: (_) => _UsageFiltersSheet(
        providers: _providers,
        providerId: _providerId,
        search: _search,
      ),
    );
    if (filters != null && mounted && resource == _resource) {
      setState(() {
        _providerId = filters.$1;
        _search = filters.$2;
      });
      _loadSummary();
    }
  }

  @override
  Widget build(BuildContext context) {
    return PhoneSettingsDetail(
      referenceStyle: true,
      title: 'Quota & usage',
      surfaceColor: focusSettingsBackground(context),
      onRefresh: _refresh,
      machinePicker: PhoneSettingsMachinePicker(
        referenceStyle: true,
        bridge: widget.bridge,
        value: _machineId,
        onChanged: _select,
      ),
      children: [
        if (_machineId == null)
          const SettingsNote('No machine is chosen.')
        else ...[
          if (_ranges.value case final ranges?)
            PhoneSettingsChoices<int>(
              fontSize: 11,
              referenceStyle: true,
              value: _days,
              options: [
                for (final range in ranges)
                  (
                    range.days,
                    range.days == 1 ? 'Past 24h' : '${range.days} days',
                  ),
              ],
              onChanged: (days) {
                setState(() => _days = days);
                _loadSummary();
              },
            ),
          const SizedBox(height: 8),
          Row(
            children: [
              Expanded(
                child: PhoneSettingsChoices<String>(
                  fontSize: 11,
                  referenceStyle: true,
                  value: _tab,
                  options: const [
                    ('Cost', 'Cost'),
                    ('Tokens', 'Tokens'),
                    ('Limits', 'Limits'),
                  ],
                  onChanged: (tab) => setState(() => _tab = tab),
                ),
              ),
              OutlinedButton(
                onPressed: _filters,
                child: Text(
                  _providerId != null || _search.isNotEmpty
                      ? 'Filters •'
                      : 'Filters',
                ),
              ),
              IconButton(
                tooltip: 'Reset filters',
                onPressed: () {
                  setState(() {
                    _providerId = null;
                    _search = '';
                  });
                  _loadSummary();
                },
                icon: const WebIcon.restore(size: 18),
              ),
            ],
          ),
          Builder(
            builder: (context) {
              if (_tab == 'Limits') {
                final accounts = _accountsRead.value;
                return accounts == null
                    ? const SizedBox.shrink()
                    : _accounts(accounts);
              }
              final data = _summary.value;
              if (data == null) return const SizedBox.shrink();
              final (days, summary) = data;
              final colors = KantoColors.of(context);
              final tokens = _tab == 'Tokens';
              final currencies = {
                for (final bucket in summary.buckets)
                  for (final cost in bucket.costs) cost.currency,
              }.toList();
              final currency = currencies.contains(_currency)
                  ? _currency
                  : currencies.firstOrNull;
              return Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  const SizedBox(height: 24),
                  Text(
                    tokens
                        ? (summary.inputTokens == null ||
                                  summary.outputTokens == null
                              ? 'Not reported'
                              : '${summary.inputTokens! + summary.outputTokens!}')
                        : (summary.costs.isEmpty
                              ? '—'
                              : summary.costs.join(', ')),
                    style: TextStyle(
                      color: colors.textPrimary,
                      fontSize: 30,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                  Text(
                    '${summary.requests} requests',
                    style: TextStyle(color: colors.textMuted, fontSize: 12),
                  ),
                  const SizedBox(height: 18),
                  for (var i = 0; i < summary.providers.length; i++)
                    _provider(summary.providers[i], i, tokens),
                  const SizedBox(height: 44),
                  Text(
                    tokens
                        ? 'Daily tokens'
                        : (days == 1 ? 'Hourly cost' : 'Daily cost'),
                    style: const TextStyle(
                      fontSize: 12,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                  if (!tokens && currencies.length > 1)
                    PhoneSettingsDropdown<String>(
                      title: 'Currency',
                      initialValue: currency,
                      items: [
                        for (final value in currencies)
                          DropdownMenuItem(value: value, child: Text(value)),
                      ],
                      onChanged: (value) => setState(() => _currency = value),
                    ),
                  UsageChart(
                    buckets: summary.buckets,
                    tokens: tokens,
                    currency: currency,
                    days: days,
                  ),
                  SettingsDisclosure(
                    indent: 0,
                    title: 'See the numbers',
                    children: [
                      for (final bucket in summary.buckets)
                        SettingsFact(
                          label:
                              DateTime.fromMillisecondsSinceEpoch(
                                    bucket.startsAt * 1000,
                                    isUtc: true,
                                  )
                                  .toIso8601String()
                                  .replaceFirst('T', ' ')
                                  .substring(0, 16),
                          value: tokens
                              ? (bucket.inputTokens == null ||
                                        bucket.outputTokens == null
                                    ? 'Not reported'
                                    : '${bucket.inputTokens! + bucket.outputTokens!}')
                              : bucket.costs
                                    .map(
                                      (cost) =>
                                          '${cost.currency} ${(cost.millionths / 1000000).toStringAsFixed(2)}',
                                    )
                                    .join(', '),
                        ),
                    ],
                  ),
                  const SizedBox(height: 22),
                  PhoneSettingsSection(
                    referenceStyle: true,
                    title: 'Totals',
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        for (final (label, value) in [
                          (
                            'Processed tokens',
                            summary.inputTokens == null ||
                                    summary.outputTokens == null
                                ? '—'
                                : '${summary.inputTokens! + summary.outputTokens!}',
                          ),
                          ('Cached input', '—'),
                          ('Uncached input', '—'),
                          ('Output', summary.outputTokens?.toString() ?? '—'),
                          ('Cache savings', '—'),
                          ('Failed', '${summary.failed}'),
                        ])
                          Padding(
                            padding: const EdgeInsets.only(bottom: 14),
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Text(
                                  label,
                                  style: TextStyle(
                                    color: colors.textMuted,
                                    fontSize: 11,
                                  ),
                                ),
                                const SizedBox(height: 3),
                                Text(
                                  value,
                                  style: const TextStyle(
                                    fontSize: 18,
                                    height: 1.4,
                                    fontWeight: FontWeight.w500,
                                  ),
                                ),
                              ],
                            ),
                          ),
                      ],
                    ),
                  ),
                  if (_accountsRead.value case final accounts?)
                    _accounts(accounts),
                  SettingsDisclosure(
                    title: 'Report details',
                    children: [
                      SettingsFact(
                        label: 'Requests',
                        value: '${summary.requests}',
                      ),
                      SettingsFact(
                        label: 'Succeeded',
                        value: '${summary.succeeded}',
                      ),
                      SettingsFact(label: 'Failed', value: '${summary.failed}'),
                      SettingsFact(
                        label: 'Input tokens',
                        value:
                            summary.inputTokens?.toString() ?? 'Not reported',
                      ),
                      SettingsFact(
                        label: 'Output tokens',
                        value:
                            summary.outputTokens?.toString() ?? 'Not reported',
                      ),
                    ],
                  ),
                ],
              );
            },
          ),
        ],
      ],
    );
  }

  Widget _provider(api.UsageProviderTotal row, int index, bool tokens) {
    final colors = KantoColors.of(context);
    const palette = [
      Color(0xFF3185EB),
      Color(0xFFF16B27),
      Color(0xFF13A47C),
      Color(0xFFA075E9),
    ];
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 6),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Padding(
            padding: const EdgeInsets.only(top: 7, right: 9),
            child: Container(
              width: 7,
              height: 7,
              decoration: BoxDecoration(
                color: palette[index % palette.length],
                shape: BoxShape.circle,
              ),
            ),
          ),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(row.label, style: const TextStyle(fontSize: 14)),
                Text(
                  '${row.requests} requests${row.tokens == null ? '' : ' · ${row.tokens} tokens'}',
                  style: TextStyle(color: colors.textMuted, fontSize: 12),
                ),
              ],
            ),
          ),
          Text(
            tokens
                ? row.tokens?.toString() ?? 'Not reported'
                : row.costs
                      .map(
                        (cost) =>
                            '${cost.currency} ${(cost.millionths / 1000000).toStringAsFixed(2)}',
                      )
                      .join(', '),
            style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w600),
          ),
        ],
      ),
    );
  }

  Widget _accounts(List<api.UsageAccountRow> accounts) => PhoneSettingsSection(
    referenceStyle: true,
    title: 'Accounts',
    child: accounts.isEmpty
        ? const SettingsNote('No accounts yet.')
        : PhoneSettingsCard(
            children: [
              for (final account in accounts)
                ListTile(
                  title: Text(
                    account.label,
                    style: const TextStyle(fontSize: 14),
                  ),
                  subtitle: Text(
                    [
                      account.providerLabel,
                      if (account.plan != null) account.plan!,
                    ].join(' · '),
                    style: const TextStyle(fontSize: 12),
                  ),
                  trailing: account.enabled
                      ? null
                      : const Text('Disabled', style: TextStyle(fontSize: 12)),
                ),
            ],
          ),
  );
}

class _UsageFiltersSheet extends StatefulWidget {
  const _UsageFiltersSheet({
    required this.providers,
    required this.providerId,
    required this.search,
  });
  final List<api.UsageProviderTotal> providers;
  final String? providerId;
  final String search;

  @override
  State<_UsageFiltersSheet> createState() => _UsageFiltersSheetState();
}

class _UsageFiltersSheetState extends State<_UsageFiltersSheet> {
  late final _query = TextEditingController(text: widget.search);
  late String? _provider = widget.providerId;

  @override
  void dispose() {
    _query.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Padding(
    padding: EdgeInsets.fromLTRB(
      12,
      0,
      12,
      16 + MediaQuery.viewInsetsOf(context).bottom,
    ),
    child: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const Text(
          'Filters',
          style: TextStyle(fontSize: 16, fontWeight: FontWeight.w600),
        ),
        const SizedBox(height: 16),
        PhoneSettingsDropdown<String>(
          initialValue: _provider ?? '',
          decoration: const InputDecoration(
            labelText: 'Provider',
            border: OutlineInputBorder(),
          ),
          items: [
            const DropdownMenuItem(value: '', child: Text('All providers')),
            for (final row in widget.providers)
              DropdownMenuItem(value: row.id, child: Text(row.label)),
          ],
          onChanged: (value) =>
              setState(() => _provider = value == '' ? null : value),
        ),
        const SizedBox(height: 16),
        TextField(
          controller: _query,
          decoration: const InputDecoration(
            labelText: 'Search usage',
            border: OutlineInputBorder(),
          ),
        ),
        const SizedBox(height: 16),
        Row(
          mainAxisAlignment: MainAxisAlignment.end,
          children: [
            TextButton(
              onPressed: () => Navigator.of(context).pop(),
              child: const Text('Cancel'),
            ),
            FilledButton(
              onPressed: () =>
                  Navigator.of(context).pop((_provider, _query.text.trim())),
              child: const Text('Apply'),
            ),
          ],
        ),
      ],
    ),
  );
}
