import 'dart:convert';

import 'package:flutter/material.dart';

import 'phone_settings_dropdown.dart';

import '../bridge.dart';
import '../phone_motion.dart';
import 'settings_icon.dart';
import 'focus_settings_dialog.dart';
import '../rust/api.dart' as api;
import 'phone_settings_detail.dart';
import 'phone_preferences.dart';
import 'settings_form_dialog.dart';
import 'settings_widgets.dart';

class NetworkProxiesPage extends StatefulWidget {
  const NetworkProxiesPage({
    super.key,
    required this.bridge,
    required this.machineId,
  });

  final KantoBridge bridge;
  final String? machineId;

  @override
  State<NetworkProxiesPage> createState() => _NetworkProxiesPageState();
}

class _NetworkProxiesPageState extends State<NetworkProxiesPage> {
  late String? _machineId = widget.machineId;
  Map<String, dynamic>? _saved;
  Map<String, dynamic>? _draft;
  List<dynamic> _targets = [];
  final _settingsRead = SettingsRead<Map<String, dynamic>>();
  final _targetsRead = SettingsRead<List<dynamic>>();
  final _secretRead = SettingsRead<List<api.SecretRow>?>();
  final _feedback = PhoneSettingsFeedback();
  final _targetLabels = <String, String>{};
  bool _busy = false;
  bool _openingProxy = false;

  Map<String, dynamic> get _configuration => _draft!;
  List<dynamic> get _proxies => _configuration['proxies'] as List<dynamic>;
  List<dynamic> get _routes => _configuration['overrides'] as List<dynamic>;
  bool get _dirty =>
      _saved != null &&
      jsonEncode(_draft) != jsonEncode(_saved!['configuration']);

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void didUpdateWidget(NetworkProxiesPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.machineId != widget.machineId ||
        oldWidget.bridge != widget.bridge) {
      _reset(widget.machineId);
    }
  }

  @override
  void dispose() {
    _cancelReads();
    _feedback.clear();
    super.dispose();
  }

  void _cancelReads() {
    _settingsRead.cancel(clear: true);
    _targetsRead.cancel(clear: true);
    _secretRead.cancel(clear: true);
  }

  void _reset(String? machineId) {
    _cancelReads();
    _feedback.clear();
    _machineId = machineId;
    _saved = null;
    _draft = null;
    _targets = [];
    _targetLabels.clear();
    _busy = false;
    _openingProxy = false;
    _load();
  }

  String _targetKey(dynamic target) => jsonEncode(target['scope']);

  Future<void> _load() async {
    final id = _machineId;
    final bridge = widget.bridge;
    if (id == null) return;
    await Future.wait([
      if (!_busy && !_dirty && !_openingProxy)
        _settingsRead.load(
          () async =>
              jsonDecode(await bridge.networkSettings(id))
                  as Map<String, dynamic>,
          () {
            if (_busy || _dirty || _openingProxy) return;
            setState(() => _applySaved(_settingsRead.value!));
          },
        ),
      _targetsRead.load(
        () async =>
            jsonDecode(await bridge.networkTargets(id)) as List<dynamic>,
        () => setState(() {
          _targets = _targetsRead.value!;
          for (final target in _targets) {
            _targetLabels[_targetKey(target)] = target['label'] as String;
          }
        }),
      ),
    ]);
  }

  void _applySaved(Map<String, dynamic> saved) {
    _saved = saved;
    _draft =
        jsonDecode(jsonEncode(saved['configuration'])) as Map<String, dynamic>;
  }

  Future<void> _reload() {
    _feedback.clear();
    return _load();
  }

  void _edit(VoidCallback change) {
    _feedback.clear();
    setState(change);
  }

  Future<void> _save() async {
    if (_busy || !_dirty || _openingProxy) return;
    final machineId = _machineId!;
    final bridge = widget.bridge;
    final finish = _feedback.begin(context);
    _settingsRead.cancel();
    setState(() => _busy = true);
    bool current() =>
        mounted && machineId == _machineId && bridge == widget.bridge;
    try {
      final saved =
          jsonDecode(
                await bridge.saveNetworkSettings(
                  machineId,
                  jsonEncode({
                    'expected_revision': _saved!['revision'],
                    'configuration': _configuration,
                  }),
                ),
              )
              as Map<String, dynamic>;
      if (current()) setState(() => _applySaved(saved));
    } catch (_) {
      if (current()) {
        final saved = _saved!['configuration'] as Map<String, dynamic>;
        final routesChanged = ['default_egress', 'overrides'].any(
          (key) => jsonEncode(_configuration[key]) != jsonEncode(saved[key]),
        );
        finish(
          routesChanged
              ? "Couldn't save the network settings. Try again."
              : "Couldn't save the proxy. Try again.",
        );
      }
    } finally {
      if (current()) setState(() => _busy = false);
    }
  }

  String _bindingValue(dynamic binding) => binding['kind'] == 'proxy'
      ? 'proxy:${binding['proxy_id']}'
      : binding['kind'] as String;

  Map<String, dynamic> _binding(String value) => value.startsWith('proxy:')
      ? {'kind': 'proxy', 'proxy_id': value.substring(6)}
      : {'kind': value};

  Widget _routeSelect(
    dynamic binding,
    ValueChanged<String> change,
    String label,
  ) {
    final value = _bindingValue(binding);
    return PhoneSettingsDropdown<String>(
      key: ValueKey('$label:$value:${_proxies.length}'),
      initialValue: value,
      title: label,
      decoration: InputDecoration(
        semanticCounterText: label,
        constraints: const BoxConstraints.tightFor(height: 44),
        contentPadding: const EdgeInsets.symmetric(
          horizontal: 14,
          vertical: 12,
        ),
      ),
      items: [
        const DropdownMenuItem(value: 'inherit', child: Text('System default')),
        const DropdownMenuItem(value: 'direct', child: Text('Direct')),
        for (final proxy in _proxies)
          DropdownMenuItem(
            value: 'proxy:${proxy['id']}',
            child: Text(proxy['label'] as String),
          ),
      ],
      onChanged: _busy
          ? null
          : (value) {
              if (value != null) change(value);
            },
    );
  }

  void _proxy([int? index]) {
    if (_openingProxy) return;
    final id = _machineId!;
    final bridge = widget.bridge;
    final finish = _feedback.begin(context);
    setState(() => _openingProxy = true);
    final proxy = index == null
        ? <String, dynamic>{
            'id': 'proxy-${DateTime.now().microsecondsSinceEpoch}',
            'label': '',
            'url': '',
            'username': null,
            'password': null,
            'bypass_hosts': <dynamic>[],
          }
        : Map<String, dynamic>.from(_proxies[index] as Map);
    var attempts = 0;
    _secretRead.load(
      () async {
        try {
          return await bridge.secretsList(id);
        } catch (_) {
          if (++attempts < 3) rethrow;
          return null;
        }
      },
      () async {
        final secrets = _secretRead.value;
        if (secrets == null) {
          setState(() => _openingProxy = false);
          finish("Couldn't open the proxy. Try again.");
          return;
        }
        try {
          await _editProxy(index, proxy, secrets);
        } finally {
          if (mounted && id == _machineId && bridge == widget.bridge) {
            setState(() => _openingProxy = false);
          }
        }
      },
    );
  }

  Future<void> _editProxy(
    int? index,
    Map<String, dynamic> proxy,
    List<api.SecretRow> secrets,
  ) async {
    final id = _machineId;
    final bridge = widget.bridge;
    bool currentProxy() =>
        mounted && id == _machineId && bridge == widget.bridge;
    final name = TextEditingController(text: proxy['label'] as String);
    final address = TextEditingController(text: proxy['url'] as String);
    final username = TextEditingController(
      text: proxy['username'] as String? ?? '',
    );
    final bypass = TextEditingController(
      text: (proxy['bypass_hosts'] as List<dynamic>).join('\n'),
    );
    var password = proxy['password'] as Map<String, dynamic>?;
    final eligible = secrets.where((secret) {
      final definition = jsonDecode(secret.definition) as Map<String, dynamic>;
      return secret.state == 'Configured' &&
          definition['project_id'] == null &&
          (definition['consumers'] as List<dynamic>).any(
            (consumer) =>
                consumer['kind'] == 'proxy_password' &&
                consumer['id'] == proxy['id'] &&
                consumer['slot'] == 'password',
          );
    }).toList();
    var current = password == null
        ? ''
        : '${password['id']}:${password['revision']}';
    final inUse =
        _bindingValue(_configuration['default_egress']) ==
            'proxy:${proxy['id']}' ||
        _routes.any(
          (route) => _bindingValue(route['binding']) == 'proxy:${proxy['id']}',
        );
    await showPhoneSheet<bool>(
      context: context,
      builder: (_) => StatefulBuilder(
        builder: (context, update) => SettingsFormDialog(
          title: index == null ? 'New proxy' : name.text,
          controllers: [name, address, username, bypass],
          saveLabel: 'Done',
          onRemove: index == null || inUse
              ? null
              : () async {
                  if (currentProxy()) _edit(() => _proxies.removeAt(index));
                },
          fields: [
            TextFormField(
              controller: name,
              autofocus: true,
              decoration: const InputDecoration(labelText: 'Name'),
              validator: (value) => value == null || value.trim().isEmpty
                  ? 'Enter a name.'
                  : null,
            ),
            TextFormField(
              controller: address,
              decoration: const InputDecoration(
                labelText: 'Address',
                hintText: 'https://proxy.example.com:8080',
              ),
              validator: (value) {
                final uri = Uri.tryParse(value ?? '');
                return uri == null ||
                        !['http', 'https'].contains(uri.scheme) ||
                        uri.host.isEmpty ||
                        uri.userInfo.isNotEmpty ||
                        uri.hasQuery ||
                        uri.hasFragment
                    ? 'Enter an HTTP(S) address without credentials.'
                    : null;
              },
            ),
            TextFormField(
              controller: username,
              decoration: const InputDecoration(
                labelText: 'Username',
                hintText: 'Optional',
              ),
            ),
            PhoneSettingsDropdown<String>(
              key: ValueKey(current),
              initialValue: current,
              decoration: const InputDecoration(
                labelText: 'Password from Secrets',
              ),
              validator: (value) {
                final hasPassword = value?.isNotEmpty ?? false;
                if (username.text.isNotEmpty && !hasPassword) {
                  return 'Add the password too.';
                }
                if (username.text.isEmpty && hasPassword) {
                  return 'Add the username too.';
                }
                return null;
              },
              items: [
                const DropdownMenuItem(value: '', child: Text('None')),
                if (current.isNotEmpty &&
                    !eligible.any(
                      (secret) => '${secret.id}:${secret.revision}' == current,
                    ))
                  DropdownMenuItem(
                    value: current,
                    enabled: false,
                    child: const Text(
                      'Saved secret not listed (check Secrets)',
                    ),
                  ),
                for (final secret in eligible)
                  DropdownMenuItem(
                    value: '${secret.id}:${secret.revision}',
                    child: Text(secret.name),
                  ),
              ],
              onChanged: (value) {
                final parts = value!.split(':');
                password = value.isEmpty
                    ? null
                    : {
                        'id': parts.take(parts.length - 1).join(':'),
                        'revision': int.parse(parts.last),
                      };
              },
            ),
            Align(
              alignment: Alignment.centerLeft,
              child: OutlinedButton.icon(
                onPressed: () async {
                  final secret = await _passwordSecret(proxy['id'] as String);
                  if (secret == null || !context.mounted) return;
                  update(() {
                    eligible.add(secret);
                    current = '${secret.id}:${secret.revision}';
                    password = {'id': secret.id, 'revision': secret.revision};
                  });
                },
                icon: const Icon(Icons.add, size: 16),
                label: const Text('New secret'),
              ),
            ),
            TextFormField(
              controller: bypass,
              minLines: 3,
              maxLines: 6,
              decoration: const InputDecoration(
                labelText: 'Skip the proxy for (one host per line)',
              ),
            ),
          ],
          onSave: () async {
            if (!currentProxy()) return;
            _edit(() {
              final next = {
                ...proxy,
                'label': name.text.trim(),
                'url': address.text.trim(),
                'username': username.text.isEmpty ? null : username.text,
                'password': password,
                'bypass_hosts': bypass.text
                    .split('\n')
                    .map((host) => host.trim())
                    .where((host) => host.isNotEmpty)
                    .toList(),
              };
              if (index == null) {
                _proxies.add(next);
              } else {
                _proxies[index] = next;
              }
            });
          },
        ),
      ),
    );
  }

  Future<api.SecretRow?> _passwordSecret(String proxyId) async {
    final name = TextEditingController();
    final value = TextEditingController();
    final id = 'secret-${DateTime.now().microsecondsSinceEpoch}';
    api.SecretRow? created;
    await showPhoneSheet<bool>(
      context: context,
      builder: (_) => SettingsFormDialog(
        title: 'New secret',
        controllers: [name, value],
        fields: [
          TextFormField(
            controller: name,
            autofocus: true,
            decoration: const InputDecoration(labelText: 'Name'),
            validator: (text) => text == null || text.trim().isEmpty
                ? 'Add a name and a value.'
                : null,
          ),
          TextFormField(
            controller: value,
            obscureText: true,
            autocorrect: false,
            enableSuggestions: false,
            decoration: const InputDecoration(labelText: 'Value'),
            validator: (text) =>
                text == null || text.isEmpty ? 'Add a name and a value.' : null,
          ),
        ],
        onSave: () async {
          await widget.bridge.saveSecret(
            _machineId!,
            jsonEncode({
              'id': id,
              'expected_revision': null,
              'definition': {
                'name': name.text.trim(),
                'project_id': null,
                'expires_at': null,
                'consumers': [
                  {'kind': 'proxy_password', 'id': proxyId, 'slot': 'password'},
                ],
              },
              'replacement': value.text,
            }),
          );
          // saveSecret returns only after the client validates the exact create
          // acknowledgement, including revision 1 and the submitted definition.
          created = api.SecretRow(
            id: id,
            revision: 1,
            name: name.text.trim(),
            state: 'Configured',
            definition: jsonEncode({
              'name': name.text.trim(),
              'project_id': null,
              'expires_at': null,
              'consumers': [
                {'kind': 'proxy_password', 'id': proxyId, 'slot': 'password'},
              ],
            }),
          );
        },
      ),
    );
    return created;
  }

  Future<void> _addRoute() async {
    _feedback.clear();
    final available = _targets
        .where(
          (target) => !_routes.any(
            (route) =>
                jsonEncode(route['scope']) == jsonEncode(target['scope']),
          ),
        )
        .toList();
    await showPhoneSheet<void>(
      context: context,
      builder: (context) => SettingsFormDialog(
        title: 'Add route',
        controllers: const [],
        fields: [
          PhoneSettingsCard(
            children: [
              for (final target in available)
                PhoneSettingsTile(
                  title: target['label'] as String,
                  onTap: target['unavailable'] != null
                      ? null
                      : () {
                          setState(
                            () => _routes.add({
                              'scope': target['scope'],
                              'binding': {'kind': 'inherit'},
                            }),
                          );
                          Navigator.of(context).pop();
                        },
                ),
            ],
          ),
        ],
      ),
    );
  }

  Future<void> _support() {
    _feedback.clear();
    var checking = false;
    return showPhoneSheet<void>(
      context: context,
      builder: (_) => StatefulBuilder(
        builder: (context, update) => SettingsFormDialog(
          title: 'Connection support',
          controllers: const [],
          fields: [
            const Text(
              "Applies to new connections. SOCKS and custom certificates aren't supported. If the proxy fails, the request fails.",
            ),
            OutlinedButton(
              onPressed: _busy || _dirty || checking ? null : _reload,
              child: const Text('Reload saved settings'),
            ),
            OutlinedButton(
              onPressed: _busy || _dirty || checking
                  ? null
                  : () async {
                      final id = _machineId;
                      final revision = _saved?['revision'] as int?;
                      if (id == null || revision == null) return;
                      final bridge = widget.bridge;
                      final finish = _feedback.begin(context, aboveSheet: true);
                      update(() => checking = true);
                      var valid = false;
                      try {
                        final value =
                            jsonDecode(
                                  await bridge.checkNetworkSettings(
                                    id,
                                    revision,
                                  ),
                                )
                                as Map<String, dynamic>;
                        valid = value['valid'] == true;
                      } catch (_) {
                        // A check has no effect to replay.
                      }
                      if (!context.mounted) return;
                      update(() => checking = false);
                      if (!valid &&
                          id == _machineId &&
                          bridge == widget.bridge &&
                          revision == _saved?['revision']) {
                        finish("Couldn't check. Try again.");
                      }
                    },
              child: const Text('Check settings'),
            ),
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) => PhoneSettingsDetail(
    title: 'Network & proxies',
    referenceStyle: true,
    surfaceColor: focusSettingsBackground(context),
    onRefresh: _reload,
    machinePicker: PhoneSettingsMachinePicker(
      bridge: widget.bridge,
      referenceStyle: true,
      fontSize: 13,
      value: _machineId,
      onChanged: _busy || _dirty
          ? null
          : (value) => setState(() => _reset(value)),
    ),
    children: [
      if (_machineId == null)
        const SettingsNote('No machine is chosen.')
      else if (_draft == null)
        const Center(child: CircularProgressIndicator(strokeWidth: 2)),
      if (_draft != null) ...[
        PhoneSettingsCard(
          children: [
            Column(
              children: [
                const PhoneSettingsTile(
                  title: 'Default route',
                  referenceStyle: true,
                  padding: EdgeInsets.symmetric(horizontal: 11, vertical: 3),
                  iconWidget: SettingsIcon('Network & proxies'),
                ),
                Padding(
                  padding: const EdgeInsets.fromLTRB(12, 0, 12, 10),
                  child: _routeSelect(
                    _configuration['default_egress'],
                    (value) => _edit(
                      () => _configuration['default_egress'] = _binding(value),
                    ),
                    'Default route',
                  ),
                ),
              ],
            ),
          ],
        ),
        const SizedBox(height: 14),
        PhoneSettingsSection(
          title: 'Proxies',
          bottomSpacing: 20,
          action: OutlinedButton(
            onPressed: _busy || _openingProxy || _proxies.length >= 32
                ? null
                : () => _proxy(),
            child: const Row(
              mainAxisSize: MainAxisSize.min,
              children: [Text('+ '), Text('Add proxy')],
            ),
          ),
          child: PhoneSettingsCard(
            children: [
              if (_proxies.isEmpty) const PhoneSettingsEmpty('No proxies'),
              for (final entry in _proxies.indexed)
                PhoneSettingsTile(
                  title: entry.$2['label'] as String,
                  subtitle: entry.$2['url'] as String,
                  icon: Icons.shield_outlined,
                  onTap: _busy || _openingProxy ? null : () => _proxy(entry.$1),
                ),
            ],
          ),
        ),
        PhoneSettingsSection(
          title: 'Per-service routes',
          action: OutlinedButton(
            onPressed:
                _busy ||
                    _openingProxy ||
                    !_targets.any(
                      (target) =>
                          target['unavailable'] == null &&
                          !_routes.any(
                            (route) =>
                                jsonEncode(route['scope']) ==
                                jsonEncode(target['scope']),
                          ),
                    )
                ? null
                : _addRoute,
            child: const Row(
              mainAxisSize: MainAxisSize.min,
              children: [Text('+ '), Text('Add route')],
            ),
          ),
          child: PhoneSettingsCard(
            children: [
              if (_routes.isEmpty)
                const PhoneSettingsEmpty('Everything uses the default route'),
              for (final entry in _routes.indexed)
                Padding(
                  padding: const EdgeInsets.all(12),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      if (_targetLabels[_targetKey(entry.$2)]
                          case final label?) ...[
                        Text(label),
                        const SizedBox(height: 8),
                      ],
                      Row(
                        children: [
                          Expanded(
                            child: _routeSelect(
                              entry.$2['binding'],
                              (value) => _edit(
                                () => entry.$2['binding'] = _binding(value),
                              ),
                              'Route ${entry.$1}',
                            ),
                          ),
                          IconButton(
                            tooltip: 'Remove route',
                            onPressed: _busy
                                ? null
                                : () => _edit(() => _routes.removeAt(entry.$1)),
                            icon: const Icon(Icons.delete_outline, size: 18),
                          ),
                        ],
                      ),
                    ],
                  ),
                ),
            ],
          ),
        ),
      ],
      if (_draft != null)
        OutlinedButton(
          onPressed: _openingProxy ? null : _support,
          child: const Text('More settings'),
        ),
      if (_dirty)
        Wrap(
          alignment: WrapAlignment.end,
          spacing: 8,
          children: [
            OutlinedButton(
              onPressed: _busy || _openingProxy
                  ? null
                  : () async {
                      _edit(() => _applySaved(_saved!));
                      await _load();
                    },
              child: const Text('Discard'),
            ),
            FilledButton(
              onPressed: _busy || _openingProxy ? null : _save,
              child: Text(_busy ? 'Saving…' : 'Save'),
            ),
          ],
        ),
    ],
  );
}
