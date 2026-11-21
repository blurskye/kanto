import 'package:flutter/material.dart';

import '../color_tokens.dart';
import '../icons.dart';

/// Phone settings pickers use an outlined trigger and a sheet of choices,
/// with the current value marked in the list.
class PhoneSettingsDropdown<T extends Object> extends StatelessWidget {
  const PhoneSettingsDropdown({
    super.key,
    required this.items,
    required this.onChanged,
    this.initialValue,
    this.decoration = const InputDecoration(),
    this.title,
    this.hint,
    this.validator,
    this.searchable = false,
  });

  final List<DropdownMenuItem<T>> items;
  final ValueChanged<T?>? onChanged;
  final T? initialValue;
  final InputDecoration decoration;
  final String? title;
  final Widget? hint;
  final FormFieldValidator<T>? validator;
  final bool searchable;

  @override
  Widget build(BuildContext context) => FormField<T>(
    key: ValueKey(initialValue),
    initialValue: initialValue,
    validator: validator,
    builder: (field) {
      final colors = KantoColors.of(context);
      final selected = items.where((item) => item.value == initialValue).firstOrNull;
      final enabled = onChanged != null && items.any(
        (item) => item.enabled && item.value != null,
      );
      final label = title ?? decoration.labelText ?? '';
      return Semantics(
        button: true,
        enabled: enabled,
        label: title,
        child: InkWell(
          onTap: !enabled ? null : () async {
            final value = await showModalBottomSheet<T>(
              context: context,
              isScrollControlled: true,
              showDragHandle: true,
              useSafeArea: true,
              builder: (_) => _OptionsSheet<T>(
                title: label,
                items: items,
                value: initialValue,
                searchable: searchable,
              ),
            );
            if (value == null || !field.mounted) return;
            field.didChange(value);
            onChanged!(value);
          },
          child: InputDecorator(
            isEmpty: selected == null && hint == null,
            decoration: decoration.copyWith(
              enabled: enabled,
              isDense: true,
              border: const OutlineInputBorder(),
              errorText: field.errorText ?? decoration.errorText,
            ),
            child: Row(
              children: [
                Expanded(
                  child: DefaultTextStyle.merge(
                    style: TextStyle(
                      color: enabled && selected != null
                          ? colors.textPrimary
                          : colors.textMuted,
                      fontSize: 13,
                    ),
                    child: selected?.child ?? hint ?? const SizedBox.shrink(),
                  ),
                ),
                const SizedBox(width: 8),
                const WebIcon.chevronDown(size: 16),
              ],
            ),
          ),
        ),
      );
    },
  );
}

class _OptionsSheet<T extends Object> extends StatefulWidget {
  const _OptionsSheet({
    required this.title,
    required this.items,
    required this.value,
    required this.searchable,
  });

  final String title;
  final List<DropdownMenuItem<T>> items;
  final T? value;
  final bool searchable;

  @override
  State<_OptionsSheet<T>> createState() => _OptionsSheetState<T>();
}

class _OptionsSheetState<T extends Object> extends State<_OptionsSheet<T>> {
  final _selectedRow = GlobalKey();
  String _query = '';

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (_selectedRow.currentContext case final context?) {
        Scrollable.ensureVisible(context, alignment: .5);
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final items = widget.items.where((item) {
      final child = item.child;
      final text = child is Text ? child.data ?? child.textSpan?.toPlainText() : null;
      return _query.isEmpty || (text?.toLowerCase().contains(_query) ?? false);
    });
    final keyboard = MediaQuery.viewInsetsOf(context).bottom;
    return SafeArea(
      child: Padding(
        padding: EdgeInsets.only(bottom: keyboard),
        child: ConstrainedBox(
          constraints: BoxConstraints(
            maxHeight: ((MediaQuery.sizeOf(context).height - keyboard) * .7)
                .clamp(120.0, 520.0).toDouble(),
          ),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              ListTile(
                title: Text(widget.title),
                trailing: TextButton(
                  onPressed: () => Navigator.of(context).pop(),
                  child: const Text('Close'),
                ),
              ),
              if (widget.searchable)
                Padding(
                  padding: const EdgeInsets.fromLTRB(16, 0, 16, 8),
                  child: TextField(
                    decoration: const InputDecoration(
                      hintText: 'Search…',
                      prefixIcon: Icon(Icons.search),
                    ),
                    onChanged: (value) =>
                        setState(() => _query = value.trim().toLowerCase()),
                  ),
                ),
              Flexible(
                child: ListView(
                  shrinkWrap: true,
                  padding: const EdgeInsets.fromLTRB(8, 0, 8, 8),
                  children: [
                    if (items.isEmpty) const ListTile(title: Text('No options found.')),
                    for (final item in items)
                      ListTile(
                        key: item.value == widget.value ? _selectedRow : null,
                        enabled: item.enabled && item.value != null,
                        selected: item.value == widget.value,
                        selectedTileColor: colors.hover,
                        title: item.child,
                        trailing: item.value == widget.value
                            ? const Icon(Icons.check, size: 16)
                            : null,
                        onTap: item.enabled && item.value != null
                            ? () => Navigator.of(context).pop(item.value)
                            : null,
                      ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
