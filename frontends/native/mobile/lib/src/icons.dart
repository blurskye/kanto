import 'package:flutter/widgets.dart';
import 'package:flutter_svg/flutter_svg.dart';

/// The web app's icons, drawn from the same path data with the same viewBox,
/// stroke width and caps (`components/shared/icons.rs`, the attachment sheet and
/// the transcript icons), so each glyph matches the web.
class WebIcon extends StatelessWidget {
  const WebIcon.menu({super.key, this.size = 24})
    : _body = '<path d="M5 7h14"/><path d="M5 12h14"/><path d="M5 17h14"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.newChat({super.key, this.size = 20})
    : _body =
          '<path d="M11 4H4a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7"/>'
          '<path d="M18.5 2.5a2.121 2.121 0 0 1 3 3L12 15l-4 1 1-4 9.5-9.5z"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.panel({super.key, this.size = 16})
    : _body =
          '<rect x="3" y="3" width="18" height="18" rx="2" ry="2"/>'
          '<line x1="9" y1="3" x2="9" y2="21"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.sidebarRight({super.key, this.size = 13})
    : _body =
          '<rect x="3" y="3" width="18" height="18" rx="2"/><path d="M15 3v18"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.phoneBrowser({super.key, this.size = 14})
    : _body =
          '<path d="M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0ZM3 12h18M12 3c5 5 5 13 0 18-5-5-5-13 0-18Z"/>',
      _filled = false,
      _stroke = 1.5;

  const WebIcon.phoneTerminal({super.key, this.size = 14})
    : _body = '<path d="m4 5 6 7-6 7m9 0h7"/>',
      _filled = false,
      _stroke = 1.5;

  const WebIcon.phoneEditor({super.key, this.size = 14})
    : _body = '<path d="m8 5-7 7 7 7m8-14 7 7-7 7"/>',
      _filled = false,
      _stroke = 1.5;

  const WebIcon.phoneSubagents({super.key, this.size = 14})
    : _body =
          '<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2m20 0v-2a4 4 0 0 0-3-3.87M9 3a4 4 0 1 0 0 8 4 4 0 0 0 0-8m7 .13a4 4 0 0 1 0 7.75"/>',
      _filled = false,
      _stroke = 1.5;

  const WebIcon.pencil({super.key, this.size = 17})
    : _body =
          '<path d="m16 3 5 5M3 21l5-1L21 7a2.1 2.1 0 0 0-5-5L3 15l-1 6Z"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.calendar({super.key, this.size = 17})
    : _body =
          '<rect x="3" y="5" width="18" height="16" rx="2"/><path d="M16 3v4M8 3v4M3 11h18"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.chevronDown({super.key, this.size = 12})
    : _body = '<path d="m6 9 6 6 6-6"/>',
      _filled = false,
      _stroke = 1.5;

  const WebIcon.security({super.key, this.size = 12})
    : _body =
          '<path d="m12 3 8 4v5c0 5-8 9-8 9s-8-4-8-9V7l8-4Z"/><path d="M12 8v5m0 3h.01"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.browser({super.key, this.size = 18})
    : _body =
          '<circle cx="12" cy="12" r="10"/><path d="M2 12h20"/><path d="M12 2a17 17 0 0 1 0 20 17 17 0 0 1 0-20"/>',
      _filled = false,
      _stroke = 1.65;

  const WebIcon.code({super.key, this.size = 18})
    : _body = '<path d="m16 18 6-6-6-6M8 6l-6 6 6 6"/>',
      _filled = false,
      _stroke = 1.65;

  const WebIcon.subagents({super.key, this.size = 18})
    : _body =
          '<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2M22 21v-2a4 4 0 0 0-3-3.87M16 3.13a4 4 0 0 1 0 7.75"/><circle cx="9" cy="7" r="4"/>',
      _filled = false,
      _stroke = 1.65;

  const WebIcon.plus({super.key, this.size = 20})
    : _body = '<path d="M12 5V19M5 12H19"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.loaderArc({super.key, this.size = 13})
    : _body = '<path d="M12 2a10 10 0 1 1-10 10"/>',
      _stroke = 2,
      _filled = false;

  const WebIcon.paperPlane({super.key, this.size = 20})
    : _body = '<path d="m22 2-7 20-4-9-9-4 20-7zM22 2 11 13"/>',
      _stroke = 1.7,
      _filled = false;

  const WebIcon.restore({super.key, this.size = 20})
    : _body = '<path d="M3 3v6h6M3 9a9 9 0 1 1 0 6"/>',
      _stroke = 1.7,
      _filled = false;

  const WebIcon.send({super.key, this.size = 20})
    : _body = '<path d="M12 4L12 20M12 4L6 10M12 4L18 10"/>',
      _filled = false,
      _stroke = 2;

  /// Stop while a run is active: a filled square.
  const WebIcon.stop({super.key, this.size = 18})
    : _body = '<rect x="7" y="7" width="10" height="10" rx="1.5"/>',
      _filled = true,
      _stroke = 0;

  const WebIcon.mic({super.key, this.size = 20})
    : _body =
          '<path d="M9 5a3 3 0 0 1 3-3h0a3 3 0 0 1 3 3v5a3 3 0 0 1-3 3h0a3 3 0 0 1-3-3z"/>'
          '<path d="M5 10a7 7 0 0 0 14 0M8 21h8m-4-4v4"/>',
      _filled = false,
      _stroke = 2;

  /// Tool group closed (points right) and open (points up).
  const WebIcon.chevronRight({super.key, this.size = 16})
    : _body = '<path d="m9 6 6 6-6 6"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.chevronUp({super.key, this.size = 16})
    : _body = '<path d="m6 15 6-6 6 6"/>',
      _filled = false,
      _stroke = 2;

  /// The agent glyph: a small robot, used for chats and bots.
  const WebIcon.agent({super.key, this.size = 15})
    : _body =
          '<rect x="4" y="7" width="16" height="12" rx="3"/>'
          '<path d="M9 7V4h6v3"/>'
          '<circle cx="9" cy="13" r="1"/><circle cx="15" cy="13" r="1"/>'
          '<path d="M10 17h4"/>',
      _filled = false,
      _stroke = 2;

  /// Message actions under a reply: copy and fork.
  const WebIcon.copy({super.key, this.size = 16})
    : _body =
          '<rect x="8" y="8" width="11" height="11" rx="2"/>'
          '<path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.fork({super.key, this.size = 16})
    : _body =
          '<circle cx="6" cy="5" r="2"/><circle cx="18" cy="5" r="2"/>'
          '<circle cx="12" cy="19" r="2"/>'
          '<path d="M6 7v2c0 3 2 5 6 5s6-2 6-5V7M12 14v3"/>',
      _filled = false,
      _stroke = 2;

  /// Tool icons by kind: a file being read, an edit, a command, a search.
  const WebIcon.checks({super.key, this.size = 15})
    : _body = '<path d="M18 6 7 17l-5-5"/><path d="m22 10-7.5 7.5L13 16"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.toolRead({super.key, this.size = 16})
    : _body =
          '<path d="M14 2H6a2 2 0 0 0-2 2v16h16V8z"/><path d="M14 2v6h6"/>'
          '<path d="M8 12h8"/><path d="M8 16h5"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.toolEdit({super.key, this.size = 16})
    : _body = '<path d="m16 3 5 5-12 12H4v-5z"/><path d="M13 6l5 5"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.toolCommand({super.key, this.size = 16})
    : _body = '<path d="m4 5 6 7-6 7"/><path d="M13 19h7"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.toolSearch({super.key, this.size = 16})
    : _body =
          '<path d="M21 21l-5-5"/>'
          '<path d="M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.search({super.key, this.size = 20})
    : _body = '<circle cx="11" cy="11" r="8"/><path d="M21 21l-4.35-4.35"/>',
      _filled = false,
      _stroke = 2;

  /// The folder glyph for projects.
  const WebIcon.folder({super.key, this.size = 17})
    : _body =
          '<path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z"/>',
      _filled = false,
      _stroke = 2;

  /// The speech bubble of the Chats tab.
  const WebIcon.chat({super.key, this.size = 17})
    : _body =
          '<path d="M20 12a7.5 7.5 0 0 1-10.9 6.7L5 20l1.3-4.1A7.5 7.5 0 1 1 20 12Z"/>',
      _filled = false,
      _stroke = 1.7;

  /// The settings gear.
  const WebIcon.settings({super.key, this.size = 22})
    : _body =
          '<circle cx="12" cy="12" r="3"/>'
          '<path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1 0 2.83 2 2 0 0 1-2.83 0l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-2 2 2 2 0 0 1-2-2v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83 0 2 2 0 0 1 0-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1-2-2 2 2 0 0 1 2-2h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 0-2.83 2 2 0 0 1 2.83 0l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 2-2 2 2 0 0 1 2 2v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 0 2 2 0 0 1 0 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 2 2 2 2 0 0 1-2 2h-.09a1.65 1.65 0 0 0-1.51 1z"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.clock({super.key, this.size = 17})
    : _body = '<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.dashboard({super.key, this.size = 18})
    : _body =
          '<rect x="3" y="3" width="7" height="7"/><rect x="14" y="3" width="7" height="7"/><rect x="3" y="14" width="7" height="7"/><rect x="14" y="14" width="7" height="7"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.monitor({super.key, this.size = 18})
    : _body =
          '<rect x="3" y="3" width="18" height="14" rx="2"/><path d="M8 21h8m-4-4v4"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.back({super.key, this.size = 16})
    : _body = '<path d="M19 12H5m7 7-7-7 7-7"/>',
      _filled = false,
      _stroke = 1.65;

  const WebIcon.browserBack({super.key, this.size = 16})
    : _body = '<path d="M19 12H5m7 7-7-7 7-7"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.forward({super.key, this.size = 16})
    : _body = '<path d="M5 12h14m-7-7 7 7-7 7"/>',
      _filled = false,
      _stroke = 1.65;

  const WebIcon.browserForward({super.key, this.size = 16})
    : _body = '<path d="M5 12h14m-7-7 7 7-7 7"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.reload({super.key, this.size = 16})
    : _body = '<path d="M21 12a9 9 0 1 1-2.64-6.36L21 8M21 3v5h-5"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.more({super.key, this.size = 16})
    : _body =
          '<circle cx="5" cy="12" r="1"/><circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/>',
      _filled = true,
      _stroke = 0;

  const WebIcon.keyboard({super.key, this.size = 16})
    : _body =
          '<rect x="2" y="6" width="20" height="12" rx="2"/><path d="M6 10h.01M10 10h.01M14 10h.01M18 10h.01M8 14h8"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.browserSearch({super.key, this.size = 14})
    : _body = '<circle cx="10.5" cy="10.5" r="6.5"/><path d="m16 16 4 4"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.file({super.key, this.size = 16})
    : _body =
          '<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><path d="M14 2v6h6"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.messageSquare({super.key, this.size = 13})
    : _body =
          '<path d="M21 15a2 2 0 0 1-2 2H7l-5 4V5a2 2 0 0 1 2-2h15a2 2 0 0 1 2 2Z"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.alert({super.key, this.size = 14})
    : _body =
          '<path d="M10.29 3.86L1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0z"/><path d="M12 9v4m0 4h.01"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.check({super.key, this.size = 16})
    : _body = '<path d="m5 12 4 4L19 6"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.close({super.key, this.size = 12})
    : _body = '<path d="m6 6 12 12M6 18 18 6"/>',
      _filled = false,
      _stroke = 1.5;

  const WebIcon.fileCode({super.key, this.size = 13})
    : _body =
          '<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><path d="M14 2v6h6m-10 4-2 2 2 2m4-4 2 2-2 2"/>',
      _filled = false,
      _stroke = 1.65;

  const WebIcon.save({super.key, this.size = 16})
    : _body =
          '<path d="M19 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h12l4 4v12a2 2 0 0 1-2 2Z"/><path d="M17 21v-8H7v8M7 3v5h8"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.branch({super.key, this.size = 16})
    : _body =
          '<path d="M6 3v12m0-6c6 0 12 0 12-6"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="3" r="3"/>',
      _filled = false,
      _stroke = 2;

  const WebIcon.github({super.key, this.size = 18})
    : _body =
          '<path d="M12 1a11 11 0 0 0-3.48 21.44c.55.1.75-.24.75-.53v-2.06c-3.06.66-3.71-1.3-3.71-1.3-.5-1.27-1.22-1.61-1.22-1.61-1-.69.08-.67.08-.67 1.1.08 1.68 1.13 1.68 1.13.98 1.68 2.57 1.2 3.2.92.1-.71.38-1.2.7-1.47-2.44-.28-5.01-1.22-5.01-5.44 0-1.2.43-2.18 1.13-2.95-.11-.28-.49-1.4.11-2.91 0 0 .92-.3 3.03 1.13a10.55 10.55 0 0 1 5.5 0c2.1-1.43 3.02-1.13 3.02-1.13.6 1.51.22 2.63.11 2.91.7.77 1.13 1.75 1.13 2.95 0 4.23-2.57 5.16-5.02 5.43.4.35.75 1.02.75 2.06v3.01c0 .3.2.64.76.53A11 11 0 0 0 12 1Z"/>',
      _filled = true,
      _stroke = 0;

  const WebIcon.youtube({super.key, this.size = 14})
    : _body =
          '<rect x="1" y="4" width="22" height="16" rx="5" fill="#ff0033"/><path d="m10 8 6 4-6 4Z" fill="white"/>',
      _filled = true,
      _stroke = 0;

  final double size;
  final String _body;
  final bool _filled;
  final double _stroke;

  /// A closed or open chevron, picked by [open].
  static WebIcon chevron({bool open = false, double size = 16}) =>
      open ? WebIcon.chevronUp(size: size) : WebIcon.chevronRight(size: size);

  @override
  Widget build(BuildContext context) {
    final color =
        DefaultTextStyle.of(context).style.color ?? const Color(0xFF000000);
    final paint = _filled
        ? 'fill="currentColor" stroke="none"'
        : 'fill="none" stroke="currentColor" stroke-width="$_stroke" '
              'stroke-linecap="round" stroke-linejoin="round"';
    return SvgPicture.string(
      '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" $paint>$_body</svg>',
      width: size,
      height: size,
      theme: SvgTheme(currentColor: color),
    );
  }
}
