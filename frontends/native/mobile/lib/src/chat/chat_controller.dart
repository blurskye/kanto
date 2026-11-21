import 'dart:async';
import 'dart:convert';
import 'dart:math';

import 'package:flutter/foundation.dart';

import '../action_feedback.dart';
import '../bridge.dart';
import '../rust/api.dart' as api;
import '../settings/phone_preferences.dart';
import 'activity.dart';
import 'pending_sends.dart';
import 'composer_choices.dart';

/// The id every row carries, whatever its kind.
String rowId(api.ChatRow row) => switch (row) {
  api.ChatRow_User(:final id) => id,
  api.ChatRow_Assistant(:final id) => id,
  api.ChatRow_Thinking(:final id) => id,
  api.ChatRow_ToolGroup(:final id) => id,
  api.ChatRow_Tool(:final id) => id,
  api.ChatRow_Notice(:final id) => id,
  api.ChatRow_UsageLimit(:final id) => id,
  api.ChatRow_Retry(:final id) => id,
  api.ChatRow_Question(:final id) => id,
};

/// What the chat screen shows about its history and active run.
@immutable
class ChatStatus {
  const ChatStatus({
    this.loading = false,
    this.running = false,
    this.stopping = false,
    this.sending = false,
    this.runId,
  });

  final bool loading;
  final bool running;
  final bool stopping;
  final bool sending;

  final String? runId;

  ChatStatus copyWith({
    bool? loading,
    bool? running,
    bool? stopping,
    bool? sending,
    String? runId,
    bool clearRunId = false,
  }) {
    return ChatStatus(
      loading: loading ?? this.loading,
      running: running ?? this.running,
      stopping: stopping ?? this.stopping,
      sending: sending ?? this.sending,
      runId: clearRunId ? null : (runId ?? this.runId),
    );
  }
}

/// One open chat: its rows, the run being watched, and the saved draft.
///
/// Rows live in two segments. History is what the runtime holds for the chat plus
/// turns this screen finished. Live is the run in progress, whose order the Rust
/// side sends. A live row that is already in history updates that row in place.
/// Each row has its own notifier, so a streamed token rebuilds only its row.
class ChatController {
  ChatController({
    required this.bridge,
    required this.machineId,
    required this.chatId,
    required this.pendingSends,
    this.botId,
    ComposerChoices? choices,
    PhonePreferences? preferences,
  }) : _choices = choices ?? ComposerChoices(),
       _ownsChoices = choices == null,
       preferences = preferences ?? PhonePreferences(bridge),
       _ownsPreferences = preferences == null {
    this.preferences.addListener(_preferencesChanged);
  }

  final PhonePreferences preferences;
  final bool _ownsPreferences;
  Future<void>? _preferencesLoad;
  api.PhoneToolCallView _lastView = api.PhoneToolCallView.minimal;
  api.PhoneToolCallView get toolView =>
      preferences.value?.toolCalls ?? api.PhoneToolCallView.minimal;

  void _preferencesChanged() {
    if (toolView != _lastView) _overrides = const {};
    _lastView = toolView;
    _publish();
  }

  final ComposerChoices _choices;
  ValueNotifier<ComposerQueue> get queue => _choices.queue;
  bool _sentWhileRunning = false;
  final bool _ownsChoices;

  final KantoBridge bridge;
  final String machineId;
  final int chatId;
  final PendingSends pendingSends;
  final String? botId;

  final ValueNotifier<ChatStatus> status = ValueNotifier(
    const ChatStatus(loading: true),
  );

  /// Rows the list shows, in order. Collapsed tool-call groups hide their members.
  final ValueNotifier<List<String>> visibleIds = ValueNotifier(const []);

  final ValueNotifier<api.ChatRow_Question?> pendingQuestion = ValueNotifier(
    null,
  );
  final Set<String> _closedQuestions = {};

  /// Files attached for the next send. A send that goes through clears them.
  ValueNotifier<List<api.AttachmentInfo>> get attachments =>
      _choices.attachments;

  /// The speed the next message runs with, as the sheet's Speed row keeps it.
  ValueNotifier<String> get speed => _choices.speed;

  final Map<String, ValueNotifier<api.ChatRow>> _rows = {};
  List<String> _history = const [];
  List<String> _live = const [];
  bool _historyTailRunning = false;
  Map<String, TurnActivity> _activities = const {};
  TurnActivity? activity(String id) => _activities[id];
  bool isActivityStep(String id) =>
      _activities.values.any((fold) => fold.members.contains(id));
  bool activityIsOpen(String id) =>
      (toolView == api.PhoneToolCallView.full) != _overrides.contains(id);

  StreamSubscription<api.MachineUpdate>? _limitWatch;
  bool _limitReading = false;
  bool _limitWriting = false;
  bool _refreshLimitAgain = false;

  /// Rows the person opened or closed since the saved view last changed.
  Set<String> _overrides = const {};
  int? _nextBefore;
  int _draftRevision = 0;
  api.ChatGoal? _goal;
  api.ChatGoal? get goal => _goal;
  String _lastDraftText = '';
  int _draftEdits = 0;

  /// Text the runtime does not hold yet. It is saved again once the revision moves on.
  String? _pendingDraft;
  Future<void>? _draftSave;
  bool _loadingEarlier = false;
  int _historyEpoch = 0;
  final _readRetries = <Timer, Completer<void>>{};
  Timer? _draftRetry;
  int _draftDelay = 500;
  bool _verifyDraft = false;
  int _localTurns = 0;
  Timer? _draftTimer;
  StreamSubscription<api.RunUpdate>? _watch;
  bool _disposed = false;

  // The live terminal event supplies the ID until the transcript is saved.
  final _failedTurns = <String, String>{};
  final _retryRequests = <String, String>{};
  final _retriedTurns = <String>{};
  String? _retrySource(String id) {
    final row = _rows[id]?.value;
    if (row case api.ChatRow_Notice(failedRun: final notice?)) {
      return notice.retryAllowed ? notice.runId : null;
    }
    return _failedTurns[id];
  }

  bool canRetryRow(String id) => _retrySource(id) != null;
  bool retriedRow(String id) => _retriedTurns.contains(id);

  Future<bool> retryFailedTurn(String row) async {
    final source = _retrySource(row);
    final current = status.value;
    if (_disposed || source == null || retriedRow(row) || current.running ||
        current.sending || current.loading || queue.value.sending != null) {
      return true;
    }
    status.value = current.copyWith(sending: true);
    try {
      final existing = _retryRequests[row];
      final request = existing ?? jsonEncode({
        'runtime_id': (await bridge.machineDetails(machineId)).runtimeId,
        'chat_id': chatId,
        'source_run_id': source,
        'operation_id': _newQueueId(),
      });
      if (_disposed) return true;
      _retryRequests[row] = request;

      Future<Map<String, dynamic>> call({required bool readOnly}) async =>
          jsonDecode(await bridge.retryFailedTurn(
            machineId, request, readOnly: readOnly,
          )) as Map<String, dynamic>;

      // A missing reply is not proof that a fresh run wasn't admitted.
      var result = existing == null
          ? await call(readOnly: false)
          : await call(readOnly: true);
      if (!_disposed && result['status'] == 'not_observed' && existing != null) {
        result = await call(readOnly: false);
      }
      if (_disposed) return true;
      if (result['status'] != 'accepted') {
        if (result['status'] == 'ineligible' || result['status'] == 'conflict') {
          _retryRequests.remove(row);
        }
        return false;
      }
      final runId = result['receipt']['run']['run_id'] as String;
      if (runId.isEmpty || runId == source) return false;
      _retriedTurns.add(row);
      _retryRequests.remove(row);
      _historyEpoch++;
      _watchRun(runId, 0);
      return true;
    } catch (_) {
      return false;
    } finally {
      if (!_disposed) {
        status.value = status.value.copyWith(sending: false);
        _resumeDraftSaves();
      }
    }
  }

  ValueNotifier<api.ChatRow> rowNotifier(String id) => _rows[id]!;

  bool isLiveRow(String id) => _live.contains(id);

  bool isGroupOpen(String headerId) => _overrides.contains(headerId);

  bool isDetailsShown(String id) =>
      (toolView == api.PhoneToolCallView.full) != _overrides.contains(id);

  /// Loads history and draft independently; neither blocks the other.
  Future<api.DraftState?> open() async {
    if (!preferences.loaded) {
      _preferencesLoad ??= preferences.load();
    }
    if (!_ownsPreferences) {
      // Remembering a chat notifies the preference scope. The view can open
      // this controller while that scope's widgets are still building.
      unawaited(
        Future<void>.microtask(() async {
          await _preferencesLoad;
          if (!_disposed) preferences.rememberChat(machineId, chatId);
        }),
      );
    }
    final edits = _draftEdits;
    unawaited(_reloadHistory());
    await _draftSave;
    final draft = await _retryRead(() => bridge.loadDraft(machineId, chatId));
    if (_disposed || draft == null || draft.revision < _draftRevision) {
      return null;
    }
    _draftRevision = draft.revision;
    if (edits == _draftEdits) _lastDraftText = draft.text;
    return draft;
  }

  Future<T?> _retryRead<T>(
    Future<T> Function() read, {
    bool Function()? isCurrent,
  }) async {
    var delay = 500;
    bool current() => !_disposed && (isCurrent?.call() ?? true);
    while (current()) {
      try {
        final result = await read();
        return current() ? result : null;
      } catch (_) {
        if (!current()) return null;
        final ready = Completer<void>();
        final timer = Timer(Duration(milliseconds: delay), ready.complete);
        _readRetries[timer] = ready;
        await ready.future;
        _readRetries.remove(timer);
        if (delay < 8000) delay *= 2;
      }
    }
    return null;
  }

  /// Replaces history on a matching reply, and watches its active run.
  Future<void> _reloadHistory({bool completed = false}) async {
    final epoch = ++_historyEpoch;
    final history = await _retryRead(
      () => bridge.openChat(machineId, chatId),
      isCurrent: () => epoch == _historyEpoch,
    );
    if (_disposed || epoch != _historyEpoch || history == null) return;
    _watch?.cancel();
    _watch = null;
    _live = const [];
    _nextBefore = history.nextBefore;
    _historyTailRunning = history.activeRun != null;
    _history = [for (final row in history.rows) _store(row)];
    _publish();
    status.value = status.value.copyWith(loading: false);
    final active = history.activeRun;
    if (active != null) {
      _watchRun(active.runId, active.replayAfter);
    } else {
      status.value = status.value.copyWith(
        running: false,
        stopping: false,
        clearRunId: true,
      );
      if (completed) {
        _sendNext();
      } else if (queue.value.messages.isNotEmpty &&
          queue.value.sending == null) {
        // Without a completion event, don't assume the previous run worked.
        _setQueue(paused: true);
      }
    }
  }

  Future<void> _markStoredFinalAnswers() async {
    final watch = _watch;
    final history = await bridge.openChat(machineId, chatId);
    if (_disposed || !identical(watch, _watch) || history.activeRun != null) {
      return;
    }
    for (final row in history.rows) {
      if (row is api.ChatRow_Assistant && row.finalAnswer) {
        final stored = _rows[row.id];
        if (stored != null && _history.contains(row.id)) stored.value = row;
      }
    }
  }

  /// Loads the page above the rows already shown.
  Future<void> loadEarlier() async {
    final before = _nextBefore;
    if (before == null || _loadingEarlier) return;
    final epoch = _historyEpoch;
    bool current() => epoch == _historyEpoch && before == _nextBefore;
    _loadingEarlier = true;
    try {
      final page = await _retryRead(
        () => bridge.earlierRows(machineId, chatId, before),
        isCurrent: current,
      );
      if (_disposed || !current() || page == null) return;
      final earlier = [for (final row in page.rows) _store(row)];
      _history = [...earlier, ..._history];
      _nextBefore = page.nextBefore;
      _publish();
    } finally {
      _loadingEarlier = false;
    }
  }

  /// Adds an uploaded file to the next send.
  void addAttachment(api.AttachmentInfo file) {
    if (_disposed && _ownsChoices) return;
    attachments.value = [...attachments.value, file];
  }

  /// Adds an existing Saved file to this chat's next send after it is confirmed.
  Future<api.AttachmentInfo> attachSavedFile(
    api.SavedFileRow row, {
    bool copyToChat = false,
  }) async {
    final revision = _draftRevision;
    if (_disposed || status.value.sending) {
      throw StaleAction.draft;
    }
    final file = await bridge.attachSavedFile(
      machineId,
      chatId,
      revision,
      row.directoryId,
      row.file.id,
      copyToChat: copyToChat,
    );
    if (_disposed || status.value.sending || revision != _draftRevision) {
      throw StaleAction.draft;
    }
    if (!attachments.value.any((attached) => attached.id == file.id)) {
      addAttachment(file);
    }
    return file;
  }

  /// Takes a file out of the next send.
  void removeAttachment(String id) {
    attachments.value = [
      for (final file in attachments.value)
        if (file.id != id) file,
    ];
  }

  /// Takes the current composer contents into this chat's queue.
  void enqueue(String text) {
    final item = QueuedMessage(
      _newQueueId(),
      text,
      attachments.value,
      speed.value,
    );
    _setQueue(messages: [...queue.value.messages, item]);
    attachments.value = const [];
    draftChanged('');
  }

  void editQueued(QueuedMessage item, String text) {
    if (!queue.value.messages.contains(item) ||
        queue.value.sending == item.id) {
      return;
    }
    final edited = text.trim();
    if (edited.isEmpty && item.files.isEmpty) {
      removeQueued(item);
    } else if (edited != item.text) {
      _setQueue(
        messages: [
          for (final message in queue.value.messages)
            if (message == item)
              // An edited message must not reuse an earlier send's identity.
              QueuedMessage(_newQueueId(), edited, item.files, item.speed)
            else
              message,
        ],
      );
    }
  }

  void removeQueued(QueuedMessage item) {
    if (queue.value.sending == item.id) return;
    _setQueue(
      messages: queue.value.messages.where((entry) => entry != item).toList(),
    );
  }

  void resumeQueue() {
    if (status.value.running || status.value.sending) return;
    _setQueue(paused: false);
    _sendNext();
  }

  static String _newQueueId() {
    final random = Random.secure();
    return List.generate(
      16,
      (_) => random.nextInt(256).toRadixString(16).padLeft(2, '0'),
    ).join();
  }

  void _setQueue({
    List<QueuedMessage>? messages,
    bool? paused,
    bool clearSending = false,
    String? sending,
  }) {
    final previous = queue.value;
    final entries = messages ?? previous.messages;
    queue.value = (
      messages: entries,
      paused: entries.isNotEmpty && (paused ?? previous.paused),
      sending: clearSending ? null : sending ?? previous.sending,
    );
  }

  void _sendNext() {
    if (_disposed || status.value.running) return;
    final state = queue.value;
    if (!state.paused && state.messages.isNotEmpty) {
      unawaited(sendQueued(state.messages.first));
    }
  }

  Future<void> sendQueued(QueuedMessage item, {bool sendNow = false}) async {
    final state = queue.value;
    if (_disposed ||
        status.value.loading ||
        status.value.sending ||
        state.sending != null ||
        !state.messages.contains(item)) {
      return;
    }
    final runId = status.value.runId;
    _setQueue(sending: item.id);
    try {
      final steered =
          sendNow &&
          runId != null &&
          await bridge.steerChat(
            machineId,
            chatId,
            item.text,
            item.attachmentIds,
            item.id,
          );
      if (steered) {
        if (!_disposed && status.value.runId == runId) {
          _sentWhileRunning = true;
          _addSentRow(item.text, item.files, steered: true);
        } else if (!_disposed) {
          unawaited(_reloadHistory(completed: !queue.value.paused));
        }
      } else {
        final outcome = await bridge.sendQueuedMessage(
          machineId,
          chatId,
          item.text,
          item.attachmentIds,
          item.speed,
          item.id,
          botId: botId,
        );
        if (!_disposed) {
          _historyEpoch++;
          _sentWhileRunning = false;
          if (outcome.reconciled) {
            _watchRun(outcome.runId, 0);
            unawaited(_reloadHistory());
          } else {
            _addSentRow(item.text, item.files);
            _watchRun(outcome.runId, 0);
          }
        }
      }
      if (!_disposed || !_ownsChoices) {
        _setQueue(
          messages: queue.value.messages
              .where((entry) => entry != item)
              .toList(),
          clearSending: true,
        );
      }
    } catch (_) {
      if (!_disposed || !_ownsChoices) {
        _setQueue(paused: true, clearSending: true);
      }
    }
  }

  void _addSentRow(
    String text,
    List<api.AttachmentInfo> files, {
    bool steered = false,
  }) {
    _settleLive();
    final localId = 'local-${_localTurns++}';
    _store(
      api.ChatRow.user(
        id: localId,
        text: text,
        attachments: files,
        steered: steered,
      ),
    );
    _history = [..._history, localId];
    _publish();
  }

  /// Sends [text] as a new run. Returns the outcome, or null when the message
  /// was not sent; the composer keeps the text in that case.
  Future<api.SendOutcome?> send(
    String text, {
    ValueChanged<String>? onStale,
  }) async {
    if (_disposed || _limitWriting || status.value.sending || queue.value.sending != null) {
      return null;
    }
    final sentFiles = List<api.AttachmentInfo>.of(attachments.value);
    final sentAttachments = [for (final file in sentFiles) file.id];
    final sentSpeed = speed.value;
    status.value = status.value.copyWith(sending: true);
    try {
      final intent = bridge.parseGoalCommand(text);
      if (_disposed) return null;
      if (intent != null) {
        // Read once when there is no observed revision yet. In particular, clear
        // never overwrites a newer goal than the one we have seen.
        final expected = chatId > 0 && intent is! api.GoalIntent_Show
            ? (goal ??
                      await bridge.applyChatGoal(
                        machineId,
                        chatId,
                        const api.GoalIntent.show_(),
                      ))
                  .revision
            : null;
        if (_disposed) return null;
        final acknowledged = await bridge.applyChatGoal(
          machineId,
          chatId,
          intent,
          expectedRevision: expected,
        );
        if (!_disposed) {
          _goal = acknowledged;
          status.value = status.value.copyWith(sending: false);
        }
        return null;
      }
    } catch (_) {
      if (!_disposed) {
        _goal = null;
        status.value = status.value.copyWith(sending: false);
      }
      return null;
    }
    final hadUnsavedDraft =
        _draftTimer?.isActive == true ||
        _draftRetry?.isActive == true ||
        _pendingDraft != null;
    final draftAtSend = _lastDraftText;
    final edits = _draftEdits;
    _draftTimer?.cancel();
    _draftRetry?.cancel();
    _pendingDraft = null;
    // A save already on its way must land first, so the revision sent is current.
    await _draftSave;
    if (_disposed) return null;
    // An earlier send of this text that is still unconfirmed keeps its identity,
    // even when this chat was left and reopened in between.
    final identity =
        pendingSends.revisionFor(machineId, chatId, text) ?? _draftRevision;
    pendingSends.remember(machineId, chatId, text, identity);
    final api.SendOutcome outcome;
    try {
      outcome = await bridge.sendMessage(
        machineId,
        chatId,
        text,
        identity,
        sentAttachments,
        sentSpeed,
        botId: botId,
      );
    } catch (error) {
      // The identity stays: a retry must check whether this send was accepted.
      final staleMessage = StaleAction.messageFor(error);
      if (!_disposed) {
        if (hadUnsavedDraft &&
            _pendingDraft == null &&
            edits == _draftEdits &&
            _draftTimer?.isActive != true) {
          _pendingDraft = draftAtSend;
        }
        status.value = status.value.copyWith(sending: false);
        _resumeDraftSaves();
        if (staleMessage != null) onStale?.call(staleMessage);
      }
      return null;
    }
    pendingSends.forget(machineId, chatId, text);
    if (!_disposed || !_ownsChoices) {
      attachments.value = [
        for (final file in attachments.value)
          if (!sentAttachments.contains(file.id)) file,
      ];
    }
    if (outcome.draftRevision > _draftRevision) {
      _draftRevision = outcome.draftRevision;
    }
    if (_disposed) return outcome;
    if (outcome.draftConsumed && edits == _draftEdits) {
      _pendingDraft = null;
      _verifyDraft = false;
    }
    status.value = status.value.copyWith(sending: false, loading: false);
    if (outcome.reconciled) {
      // A delayed read must not turn an accepted send into a failed one.
      status.value = status.value.copyWith(
        running: true,
        stopping: false,
        runId: outcome.runId,
      );
      unawaited(_reloadHistory());
    } else {
      _historyEpoch++;
      _addSentRow(text, sentFiles);
      _watchRun(outcome.runId, 0);
    }
    _resumeDraftSaves();
    return outcome;
  }

  /// The composer was emptied after the runtime took its text.
  void composerCleared() {
    _lastDraftText = '';
  }

  /// Returns false only when the stop request was refused or not confirmed.
  Future<bool> stop() async {
    final runId = status.value.runId;
    if (runId == null || status.value.stopping) return true;
    status.value = status.value.copyWith(stopping: true);
    try {
      await bridge.stopRun(machineId, runId);
      return true;
    } catch (_) {
      if (_disposed || status.value.runId != runId) return true;
      status.value = status.value.copyWith(stopping: false);
      return false;
    }
  }

  /// Submits the person's choices for one question.
  Future<void> answer(
    String questionId,
    List<List<int>> selected,
    List<String> other,
  ) {
    return bridge.answerQuestion(
      machineId,
      chatId,
      questionId,
      selected,
      other,
    );
  }

  void closeQuestion(api.ChatRow_Question question, {bool dismissed = false}) {
    if (_disposed) return;
    _closedQuestions.add(question.id);
    final current = _rows[question.id]?.value;
    if (dismissed &&
        current is api.ChatRow_Question &&
        current.status == api.PhoneQuestionStatus.pending) {
      _store(current.copyWith(status: api.PhoneQuestionStatus.dismissed));
    }
    _publish();
  }

  /// Opens or closes one group or call's details, against the full view.
  void toggleOverride(String id) {
    final overrides = {..._overrides};
    if (!overrides.remove(id)) overrides.add(id);
    _overrides = overrides;
    _publish();
  }

  /// Cycles the saved view; preference changes discard per-row choices.
  Future<void> cycleToolView() async {
    final saved = preferences.value;
    if (saved == null) return;
    final next = switch (toolView) {
      api.PhoneToolCallView.full => api.PhoneToolCallView.minimal,
      api.PhoneToolCallView.minimal => api.PhoneToolCallView.compressed,
      api.PhoneToolCallView.compressed => api.PhoneToolCallView.full,
    };
    await preferences.update(saved.copyWith(toolCalls: next));
  }

  /// Saves the composer text after a short pause in typing.
  void draftChanged(String text) {
    _draftEdits++;
    _lastDraftText = text;
    _pendingDraft = text;
    _draftTimer?.cancel();
    _draftRetry?.cancel();
    _draftTimer = Timer(const Duration(milliseconds: 800), _resumeDraftSaves);
  }

  void _resumeDraftSaves() {
    if (_pendingDraft == null || _draftTimer?.isActive == true) return;
    if (!_disposed && status.value.sending) return;
    _draftSave ??= _drainDraftSaves();
  }

  /// After a failed save, check what landed before trying the latest text again.
  Future<void> _drainDraftSaves() async {
    try {
      while (_pendingDraft != null &&
          _draftTimer?.isActive != true &&
          (_disposed || !status.value.sending)) {
        if (_verifyDraft) {
          try {
            final draft = await bridge.loadDraft(machineId, chatId);
            if (draft.revision >= _draftRevision) {
              _draftRevision = draft.revision;
              if (draft.text == _pendingDraft) _pendingDraft = null;
            }
            _verifyDraft = false;
          } catch (_) {
            _retryDraftSave();
            return;
          }
          if (_pendingDraft == null ||
              _draftTimer?.isActive == true ||
              (!_disposed && status.value.sending)) {
            return;
          }
        }
        final text = _pendingDraft!;
        _pendingDraft = null;
        try {
          final saved = await bridge.saveDraft(
            machineId,
            chatId,
            _draftRevision,
            text,
          );
          if (saved.revision > _draftRevision) _draftRevision = saved.revision;
          _draftDelay = 500;
        } catch (_) {
          _pendingDraft ??= text;
          _verifyDraft = true;
          _retryDraftSave();
          return;
        }
      }
    } finally {
      _draftSave = null;
    }
  }

  void _retryDraftSave() {
    if (_disposed || status.value.sending || _draftTimer?.isActive == true) {
      return;
    }
    _draftRetry?.cancel();
    _draftRetry = Timer(Duration(milliseconds: _draftDelay), _resumeDraftSaves);
    if (_draftDelay < 8000) _draftDelay *= 2;
  }

  void _watchRun(String runId, int afterSequence) {
    _watch?.cancel();
    _historyTailRunning = true;
    status.value = status.value.copyWith(
      running: true,
      stopping: false,
      runId: runId,
    );
    _watch = bridge
        .watchRun(machineId, chatId, runId, afterSequence)
        .listen(_onRunUpdate, onError: (Object _) {});
  }

  void _onRunUpdate(api.RunUpdate update) {
    if (_disposed || update.runId != status.value.runId) return;
    for (final row in update.rows) {
      _store(row);
    }
    for (final append in update.appends) {
      final notifier = _rows[append.id];
      if (notifier != null) {
        notifier.value = _withAppended(notifier.value, append.text);
      }
    }
    final order = update.order;
    if (order != null) {
      // A row already in history keeps its place there; the live copy only updates it.
      final history = _history.toSet();
      _live = [
        for (final id in order)
          if (!history.contains(id)) id,
      ];
    }
    if (order != null || update.rows.isNotEmpty) _publish();
    switch (update.status) {
      // The bridge retries a dropped connection from its last applied event.
      // A lost watch does not tell us that the run itself stopped.
      case api.RunStatus_Running():
      case api.RunStatus_Reconnecting():
      case api.RunStatus_Lost():
        break;
      case api.RunStatus_Ended(:final outcome):
        for (final id in [..._history, ..._live]) {
          final row = _rows[id]?.value;
          if (row is api.ChatRow_Question &&
              row.status == api.PhoneQuestionStatus.pending &&
              row.runId == update.runId) {
            _store(row.copyWith(status: api.PhoneQuestionStatus.stopped));
          }
        }
        final hasLiveAnswer = _live.any((id) {
          final row = _rows[id]?.value;
          return row is api.ChatRow_Assistant && row.finalAnswer;
        });
        if (outcome == api.RunOutcome.failed) {
          final id = 'run:${update.runId}:end';
          _failedTurns[id] = update.runId;
          if (!_history.contains(id) && !_live.contains(id)) {
            _store(api.ChatRow.notice(
              id: id, text: '', kind: api.NoticeKind.error,
            ));
            _live = [..._live, id];
          }
        }
        _settleLive();
        _publish();
        status.value = status.value.copyWith(
          running: false,
          stopping: false,
          clearRunId: true,
        );
        if (_currentUsageRow != null) unawaited(_refreshUsageLimit());
        if (outcome == api.RunOutcome.completed && !hasLiveAnswer) {
          // The final answer may already have been stored when this watch began.
          unawaited(_markStoredFinalAnswers().catchError((Object _) {}));
        }
        if (outcome != api.RunOutcome.completed) _setQueue(paused: true);
        if (_sentWhileRunning) {
          _sentWhileRunning = false;
          unawaited(
            _reloadHistory(completed: outcome == api.RunOutcome.completed),
          );
        } else if (outcome == api.RunOutcome.completed) {
          _sendNext();
        }
    }
  }

  /// Moves the finished run's rows into history, so the next turn follows them.
  void _settleLive() {
    _historyTailRunning = false;
    if (_live.isEmpty) {
      _publish();
      return;
    }
    _history = [..._history, ..._live];
    _live = const [];
    _publish();
  }

  api.ChatRow_UsageLimit? get _currentUsageRow {
    if (_history.isEmpty || _live.isNotEmpty) return null;
    final row = _rows[_history.last]?.value;
    return row is api.ChatRow_UsageLimit && row.limit.canResume ? row : null;
  }

  bool isCurrentUsageLimit(String id) => _currentUsageRow?.id == id &&
      !status.value.running && !status.value.sending;

  void _watchUsageLimit() {
    if (_currentUsageRow == null) {
      unawaited(_limitWatch?.cancel());
      _limitWatch = null;
      return;
    }
    _limitWatch ??= bridge.watchMachine(machineId).listen((event) {
      if (event case api.MachineUpdate_RunChanged(chatId: final changedChat)) {
        if (changedChat != chatId) return;
      } else if (event case api.MachineUpdate_DataChanged(:final domain)) {
        if (domain != api.PhoneChangeDomain.all &&
            domain != api.PhoneChangeDomain.sidebar) {
          return;
        }
      } else if (event is! api.MachineUpdate_RunSettled) {
        return;
      }
      unawaited(_refreshUsageLimit());
    }, onError: (Object _) {});
  }

  Future<void> _refreshUsageLimit() async {
    final before = _currentUsageRow;
    if (before == null || !isCurrentUsageLimit(before.id)) return;
    if (_limitReading || _limitWriting) {
      _refreshLimitAgain = true;
      return;
    }
    _limitReading = true;
    try {
      final limit = await bridge.readChatUsageLimit(
        machineId, chatId, before.limit.runId,
      );
      if (!_disposed && !_limitWriting && isCurrentUsageLimit(before.id) &&
          identical(_rows[before.id]?.value, before)) {
        _applyUsageLimit(before.id, limit);
      }
    } catch (_) {
      // Background refresh must not replace the current notice with an error.
    } finally {
      _limitReading = false;
      _refreshUsageIfNeeded();
    }
  }

  void _refreshUsageIfNeeded() {
    if (_disposed || !_refreshLimitAgain || _limitWriting || _limitReading) {
      return;
    }
    _refreshLimitAgain = false;
    unawaited(_refreshUsageLimit());
  }

  void _applyUsageLimit(String id, api.PhoneUsageLimit limit) {
    _store(api.ChatRow.usageLimit(id: id, limit: limit));
    final successor = limit.successorRunId;
    if (successor != null && !limit.canResume) _watchRun(successor, 0);
    _publish();
  }

  /// All resume actions refer to the stopped run, never a new composer send.
  Future<bool> changeUsageLimit(String id, {bool? on, String? account}) async {
    final row = _currentUsageRow;
    if (row == null || _limitWriting || !isCurrentUsageLimit(id)) return false;
    _limitWriting = true;
    try {
      final limit = account == null
          ? await bridge.setChatResumeAtReset(machineId, chatId, row.limit.runId, on!)
          : await bridge.resumeChatOnAccount(machineId, chatId, row.limit.runId, account);
      if (!_disposed && _currentUsageRow?.id == id) _applyUsageLimit(id, limit);
      return true;
    } catch (_) {
      _refreshLimitAgain = true;
      return false;
    } finally {
      _limitWriting = false;
      _refreshUsageIfNeeded();
    }
  }

  /// Stores a row and returns its id.
  String _store(api.ChatRow row) {
    final id = rowId(row);
    final notifier = _rows[id];
    if (notifier == null) {
      _rows[id] = ValueNotifier(row);
    } else {
      notifier.value = row;
    }
    return id;
  }

  /// Recomputes the visible order. A closed group hides its members.
  void _publish() {
    final folds = finishedActivities(
      _history,
      (id) => _rows[id]?.value,
      tailRunning: _historyTailRunning,
    );
    _activities = {for (final fold in folds) fold.id: fold};
    final starts = {for (final fold in folds) fold.members.first: fold};
    final work = {
      for (final fold in folds)
        for (final id in fold.members) id: fold,
    };
    final visible = <String>[];
    api.ChatRow_Question? question;
    var hideMembers = false;
    for (final id in [..._history, ..._live]) {
      final row = _rows[id]?.value;
      if (question == null &&
          row is api.ChatRow_Question &&
          row.status == api.PhoneQuestionStatus.pending &&
          !_closedQuestions.contains(id)) {
        question = row;
      }
      final fold = work[id];
      if (fold != null) {
        if (starts.containsKey(id)) visible.add(fold.id);
        if (row is api.ChatRow_ToolGroup) continue;
        if (!activityIsOpen(fold.id) && !pinnedActivityStep(row)) continue;
        hideMembers = false;
      }
      if (row is api.ChatRow_ToolGroup) {
        final compressed = toolView == api.PhoneToolCallView.compressed;
        if (compressed) visible.add(id);
        hideMembers = compressed && !isGroupOpen(id);
      } else if (row is api.ChatRow_Tool) {
        final scriptView =
            preferences.value?.codemodeCalls ==
            api.PhoneCodemodeCallView.script;
        if (scriptView && row.scriptCall) continue;
        if (!scriptView && row.script?.recorded == true) continue;
        if (!row.inGroup || !hideMembers) visible.add(id);
      } else {
        // Thinking belongs to the same stretch of calls as the preceding group.
        if (row is! api.ChatRow_Thinking) hideMembers = false;
        visible.add(id);
      }
    }
    pendingQuestion.value = question;
    visibleIds.value = visible;
    _watchUsageLimit();
  }

  void dispose() {
    if (_disposed) return;
    _draftTimer?.cancel();
    _draftRetry?.cancel();
    for (final entry in _readRetries.entries) {
      entry.key.cancel();
      entry.value.complete();
    }
    _readRetries.clear();
    _disposed = true;
    // Leaving the chat still makes one best-effort save of the newest text.
    _resumeDraftSaves();
    _watch?.cancel();
    _limitWatch?.cancel();
    for (final notifier in _rows.values) {
      notifier.dispose();
    }
    status.dispose();
    if (_ownsChoices) {
      attachments.dispose();
      speed.dispose();
      queue.dispose();
    }
    visibleIds.dispose();
    pendingQuestion.dispose();
    preferences.removeListener(_preferencesChanged);
    if (_ownsPreferences) {
      final load = _preferencesLoad;
      if (load == null) {
        preferences.dispose();
      } else {
        unawaited(load.whenComplete(preferences.dispose));
      }
    }
  }
}

api.ChatRow _withAppended(api.ChatRow row, String extra) => switch (row) {
  api.ChatRow_Assistant(
    :final id,
    :final text,
    :final streaming,
    :final finalAnswer,
  ) =>
    api.ChatRow.assistant(
      id: id,
      text: text + extra,
      streaming: streaming,
      finalAnswer: finalAnswer,
    ),
  api.ChatRow_Thinking(:final id, :final text, :final streaming) =>
    api.ChatRow.thinking(id: id, text: text + extra, streaming: streaming),
  _ => row,
};
