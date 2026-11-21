import 'package:flutter/material.dart';

/// Small lexical highlighting for editable source; IME ranges stay owned by Flutter.
class CodeController extends TextEditingController {
  CodeController({required String text, required this.path})
    : super(text: text);
  final String path;
  static final _tokens = RegExp(
    r'''("""[\s\S]*?"""|\x27\x27\x27[\s\S]*?\x27\x27\x27|"(?:\\.|[^"\\])*"|\x27(?:\\.|[^\x27\\])*\x27|`(?:\\.|[^`\\])*`|//[^\n]*|/\*[\s\S]*?\*/|\#[^\n]*|@[\w.]+|\b\d+(?:\.\d+)?\b|\b[A-Za-z_]\w*\b|[()\[\]{}])''',
    multiLine: true,
  );
  static const _keywords = {
    'as',
    'async',
    'await',
    'break',
    'case',
    'catch',
    'class',
    'const',
    'continue',
    'def',
    'default',
    'else',
    'enum',
    'except',
    'export',
    'extends',
    'false',
    'False',
    'final',
    'finally',
    'fn',
    'for',
    'from',
    'if',
    'impl',
    'import',
    'in',
    'interface',
    'is',
    'let',
    'match',
    'mod',
    'new',
    'None',
    'null',
    'of',
    'pass',
    'private',
    'pub',
    'public',
    'raise',
    'return',
    'self',
    'static',
    'struct',
    'super',
    'switch',
    'this',
    'throw',
    'trait',
    'true',
    'True',
    'try',
    'type',
    'use',
    'var',
    'void',
    'while',
    'with',
    'yield',
  };

  @override
  TextSpan buildTextSpan({
    required BuildContext context,
    TextStyle? style,
    required bool withComposing,
  }) {
    if (withComposing &&
        value.isComposingRangeValid &&
        !value.composing.isCollapsed) {
      return super.buildTextSpan(
        context: context,
        style: style,
        withComposing: withComposing,
      );
    }
    final extension = path.split('.').last.toLowerCase();
    if (!{
      'py',
      'rs',
      'dart',
      'js',
      'ts',
      'jsx',
      'tsx',
      'json',
      'css',
      'yaml',
      'yml',
      'sh',
    }.contains(extension)) {
      return TextSpan(text: text, style: style);
    }
    final dark = Theme.of(context).brightness == Brightness.dark;
    final purple = dark ? const Color(0xffc5a5d5) : const Color(0xff795da3);
    final orange = dark ? const Color(0xffce9178) : const Color(0xffa31515);
    final green = dark ? const Color(0xff6a9955) : const Color(0xff008000);
    final blue = dark ? const Color(0xff569cd6) : const Color(0xff0000ff);
    final number = dark ? const Color(0xffd7ba7d) : const Color(0xff098658);
    final function = dark ? const Color(0xffdcdcaa) : const Color(0xff795e26);
    final bracket = dark ? const Color(0xffffff00) : const Color(0xff0431fa);
    final spans = <TextSpan>[];
    var end = 0;
    for (final match in _tokens.allMatches(text)) {
      if (match.start > end) {
        spans.add(TextSpan(text: text.substring(end, match.start)));
      }
      final token = match[0]!;
      Color? color;
      if (token.startsWith('#') &&
              {'py', 'sh', 'yaml', 'yml'}.contains(extension) ||
          token.startsWith('//') ||
          token.startsWith('/*')) {
        color = green;
      } else if (token.startsWith('"') ||
          token.startsWith("'") ||
          token.startsWith('`')) {
        color = orange;
      } else if (token.startsWith('@')) {
        color = blue;
      } else if (RegExp(r'^\d').hasMatch(token)) {
        color = number;
      } else if (_keywords.contains(token)) {
        color = purple;
      } else if (RegExp(r'^[()\[\]{}]$').hasMatch(token)) {
        color = bracket;
      } else if (RegExp(r'^\s*\(').hasMatch(text.substring(match.end))) {
        color = function;
      }
      spans.add(
        TextSpan(
          text: token,
          style: color == null ? null : TextStyle(color: color),
        ),
      );
      end = match.end;
    }
    if (end < text.length) spans.add(TextSpan(text: text.substring(end)));
    return TextSpan(style: style, children: spans);
  }
}
