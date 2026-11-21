import '../rust/api.dart' as api;

/// Finished work between user messages (or a stopped run and its continuation).
/// Answers and questions are not work steps and stay in the transcript.
class TurnActivity {
  const TurnActivity(this.anchor, this.members, this.steps, this.elapsedMs);

  final String anchor;
  final List<String> members;
  final int steps;
  final int elapsedMs;

  String get id => 'activity:$anchor';

  String get label {
    final count = '$steps ${steps == 1 ? 'step' : 'steps'}';
    return elapsedMs == 0
        ? 'Worked · $count'
        : 'Worked for ${activityDuration((elapsedMs + 500) ~/ 1000)} · $count';
  }
}

String activityDuration(int seconds) {
  if (seconds < 60) return '${seconds < 1 ? 1 : seconds}s';
  final minutes = seconds ~/ 60;
  final rest = seconds % 60;
  if (minutes < 60) return rest == 0 ? '${minutes}m' : '${minutes}m ${rest}s';
  final hours = minutes ~/ 60;
  final left = minutes % 60;
  return left == 0 ? '${hours}h' : '${hours}h ${left}m';
}

List<TurnActivity> finishedActivities(
  List<String> ids,
  api.ChatRow? Function(String) row,
  {required bool tailRunning}
) {
  final found = <TurnActivity>[];
  var work = <String>[];
  var tools = 0;
  var steps = 0;
  var duration = 0;
  var sawTurnStart = false;
  void finish() {
    if (tools > 0) {
      final anchor = work.firstWhere((id) => row(id) is! api.ChatRow_ToolGroup);
      found.add(TurnActivity(anchor, work, steps, duration));
    }
    work = [];
    tools = steps = duration = 0;
  }

  for (final id in ids) {
    switch (row(id)) {
      case api.ChatRow_User():
        finish();
        sawTurnStart = true;
      case api.ChatRow_UsageLimit():
      case api.ChatRow_Notice(kind: api.NoticeKind.error || api.NoticeKind.stopped):
      case api.ChatRow_Assistant(finalAnswer: true):
        finish();
        sawTurnStart = true;
      case api.ChatRow_Thinking(:final text):
        work.add(id);
        if (text.trim().isNotEmpty) steps++;
      case api.ChatRow_Tool(:final script, :final durationMs):
        work.add(id);
        // A recorded script is represented by the calls it made, not counted twice.
        if (script?.recorded != true) {
          tools++;
          steps++;
          duration += durationMs?.toInt() ?? 0;
        }
      case api.ChatRow_ToolGroup():
        work.add(id);
      default:
        break;
    }
  }
  if (!tailRunning && sawTurnStart) finish();
  return found;
}

bool pinnedActivityStep(api.ChatRow? row) => row is api.ChatRow_Tool &&
    (row.activityPinned == true ||
        row.state != api.ToolState.succeeded);
