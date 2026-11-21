/// Short relative time for a drawer row: 40s, 12m, 3h, 2d, then the date
/// ("Oct 17"). Empty when the time is unknown. The same steps as
/// `kanto_frontend_shared::presentation::relative_time`.
String relativeTime(int? at, int now) {
  if (at == null || at <= 0) return '';
  final seconds = (now - at) < 0 ? 0 : now - at;
  if (seconds < 60) return '${seconds}s';
  if (seconds < 3600) return '${seconds ~/ 60}m';
  if (seconds < 86400) return '${seconds ~/ 3600}h';
  if (seconds < 7 * 86400) return '${seconds ~/ 86400}d';
  final date = DateTime.fromMillisecondsSinceEpoch(at * 1000);
  return '${_months[date.month - 1]} ${date.day}';
}

const _months = [
  'Jan',
  'Feb',
  'Mar',
  'Apr',
  'May',
  'Jun',
  'Jul',
  'Aug',
  'Sep',
  'Oct',
  'Nov',
  'Dec',
];

/// Unix seconds now.
int nowSeconds() => DateTime.now().millisecondsSinceEpoch ~/ 1000;
