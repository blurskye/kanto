import 'dart:convert';

import '../rust/api.dart' as api;

Map<String, Object?> accountModelTarget(api.ModelSettingsTarget target) => {
  'provider_id': target.providerId,
  'account_id': target.accountId,
  'catalog_revision': target.catalogRevision,
};

class AccountModelSettings {
  AccountModelSettings.decode(String json) : this._(jsonDecode(json) as Map<String, dynamic>);

  AccountModelSettings._(Map<String, dynamic> json)
      : revision = json['revision'] as int,
        settings = (json['settings'] as Map<String, dynamic>).cast<String, Object?>();

  final int revision;
  final Map<String, Object?> settings;

  api.ModelSettingsValues get values => modelSettingValues(settings);

  String save(
    api.ModelSettingsTarget target, api.ModelSettingsValues next, {bool reset = false,}
  ) => jsonEncode({
    'target': accountModelTarget(target),
    'expected_revision': revision,
    'settings': reset
        ? updateAccountModelSettings({}, modelSettingValues({}), next)
        : updateAccountModelSettings(settings, values, next),
  });
}

api.ModelSettingsValues modelSettingValues(Map<String, dynamic> settings) {
  String text(String key) => settings[key]?.toString() ?? '';
  final format = settings['format'] as Map<String, dynamic>?;
  final kind = format?['kind'];
  return api.ModelSettingsValues(
    maxOutputTokens: text('max_output_tokens'),
    temperature: text('temperature'),
    topP: text('top_p'),
    presencePenalty: text('presence_penalty'),
    frequencyPenalty: text('frequency_penalty'),
    stops: (settings['stop'] as List<dynamic>?)?.join('\n') ?? '',
    verbosity: settings['verbosity'] as String?,
    format: switch (kind) {
      'json_schema' => 'schema',
      'json' => 'json',
      'text' => 'text',
      _ => 'default',
    },
    schemaName: format?['name'] as String? ?? '',
    schema: kind == 'json_schema' ? const JsonEncoder.withIndent('  ').convert(format!['schema']) : '',
  );
}

/// An untouched value (including false, zero or an explicit empty list) remains
/// exactly as loaded, even when the selected model cannot show that control.
Map<String, Object?> updateAccountModelSettings(
  Map<String, Object?> saved, api.ModelSettingsValues prior, api.ModelSettingsValues next,
) {
  final result = Map<String, Object?>.of(saved);
  void replace(String key, Object? value) {
    if (value == null) {
      result.remove(key);
    } else {
      result[key] = value;
    }
  }

  for (final (key, before, after) in [
    ('max_output_tokens', prior.maxOutputTokens, next.maxOutputTokens),
    ('temperature', prior.temperature, next.temperature),
    ('top_p', prior.topP, next.topP),
    ('presence_penalty', prior.presencePenalty, next.presencePenalty),
    ('frequency_penalty', prior.frequencyPenalty, next.frequencyPenalty),
  ]) {
    if (before == after) continue;
    final text = after.trim();
    if (text.isEmpty) {
      result.remove(key);
    } else {
      final value = key == 'max_output_tokens' ? int.parse(text) : double.parse(text);
      if (!value.isFinite) throw const FormatException('Invalid number');
      result[key] = value;
    }
  }
  if (prior.stops != next.stops) {
    replace('stop', next.stops.isEmpty ? null : next.stops.split('\n'));
  }
  if (prior.verbosity != next.verbosity) replace('verbosity', next.verbosity);
  if (prior.format != next.format ||
      (next.format == 'schema' &&
          (prior.schemaName != next.schemaName || prior.schema != next.schema))) {
    replace('format', switch (next.format) {
      'default' => null,
      'schema' => {'kind': 'json_schema', 'name': next.schemaName, 'schema': jsonDecode(next.schema)},
      _ => {'kind': next.format},
    });
  }
  return result;
}
