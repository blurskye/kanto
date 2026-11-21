import 'dart:convert';

import 'package:flutter/material.dart';

import '../color_tokens.dart';
import '../phone_motion.dart';

const _agentHues = [
  Color(0xff6aa5ff), Color(0xff5fd0a4), Color(0xffe0a458), Color(0xffb994f7),
  Color(0xffd98ad6), Color(0xff58c4dc), Color(0xffc7c76a),
];

int agentHueIndex(String name) {
  var hash = 7;
  for (final rune in name.runes) {
    final unit = rune <= 0xffff ? rune : 0xd800 + ((rune - 0x10000) >> 10);
    hash = (hash * 31 + unit).toSigned(32);
  }
  return hash % _agentHues.length;
}

String agentInitial(String name) {
  final trimmed = name.trim();
  if (trimmed.isEmpty) return '?';
  return String.fromCharCode(
    String.fromCharCode(trimmed.runes.first).toUpperCase().runes.first,
  );
}

class AgentFace extends StatelessWidget {
  const AgentFace({
    super.key,
    required this.name,
    this.picture = '',
    this.size = 18,
    this.done = false,
  });

  final String name;
  final String picture;
  final double size;
  final bool done;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final hue = _agentHues[agentHueIndex(name)];
    final image = _agentImage(picture);
    final face = Container(
      width: size,
      height: size,
      alignment: Alignment.center,
      clipBehavior: Clip.antiAlias,
      decoration: BoxDecoration(
        color: Color.lerp(colors.chatCanvas, hue, .17),
        border: Border.all(color: hue.withValues(alpha: .24)),
        borderRadius: BorderRadius.circular(size * .3),
        image: image == null ? null : DecorationImage(image: image, fit: BoxFit.cover),
      ),
      child: image == null
          ? Text(
              agentInitial(name),
              style: TextStyle(
                color: Color.lerp(colors.textPrimary, hue, .7),
                fontWeight: FontWeight.w600,
                fontSize: size * .5,
                height: 1,
              ),
            )
          : null,
    );
    return ExcludeSemantics(
      child: AnimatedOpacity(
        duration: phoneMotionDuration(context, 150),
        opacity: done ? .45 : 1,
        child: done
            ? ColorFiltered(
                colorFilter: const ColorFilter.mode(Colors.grey, BlendMode.saturation),
                child: face,
              )
            : face,
      ),
    );
  }
}

ImageProvider? _agentImage(String icon) {
  if (icon.startsWith('data:image/png;base64,') ||
      icon.startsWith('data:image/jpeg;base64,')) {
    try {
      return MemoryImage(base64Decode(icon.split(',').last));
    } on FormatException {
      // A missing picture leaves the monogram.
    }
  }
  return null;
}

class AgentAvatar extends StatelessWidget {
  const AgentAvatar({
    super.key,
    required this.name,
    required this.icon,
    this.radius = 14,
  });

  final String name;
  final String icon;
  final double radius;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final image = _agentImage(icon);
    return CircleAvatar(
      radius: radius,
      backgroundColor: colors.raised,
      backgroundImage: image,
      child: image != null
          ? null
          : Text(
              name.isEmpty
                  ? ''
                  : String.fromCharCode(name.runes.first).toUpperCase(),
              style: TextStyle(
                color: colors.textSecondary,
                fontSize: radius < 20 ? 12 : 20,
              ),
            ),
    );
  }
}
