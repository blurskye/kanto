import 'dart:typed_data';
import 'dart:convert';

import 'dart:async';

import 'package:kanto/src/bridge.dart';
import 'package:kanto/src/rust/api.dart' as api;

/// A bridge the test drives. Runs are fed through [runs]. Drafts follow the
/// runtime's rule: a save must name the current revision, or it is rejected.
class FakeBridge implements KantoBridge {
  FakeBridge({this.history, this.machines = const [], this.groups = const []});

  api.ChatHistory? history;
  final List<api.MachineSummary> machines;
  final List<api.ProjectGroup> groups;

  StreamController<api.RunUpdate> _runs = StreamController<api.RunUpdate>();

  /// The stream the latest watch reads. Tests add updates to it.
  StreamController<api.RunUpdate> get runs => _runs;

  final List<String> stoppedRuns = [];
  final List<({String askId, bool allow})> botAskAnswers = [];

  @override
  Future<void> answerBotAsk(String machineId, String askId, bool allow) async {
    botAskAnswers.add((askId: askId, allow: allow));
  }

  final List<
    ({String questionId, List<List<int>> selected, List<String> other})
  >
  answers = [];
  final List<({String text, int draftRevision})> sends = [];
  final List<int> watchAfter = [];
  final List<({String text, int expectedRevision})> saves = [];

  /// The next sends fail; each attempt is still recorded.
  int failSends = 0;

  /// Whether the runtime reports a send as one it already had.
  bool sendReconciles = false;

  /// The draft as the runtime holds it.
  int draftRevision = 0;
  String draftText = '';

  /// The next saves fail, whatever their revision.
  int failSaves = 0;

  int failInitializations = 0;
  int failPairedReads = 0;
  int pairedReads = 0;
  int failPairs = 0;
  api.MachineSummary? pairResult;
  final List<String> pairTickets = [];

  @override
  Future<void> initialize() async {
    if (failInitializations > 0) {
      failInitializations--;
      throw StateError('startup read detail');
    }
  }

  @override
  Future<List<api.MachineSummary>> pairedMachines() async {
    pairedReads++;
    if (failPairedReads > 0) {
      failPairedReads--;
      throw StateError('paired read detail');
    }
    return machines;
  }

  @override
  Future<api.MachineSummary> pairMachine(String ticket) async {
    pairTickets.add(ticket);
    if (failPairs > 0) {
      failPairs--;
      throw StateError('private pairing detail');
    }
    return pairResult ??
        (throw StateError('pairing is not used in these tests'));
  }

  @override
  Future<List<api.ProjectGroup>> listChats(String machineId) async => groups;

  @override
  Future<api.ChatSidebar> chatSidebar(String machineId) async =>
      throw UnsupportedError('Chat order not set up for this test');

  @override
  Future<int> placeChat(
    String machineId,
    int chatId,
    int anchorId,
    bool after,
    int revision,
  ) async => throw UnsupportedError('Chat placement not set up for this test');

  @override
  Future<int> createChat(String machineId, int? projectId) async => 2;
  @override
  Future<int> createProject(String machineId, String title) async => 3;

  List<api.BotInfo> bots = [];
  final List<String> deletedBots = [];
  final List<({int id, String? title, int lastMessageId})> chatEdits = [];
  final List<({int id, int? projectId, int? expectedProjectId})> chatMoves = [];
  final List<String?> sentBotIds = [];
  Uint8List? previewBytes;
  List<int> videoBytes = [1, 2, 3, 4];
  final List<BigInt> videoOffsets = [];

  @override
  Future<api.AttachmentChunk> attachmentChunk(
    String machineId,
    int chatId,
    String id,
    BigInt offset,
  ) async {
    videoOffsets.add(offset);
    final start = offset.toInt();
    return api.AttachmentChunk(
      bytes: Uint8List.fromList(videoBytes.skip(start).take(2).toList()),
      total: BigInt.from(videoBytes.length),
    );
  }

  @override
  Future<List<api.BotInfo>> listBots(String machineId) async => bots;
  @override
  Future<api.BotInfo> saveBot(String machineId, api.BotInfo bot) async {
    final problem = botEngineText(bot.engine).problem;
    if (problem != null) throw problem;
    bots = [bot, ...bots.where((item) => item.id != bot.id)];
    savedBots.add(bot);
    return bot;
  }

  final List<api.BotInfo> savedBots = [];

  /// The engine words the bridge gives, for the engines the tests use.
  @override
  api.BotEngineText botEngineText(api.BotEngine engine) => switch (engine) {
    api.BotEngine_Host() => const api.BotEngineText(
      label: 'This computer',
      promptLine: 'Commands run directly on this computer.',
    ),
    api.BotEngine_Sandbox() => const api.BotEngineText(
      label: 'Sandbox (bwrap)',
      promptLine: '',
    ),
    api.BotEngine_Container(:final image) => api.BotEngineText(
      label: 'Container',
      promptLine: 'Commands run in a container.',
      problem: image.trim().isEmpty ? 'Choose a container image.' : null,
    ),
    api.BotEngine_VirtualMachine(:final image) => api.BotEngineText(
      label: 'Virtual machine',
      promptLine: 'Commands run in a virtual machine.',
      problem: image is api.BotVmImage_File && image.path.trim().isEmpty
          ? 'Choose a disk image.'
          : null,
    ),
    api.BotEngine_Remote(:final host, :final user, :final keySecret) =>
      api.BotEngineText(
        label: 'Remote computer',
        promptLine: 'Commands run on another computer over ssh.',
        problem: host.trim().isEmpty || user.trim().isEmpty
            ? 'Add the host and user.'
            : keySecret.isEmpty
            ? 'Choose the ssh key secret.'
            : null,
      ),
  };

  List<api.BotScopeRow>? botScopeRowsValue;
  @override
  List<api.BotScopeRow> botScopeRows(
    api.BotProjects projects,
    List<String> secrets,
    List<api.ProjectChoice> directories,
  ) =>
      botScopeRowsValue ??
      const [
        api.BotScopeRow(
          key: 'commands',
          title: 'Run commands',
          meta: 'Anything it runs',
        ),
        api.BotScopeRow(
          key: 'messages',
          title: 'Post on its own',
          meta: 'Messages its chats without being asked',
        ),
      ];

  List<api.ProjectChoice> botProjectsValue = const [];
  @override
  Future<List<api.ProjectChoice>> botProjects(String machineId) async =>
      botProjectsValue;

  @override
  Future<void> deleteBot(String machineId, String id) async {
    deletedBots.add(id);
    bots = bots.where((bot) => bot.id != id).toList();
  }

  @override
  Future<List<String>> addChatBot(String machineId, int chatId, String botId) async => [botId];

  /// What the bot and group rows show under their names.
  List<api.LatestWords> latest = [];
  @override
  Future<List<api.LatestWords>> latestWords(String machineId) async => latest;

  api.AttentionFeed attention = const api.AttentionFeed(rows: [], count: 0);
  @override
  Future<api.AttentionFeed> attentionList(String machineId) async => attention;

  @override
  Future<api.MachineDetails> machineDetails(String machineId) async =>
      throw StateError('No details for $machineId');

  /// The machine's event stream. Tests add updates to it.
  final machineUpdates = StreamController<api.MachineUpdate>.broadcast();
  @override
  Stream<api.MachineUpdate> watchMachine(String machineId) =>
      machineUpdates.stream;
  @override
  Future<int> chatLastMessage(String machineId, int chatId) async => 17;

  final seenChats = <(String, int, int)>[];
  @override
  Future<void> markChatSeen(String machineId, int chatId, int through) async {
    seenChats.add((machineId, chatId, through));
  }
  @override
  Future<void> editChat(
    String machineId,
    int chatId,
    String expectedTitle,
    int? projectId,
    String? title,
    int lastMessageId,
  ) async {
    chatEdits.add((id: chatId, title: title, lastMessageId: lastMessageId));
  }

  @override
  Future<void> moveChat(
    String machineId,
    int chatId,
    int? projectId,
    int? expectedProjectId,
  ) async {
    chatMoves.add((
      id: chatId,
      projectId: projectId,
      expectedProjectId: expectedProjectId,
    ));
  }

  @override
  Future<api.ChatSummary> forkChat(
    String machineId,
    int chatId,
    int messageId,
  ) async => const api.ChatSummary(id: 22, title: 'Fork', botIds: []);
  @override
  Future<Uint8List?> attachmentPreview(
    String machineId,
    int chatId,
    String id,
    bool expanded,
  ) async => previewBytes;

  @override
  api.GoalIntent? parseGoalCommand(String text) => null;

  @override
  Future<api.ChatGoal> applyChatGoal(
    String machineId,
    int chatId,
    api.GoalIntent intent, {
    int? expectedRevision,
  }) async => throw UnsupportedError('Chat goal not set up for this test');

  @override
  Future<api.ChatHistory> openChat(String machineId, int chatId) async =>
      history ??
      const api.ChatHistory(rows: [], nextBefore: null, activeRun: null);

  List<api.PhoneUsageAccount> resumeAccounts = [];
  api.PhoneUsageLimit? usageRead;
  api.PhoneUsageLimit? usageWrite;
  api.PhoneUsageLimit? usageResume;
  final resetRequests = <(String, int, String, bool)>[];
  final resumeRequests = <(String, int, String, String)>[];

  @override
  Future<api.PhoneUsageLimit> readChatUsageLimit(
    String machineId, int chatId, String runId,
  ) async => usageRead ?? (throw StateError('No usage limit'));

  @override
  Future<api.PhoneUsageLimit> setChatResumeAtReset(
    String machineId, int chatId, String runId, bool on,
  ) async {
    resetRequests.add((machineId, chatId, runId, on));
    return usageWrite ?? (throw StateError('Resume at reset rejected'));
  }

  @override
  Future<List<api.PhoneUsageAccount>> chatUsageAccounts(
    String machineId, int chatId, String runId,
  ) async => resumeAccounts;

  @override
  Future<api.PhoneUsageLimit> resumeChatOnAccount(
    String machineId, int chatId, String runId, String accountId,
  ) async {
    resumeRequests.add((machineId, chatId, runId, accountId));
    return usageResume ?? (throw StateError('Resume rejected'));
  }

  @override
  Future<api.EarlierRows> earlierRows(
    String machineId,
    int chatId,
    int before,
  ) async => const api.EarlierRows(rows: [], nextBefore: null);

  @override
  Future<api.DraftState> loadDraft(String machineId, int chatId) async =>
      api.DraftState(text: draftText, revision: draftRevision);

  @override
  Future<api.DraftState> saveDraft(
    String machineId,
    int chatId,
    int expectedRevision,
    String text,
  ) async {
    saves.add((text: text, expectedRevision: expectedRevision));
    if (failSaves > 0) {
      failSaves--;
      throw StateError('the draft revision moved');
    }
    if (expectedRevision != draftRevision) {
      throw StateError('the draft revision moved');
    }
    draftRevision++;
    draftText = text;
    return api.DraftState(text: text, revision: draftRevision);
  }

  /// The attachment ids each send carried, in send order.
  final List<List<String>> sentAttachments = [];
  final List<String> sentSpeeds = [];
  Completer<void>? sendGate;

  @override
  Future<api.SendOutcome> sendMessage(
    String machineId,
    int chatId,
    String text,
    int draftRevision,
    List<String> attachmentIds,
    String speed, {
    String? botId,
  }) async {
    sentBotIds.add(botId);
    sends.add((text: text, draftRevision: draftRevision));
    sentAttachments.add(attachmentIds);
    sentSpeeds.add(speed);
    await sendGate?.future;
    if (failSends > 0) {
      failSends--;
      throw StateError('the runtime did not confirm the message');
    }
    // Taking the text out of the draft is the submission's effect.
    this.draftRevision++;
    draftText = '';
    return api.SendOutcome(
      runId: 'run-sent',
      draftRevision: this.draftRevision,
      draftConsumed: true,
      reconciled: sendReconciles,
    );
  }

  final queuedSends = <String>[];
  final steers = <String>[];
  bool steerAccepted = true;

  @override
  Future<api.SendOutcome> sendQueuedMessage(
    String machineId,
    int chatId,
    String text,
    List<String> attachmentIds,
    String speed,
    String clientId, {
    String? botId,
  }) async {
    queuedSends.add(text);
    return api.SendOutcome(
      runId: 'queued-$clientId',
      draftRevision: draftRevision,
      draftConsumed: false,
      reconciled: false,
    );
  }

  @override
  Future<String> retryFailedTurn(
    String machineId,
    String request, {
    required bool readOnly,
  }) async => throw UnsupportedError('Retry not set up for this test');

  @override
  Future<bool> steerChat(
    String machineId,
    int chatId,
    String text,
    List<String> attachmentIds,
    String clientId,
  ) async {
    steers.add(text);
    return steerAccepted;
  }

  @override
  Future<void> answerQuestion(
    String machineId,
    int chatId,
    String questionId,
    List<List<int>> selected,
    List<String> other,
  ) async {
    answers.add((questionId: questionId, selected: selected, other: other));
  }

  final dismissedQuestions = <(String, String, String)>[];

  @override
  Future<bool> dismissQuestion(
    String machineId,
    String runId,
    String questionId,
  ) async {
    dismissedQuestions.add((machineId, runId, questionId));
    return true;
  }

  @override
  Future<void> stopRun(String machineId, String runId) async {
    stoppedRuns.add(runId);
  }

  @override
  Stream<api.RunUpdate> watchRun(
    String machineId,
    int chatId,
    String runId,
    int afterSequence,
  ) {
    watchAfter.add(afterSequence);
    _runs = StreamController<api.RunUpdate>();
    return _runs.stream;
  }

  /// The composer's choices and the chat's runtime, as the runtime reports them.
  List<api.AgentChoice> agentChoices = const [];
  List<api.ProviderModels> modelChoices = const [];
  List<api.ProjectChoice> projectChoices = const [];
  api.ChatRuntime? runtime;
  final List<
    ({String agentId, String modelId, String effort, bool modelChanged})
  >
  runtimeSaves = [];
  @override
  final List<api.AccessOption> accessOptions = const [
    api.AccessOption(
      choice: api.AccessChoice.readOnly,
      value: 'read_only',
      title: 'Read only',
      hint: 'Reads the project. Can’t change anything.',
      short: 'Read only',
    ),
    api.AccessOption(
      choice: api.AccessChoice.workspaceWrite,
      value: 'workspace_write',
      title: 'Workspace write',
      hint: 'Edits and runs commands in the project. Can’t change anything outside it.',
      short: 'Project only',
    ),
    api.AccessOption(
      choice: api.AccessChoice.autoReview,
      value: 'auto_review',
      title: 'Auto-review',
      hint: 'Works anywhere on this computer. A reviewer agent blocks risky commands.',
      short: 'Reviewed',
    ),
    api.AccessOption(
      choice: api.AccessChoice.fullAccess,
      value: 'full_access',
      title: 'Full access',
      hint: 'Works anywhere on this computer. Nothing is checked.',
      short: 'Anywhere',
    ),
  ];
  final List<api.AccessChoice> accessSaves = [];

  api.PhoneSubagentBar subagentBar = const api.PhoneSubagentBar(label: '', agents: []);
  @override
  Future<api.PhoneSubagentBar> phoneSubagentBar(
    String machineId, int chatId, int? viewingWorkerChat,
  ) async => subagentBar;
  final List<String> projectOpens = [];

  @override
  Future<List<api.AgentChoice>> agents(String machineId) async => agentChoices;

  @override
  Future<List<api.ProviderModels>> modelMenu(String machineId) async =>
      modelChoices;

  @override
  Future<api.ChatRuntime?> chatRuntime(String machineId, int chatId) async =>
      runtime;

  @override
  Future<String> phoneLoadAccountModelSettings(String machineId, String targetJson) =>
      throw UnimplementedError('phoneLoadAccountModelSettings');

  @override
  Future<String> phoneSaveAccountModelSettings(String machineId, String requestJson) =>
      throw UnimplementedError('phoneSaveAccountModelSettings');

  @override
  Future<String> phoneLoadModelSettingsInheritance(String machineId, String targetJson) =>
      throw UnimplementedError('phoneLoadModelSettingsInheritance');

  /// The page a settings load returns. Tests set it before opening the page.
  api.ModelSettingsPage? modelSettingsPage;
  final List<api.ModelSettingsSave> modelSettingsSaves = [];
  String? modelSettingsSaveError;

  @override
  Future<api.ModelSettingsPage> loadModelSettings(
    String machineId,
    api.PhoneModelSelection_Direct model,
    int? chatId,
  ) async {
    final page = modelSettingsPage;
    if (page == null) throw StateError('No model settings were set.');
    return page;
  }

  @override
  Future<void> saveModelSettings(
    String machineId,
    api.ModelSettingsSave request,
  ) async {
    final error = modelSettingsSaveError;
    if (error != null) throw StateError(error);
    modelSettingsSaves.add(request);
  }

  @override
  Future<void> saveChatRuntime(
    String machineId,
    int chatId, {
    required String agentId,
    required String providerId,
    required String modelId,
    required String effort,
    api.PhoneModelSelection? modelSelection,
  }) async {
    runtimeSaves.add((
      agentId: agentId,
      modelId: modelId,
      effort: effort,
      modelChanged: modelSelection != null,
    ));
    runtime = api.ChatRuntime(
      agentId: agentId,
      providerId: providerId,
      modelId: modelId,
      effort: effort,
      modelSelection: modelSelection ?? runtime?.modelSelection,
      access: runtime?.access ?? api.AccessChoice.workspaceWrite,
    );
  }

  @override
  Future<void> saveChatAccess(
    String machineId,
    int chatId,
    api.AccessChoice access,
  ) async {
    accessSaves.add(access);
    final current = runtime;
    if (current != null) {
      runtime = api.ChatRuntime(
        agentId: current.agentId,
        providerId: current.providerId,
        modelId: current.modelId,
        modelSelection: current.modelSelection,
        effort: current.effort,
        access: access,
      );
    }
  }

  @override
  Future<List<api.ProjectChoice>> projects(String machineId) async =>
      projectChoices;

  @override
  Future<void> openProject(String machineId, int chatId, String value) async {
    projectOpens.add(value);
  }

  @override
  Future<api.ProjectChoice> openProjectDirectory(
    String machineId,
    int? chatId,
    String path,
  ) => throw UnimplementedError();

  /// What the sheet footer and the workspace panel read.
  api.ContextUsage? contextUsageValue;
  bool workspaceReadyValue = false;
  api.DeviceProfileInfo? deviceProfileValue;
  api.AccountStatus? accountValue;
  String? accountError;
  final List<({String machineId, String? currentPassword, String password})>
  ownerPasswordSaves = [];
  String? ownerPasswordError;
  api.AccountsPage? accountsPageValue;
  List<api.UsageRangeChoice> usageRangesValue = [
    api.UsageRangeChoice(days: 1, label: 'Last 24 hours'),
    api.UsageRangeChoice(days: 7, label: 'Last 7 days'),
    api.UsageRangeChoice(days: 30, label: 'Last 30 days'),
  ];
  api.UsageSummary? usageSummaryValue;
  final List<int> usageSummaryDays = [];
  List<api.UsageAccountRow> usageAccountsValue = [];
  api.MemorySettingsView? memorySettingsValue;
  String memoryFileValue = '';
  List<api.DeviceRow> pairedDevicesValue = [];
  api.PairingOfferView? pairingOfferValue;
  final List<String> defaultChanges = [];
  final List<String> forgotten = [];
  final List<String> revokedDevices = [];
  api.DiagnosticsView? diagnosticsValue;
  List<api.PhoneExtensionView> extensionsValue = [];
  List<api.PhoneMcpServer> mcpValue = [];
  List<api.ConnectorRow> connectorsValue = [];
  List<api.SecretRow> secretsValue = [];
  List<api.SavedFileRow> savedFilesValue = [];
  @override
  Future<api.SavedFilePage> savedFiles(
    String machineId,
    String directoryId,
    String? after,
  ) async => api.SavedFilePage(directoryId: directoryId, rows: savedFilesValue);

  @override
  Future<api.AttachmentInfo> attachSavedFile(
    String machineId,
    int chatId,
    int expectedRevision,
    String directoryId,
    String id, {
    required bool copyToChat,
  }) async => throw UnsupportedError('Saved attach not set up for this test');

  @override
  Future<String> retireSavedFile(
    String machineId,
    String directoryId,
    String id,
  ) async =>
      throw UnsupportedError('Saved retirement not set up for this test');

  @override
  Future<Uint8List?> savedFilePreview(
    String machineId,
    String directoryId,
    String id,
    bool expanded,
  ) async => throw UnsupportedError('Saved preview not set up for this test');

  @override
  Future<api.AttachmentChunk> savedFileChunk(
    String machineId,
    String directoryId,
    String id,
    BigInt offset,
  ) async => throw UnsupportedError('Saved read not set up for this test');

  @override
  Future<api.PhoneResetView> inspectReset(
    String machineId,
    String providerId,
    String accountId,
  ) async => throw UnsupportedError('Reset not set up for this test');
  @override
  Future<api.PhoneResetView> redeemReset(
    String machineId,
    String providerId,
    String accountId,
    BigInt expectedQuotaRevision,
  ) async => throw UnsupportedError('Reset not set up for this test');
  @override
  Future<api.PhoneResetView> checkReset(
    String machineId,
    String providerId,
    String accountId,
    String operationId,
    BigInt quotaRevision,
  ) async => throw UnsupportedError('Reset not set up for this test');
  @override
  Future<api.PhoneResetView> refreshResetQuota(
    String machineId,
    String providerId,
    String accountId,
  ) async => throw UnsupportedError('Reset not set up for this test');
  List<api.ScheduleRow> schedulesValue = [];
  List<api.PhoneSkillCopy> skillsValue = [];
  final List<({String id, int revision, bool paused})> pauseChanges = [];
  final List<String> removedSchedules = [];
  final List<({String name, bool enabled})> skillChanges = [];
  int diagnosticsCalls = 0;
  List<api.PoolRow> poolsValue = [];
  List<api.AgentRow> agentsValue = [];
  List<api.ToolRuleRow> toolRulesValue = [];
  List<api.ToolRuleChoice> toolRuleChoicesValue = [];
  bool internetValue = true;
  Future<void> Function(bool)? onSetInternet;
  String? toolRuleError;
  final List<({String tool, bool enabled, bool granted, api.PhoneRule choice})>
  toolRuleChanges = [];
  List<api.ProviderChoice> apiKeyProvidersValue = [];
  String? accountActionError;
  final List<
    ({
      String machineId,
      String providerId,
      String accountId,
      String label,
      bool enabled,
      int revision,
    })
  >
  accountChanges = [];
  final List<
    ({String machineId, String providerId, String label, String credential})
  >
  connections = [];
  final List<({String machineId, String providerId, String accountId})>
  removals = [];
  api.DevicePreferences devicePreferencesValue = api.DevicePreferences(
    developerMode: false,
    showStats: false,
    showContextInjection: false,
    theme: api.PhoneTheme.system,
    scale: 100,
    codeSize: 12,
    motion: api.PhoneMotion.system,
    toolCalls: api.PhoneToolCallView.minimal,
    thinking: api.PhoneThinkingView.full,
    expandReasoning: false,
    confirmDelete: true,
    chatWidth: api.PhoneChatWidth.reading,
    codemodeCalls: api.PhoneCodemodeCallView.tools,
    sendShortcut: api.PhoneSendShortcut.controlEnter,
    clipboardCopy: true,
    startupDestination: api.PhoneStartupDestination.lastChat,
  );
  final List<String> deviceNameSaves = [];
  final List<api.DevicePreferences> devicePreferencesSaves = [];
  bool deviceNameSaveFails = false;
  bool devicePreferencesSaveFails = false;

  @override
  Future<api.ContextUsage?> contextUsage(String machineId, int chatId) async =>
      contextUsageValue;

  @override
  Future<bool> workspaceReady(String machineId, int chatId) async =>
      workspaceReadyValue;

  @override
  Future<api.DeviceProfileInfo?> deviceProfile() async => deviceProfileValue;

  @override
  Future<api.DeviceProfileInfo> saveDeviceName(String name) async {
    if (deviceNameSaveFails) throw StateError('save refused');
    deviceNameSaves.add(name);
    return deviceProfileValue = api.DeviceProfileInfo(name: name, pending: 0);
  }

  @override
  Future<api.AccountStatus> accountStatus(String machineId) async {
    final error = accountError;
    if (error != null) throw StateError(error);
    return accountValue ??
        api.AccountStatus(username: null, hasPassword: false);
  }

  @override
  Future<void> saveOwnerPassword({
    required String machineId,
    String? currentPassword,
    required String password,
    required String repeat,
  }) async {
    final error = ownerPasswordError;
    if (error != null) throw StateError(error);
    ownerPasswordSaves.add((
      machineId: machineId,
      currentPassword: currentPassword,
      password: password,
    ));
  }

  @override
  Future<String> notificationPage(String machineId, BigInt? after) async =>
      jsonEncode({
        'runtime_id': machineId,
        'baseline': 0,
        'next': after?.toInt() ?? 0,
        'more': false,
        'events': [],
      });

  @override
  Future<String> shortcutSettings() async =>
      jsonEncode({'overrides': shortcutOverrides, 'rows': shortcutRows});

  Map<String, dynamic> shortcutOverrides = {};
  final List<Map<String, dynamic>> shortcutRows = [
    for (final spec in [
      ('app.commands.open', 'Open commands', 'Ctrl+Shift+P'),
      ('app.chat.new', 'New chat', 'Ctrl+Shift+O'),
      ('app.sidebar.toggle', 'Toggle sidebar', 'Ctrl+B'),
      ('app.settings.open', 'Settings', 'Ctrl+,'),
      ('app.shortcuts.show', 'Show shortcuts', 'Ctrl+/'),
      ('app.surface.close', 'Close top surface', 'Esc'),
      ('app.chat.search', 'Search chats', 'Ctrl+F'),
      ('app.project.search', 'Search projects', 'Ctrl+Shift+F'),
      ('app.run.stop', 'Stop generating', 'Esc'),
      ('app.composer.focus', 'Focus composer', 'Ctrl+Shift+L'),
      ('app.runtime.model.select', 'Select model', 'Ctrl+Shift+M'),
      ('app.runtime.mainAgent.select', 'Select main agent', 'Ctrl+Shift+A'),
      ('app.runtime.thinking.select', 'Select thinking', 'Ctrl+Shift+T'),
      ('app.tools.expand', 'Expand tool results', 'Ctrl+O'),
      ('app.reasoning.toggle', 'Toggle reasoning', 'Ctrl+T'),
      ('app.message.copyLastFinal', 'Copy last response', 'Ctrl+Shift+C'),
    ])
      {
        'id': spec.$1,
        'title': spec.$2,
        'description': spec.$2,
        'labels': [spec.$3],
        'chords': [
          {
            'key': spec.$3.split('+').last.toLowerCase(),
            'control': spec.$3.contains('Ctrl'),
            'shift': spec.$3.contains('Shift'),
            'alt': false,
            'meta': false,
          },
        ],
        'editable': !['app.surface.close', 'app.run.stop'].contains(spec.$1),
        'custom': false,
        'always': [
          'app.commands.open',
          'app.chat.new',
          'app.sidebar.toggle',
          'app.settings.open',
        ].contains(spec.$1),
      },
  ];

  @override
  Future<String> saveShortcutSettings(String overrides) async {
    shortcutOverrides = jsonDecode(overrides) as Map<String, dynamic>;
    for (final row in shortcutRows) {
      final chords = shortcutOverrides[row['id']] as List?;
      row['custom'] = chords != null;
      if (chords != null) {
        row['chords'] = chords;
        row['labels'] = [
          for (final chord in chords)
            [
              if (chord['control'] == true) 'Ctrl',
              if (chord['alt'] == true) 'Alt',
              if (chord['shift'] == true) 'Shift',
              if (chord['meta'] == true) 'Command',
              (chord['key'] as String).toUpperCase(),
            ].join('+'),
        ];
      }
    }
    return shortcutSettings();
  }

  List<Map<String, dynamic>> hooks = [];
  final List<Map<String, dynamic>> hookSaves = [];
  int _hookId = 0;
  @override
  Future<String> hooksList(String machineId) async => jsonEncode(hooks);
  @override
  Future<String> hookIdentity(String machineId) async => 'hook-${++_hookId}';
  @override
  Future<String> saveHook(String machineId, String request) async {
    final value = jsonDecode(request) as Map<String, dynamic>;
    hookSaves.add(value);
    final row = <String, dynamic>{
      'id': value['id'],
      'revision': (value['expected_revision'] as int) + 1,
      'enabled': hooks.any(
        (r) => r['id'] == value['id'] && r['enabled'] == true,
      ),
      'draft': value['draft'],
    };
    hooks.removeWhere((r) => r['id'] == row['id']);
    hooks.add(row);
    return jsonEncode(row);
  }

  @override
  Future<String> enableHook(String machineId, String request) async {
    final value = jsonDecode(request) as Map<String, dynamic>;
    final row = hooks.firstWhere((r) => r['id'] == value['id']);
    row['enabled'] = value['enabled'];
    row['revision'] = (row['revision'] as int) + 1;
    return jsonEncode(row);
  }

  @override
  Future<String> deleteHook(String machineId, String request) async {
    final value = jsonDecode(request);
    hooks.removeWhere((r) => r['id'] == value['id']);
    return 'null';
  }

  @override
  Future<String> duplicateHook(String machineId, String request) async {
    final value = jsonDecode(request);
    final source = hooks.firstWhere((r) => r['id'] == value['source_id']);
    final row = <String, dynamic>{
      ...source,
      'id': value['new_id'],
      'revision': 1,
      'enabled': false,
    };
    hooks.add(row);
    return jsonEncode(row);
  }

  @override
  Future<String> importHooks(String machineId, String request) async {
    final value = jsonDecode(request);
    final rows = <dynamic>[];
    for (final definition in value['definitions'] as List) {
      rows.add(jsonDecode(await saveHook(machineId, jsonEncode(definition))));
    }
    return jsonEncode(rows);
  }

  @override
  Future<String> hookActivity(String machineId, String request) async =>
      '{"invocations":[],"next_before":null}';
  @override
  Future<String> previewHookTest(
    String machineId,
    String id,
    int revision,
  ) async => jsonEncode({
    'definition': hooks.firstWhere((r) => r['id'] == id),
    'support': {'available': true, 'reason': 'Available'},
    'consequence': 'Run the saved action on this machine.',
  });
  @override
  Future<String> testHook(String machineId, String request) async =>
      '{"allowed":true,"invocations":[],"explanation":"Test completed"}';

  @override
  Future<api.DevicePreferences> devicePreferences() async =>
      devicePreferencesValue;

  @override
  Future<api.AccountsPage> providerAccountsPage(String machineId) async =>
      accountsPageValue ?? api.AccountsPage(accounts: []);

  @override
  Future<List<api.ProviderChoice>> apiKeyProviders() async =>
      apiKeyProvidersValue;

  @override
  Future<String> newProviderOperationId() async => throw UnimplementedError();

  @override
  Future<String> providerAccountUsage({
    required String machineId,
    required String providerId,
    required String accountId,
  }) async => throw UnimplementedError();

  @override
  Future<api.ProviderAccountRow> renameProviderAccount({
    required String machineId,
    required api.ProviderAccountTarget target,
    required String operationId,
    required String label,
    required bool enabled,
  }) async => throw UnimplementedError();

  @override
  Future<api.ProviderAccountRow> replaceProviderKey({
    required String machineId,
    required api.ProviderAccountTarget target,
    required String operationId,
    required String label,
    required String credential,
  }) async => throw UnimplementedError();

  @override
  Future<api.ProviderRefresh> refreshProviderAccount({
    required String machineId,
    required api.ProviderAccountTarget target,
    required String operationId,
  }) async => throw UnimplementedError();

  @override
  Future<api.ProviderOperations> pendingProviderOperations(
    String machineId,
  ) async => throw UnimplementedError();

  @override
  Future<api.ProviderOperation> providerOperationStatus({
    required String machineId,
    required String providerId,
    required String? accountId,
    required api.ProviderOperationKind kind,
    required String operationId,
  }) async => throw UnimplementedError();

  @override
  Future<List<api.ProviderSignInMethod>> providerSignInMethods() async =>
      throw UnimplementedError();

  @override
  Future<api.ProviderSignInAttempt> startProviderSignIn({
    required String machineId,
    required api.ProviderSignInIntent intent,
  }) async => throw UnimplementedError();

  @override
  Future<api.ProviderSignInAttempt> providerSignInStatus({
    required String machineId,
    required api.ProviderSignInIntent intent,
  }) async => throw UnimplementedError();

  @override
  Future<void> submitProviderSignInRedirect({
    required String machineId,
    required api.ProviderSignInIntent intent,
    required String redirectUrl,
  }) async => throw UnimplementedError();

  @override
  Future<void> setProviderAccountEnabled({
    required String machineId,
    required String providerId,
    required String accountId,
    required String label,
    required bool enabled,
    required int revision,
  }) async {
    final error = accountActionError;
    if (error != null) throw StateError(error);
    accountChanges.add((
      machineId: machineId,
      providerId: providerId,
      accountId: accountId,
      label: label,
      enabled: enabled,
      revision: revision,
    ));
  }

  @override
  Future<void> connectApiKeyAccount({
    required String machineId,
    required String providerId,
    required String label,
    required String credential,
  }) async {
    final error = accountActionError;
    if (error != null) throw StateError(error);
    connections.add((
      machineId: machineId,
      providerId: providerId,
      label: label,
      credential: credential,
    ));
  }

  @override
  Future<void> deleteProviderAccount({
    required String machineId,
    required String providerId,
    required String accountId,
  }) async {
    final error = accountActionError;
    if (error != null) throw StateError(error);
    removals.add((
      machineId: machineId,
      providerId: providerId,
      accountId: accountId,
    ));
  }

  @override
  Future<List<api.PoolRow>> poolRows(String machineId) async => poolsValue;

  @override
  Future<List<api.BotPoolChoice>> botPoolChoices(String machineId) async => [];

  @override
  Future<List<api.AgentRow>> agentRows(String machineId) async => agentsValue;

  @override
  Future<List<api.ToolRuleRow>> toolRules(String machineId) async =>
      toolRulesValue;

  @override
  Future<List<api.ToolRuleChoice>> toolRuleChoices(String machineId) async =>
      toolRuleChoicesValue;

  @override
  Future<bool> internet(String machineId) async => internetValue;

  @override
  Future<void> setInternet(String machineId, bool enabled) async {
    await onSetInternet?.call(enabled);
    internetValue = enabled;
  }

  @override
  Future<void> updateToolRule({
    required String machineId,
    required String tool,
    required bool enabled,
    required bool granted,
    required api.PhoneRule choice,
  }) async {
    final error = toolRuleError;
    if (error != null) throw StateError(error);
    toolRuleChanges.add((
      tool: tool,
      enabled: enabled,
      granted: granted,
      choice: choice,
    ));
    final next = api.ToolRuleRow(
      tool: tool,
      enabled: enabled,
      granted: granted,
      rule: choice,
    );
    toolRulesValue = [
      for (final row in toolRulesValue) row.tool == tool ? next : row,
      if (!toolRulesValue.any((row) => row.tool == tool)) next,
    ];
  }

  @override
  Future<List<api.UsageRangeChoice>> usageRanges() async => usageRangesValue;

  final usageQueries =
      <({String machineId, int days, String? providerId, String search})>[];

  @override
  Future<api.PhoneUsageRequestPage> usageRequests(
    String machineId,
    api.PhoneUsageQuery query,
  ) async => throw UnimplementedError();

  @override
  Future<api.PhoneUsageRequest> usageRequest(
    String machineId,
    api.PhoneUsageQuery query,
    api.UsageCursor selected,
  ) async => throw UnimplementedError();

  @override
  Future<api.PhoneUsageExport> exportUsageReport(
    String machineId,
    api.PhoneUsageQuery query,
    api.UsageExportFormat format,
  ) async => throw UnimplementedError();

  @override
  Future<api.PhoneUsageReport> usageReport(
    String machineId,
    api.PhoneUsageQuery query,
  ) async => throw UnimplementedError();

  @override
  Future<api.UsageSummary> usageSummary({
    required String machineId,
    required int days,
    String? providerId,
    String search = '',
  }) async {
    usageSummaryDays.add(days);
    usageQueries.add((
      machineId: machineId,
      days: days,
      providerId: providerId,
      search: search,
    ));
    return usageSummaryValue ??
        api.UsageSummary(
          requests: 0,
          succeeded: 0,
          failed: 0,
          inputTokens: null,
          outputTokens: null,
          costs: [],
          buckets: [],
          providers: [],
          truncated: false,
        );
  }

  @override
  Future<List<api.UsageAccountRow>> usageAccounts(String machineId) async =>
      usageAccountsValue;

  bool failMemoryRead = false;

  @override
  Future<api.MemorySettingsView> memorySettings(String machineId) async {
    if (failMemoryRead) throw StateError('Read failed.');
    return memorySettingsValue ??
        api.MemorySettingsView(
          revision: 1,
          mode: 'off',
          modeLabel: 'Off',
          modeHelp: 'Nothing is saved or remembered.',
          budgetTokens: 2048,
        );
  }

  final memoryQueries =
      <({String machineId, int chatId, String query, String? after})>[];
  api.SavedMemoriesPage memoriesPage = const api.SavedMemoriesPage(
    records: [],
    more: false,
  );
  bool failMemories = false;

  @override
  Future<api.SavedMemoriesPage> savedMemories({
    required String machineId,
    required int chatId,
    required String query,
    String? after,
  }) async {
    memoryQueries.add((
      machineId: machineId,
      chatId: chatId,
      query: query,
      after: after,
    ));
    if (failMemories) throw StateError('Could not load memories.');
    return memoriesPage;
  }

  final savedMemoryChanges =
      <
        ({
          String machineId,
          int chatId,
          api.SavedMemoryRow record,
          String title,
          String content,
          bool delete,
        })
      >[];
  String? savedMemoryError;

  @override
  Future<void> saveSavedMemory({
    required String machineId,
    required int chatId,
    required api.SavedMemoryRow record,
    required String title,
    required String content,
    bool delete = false,
  }) async {
    savedMemoryChanges.add((
      machineId: machineId,
      chatId: chatId,
      record: record,
      title: title,
      content: content,
      delete: delete,
    ));
    if (savedMemoryError != null) throw StateError(savedMemoryError!);
  }

  @override
  Future<String> memoryFile(String machineId) async => memoryFileValue;

  api.InstructionsView instructions = const api.InstructionsView(
    revision: 1,
    text: '',
  );
  bool failInstructions = false;

  @override
  Future<api.InstructionsView> loadInstructions(String machineId) async =>
      instructions;

  @override
  Future<void> saveInstructions(
    String machineId,
    int revision,
    String text,
  ) async {
    if (failInstructions || revision != instructions.revision) {
      throw StateError('These settings changed.');
    }
    instructions = api.InstructionsView(revision: revision + 1, text: text);
  }

  @override
  Future<void> saveMemoryFile(
    String machineId,
    String expected,
    String text,
  ) async {
    if (expected != memoryFileValue) {
      throw StateError('The memory file changed.');
    }
    memoryFileValue = text;
  }

  final memorySaves = <api.MemorySettingsView>[];
  bool failMemorySave = false;

  @override
  Future<void> saveMemorySettings(
    String machineId,
    api.MemorySettingsView request,
  ) async {
    if (failMemorySave) throw StateError('These settings changed.');
    memorySaves.add(request);
    memorySettingsValue = api.MemorySettingsView(
      revision: request.revision + 1,
      mode: request.mode,
      modeLabel: request.modeLabel,
      modeHelp: request.modeHelp,
      budgetTokens: request.budgetTokens,
    );
  }

  api.AgentEditor agentEditor = const api.AgentEditor(
    modelReadiness: api.AgentModelReadiness.notSelected,
    revision: 1,
    id: '',
    name: '',
    main: false,
    subagent: true,
    description: '',
    provider: '',
    model: '',
    thinking: '',
    instructions: '',
    icon: 'agent',
  );
  final agentEdits = <api.AgentEditor>[];
  bool failAgentSave = false;

  @override
  Future<api.AgentEditor> loadAgentEditor(String machineId, String id) async =>
      agentEditor;

  @override
  Future<void> saveAgentEditor(
    String machineId,
    api.AgentEditor request, {
    bool delete = false,
  }) async {
    if (failAgentSave) throw StateError('These settings changed.');
    agentEdits.add(request);
  }

  final duplicatedAgents = <(String, String, int)>[];

  @override
  Future<void> duplicateAgent(String machineId, String id, int revision) async {
    if (failAgentSave) throw StateError('These settings changed.');
    duplicatedAgents.add((machineId, id, revision));
  }

  api.MediaPreferences mediaPreferences = const api.MediaPreferences(
    revision: 1,
    selections: ['', '', '', '', ''],
    choices: [],
    partial: false,
    allowProviderUpload: false,
    allowMicrophone: false,
    captureLimitSeconds: 60,
    autoplaySpeech: false,
  );
  final mediaSaves = <api.MediaPreferences>[];
  bool failMediaSave = false;

  @override
  Future<String> transcribeRecording(
    String machineId,
    int chatId,
    Uint8List bytes,
  ) async => 'Dictated text';

  @override
  Future<api.MediaPreferences> loadMediaPreferences(String machineId) async =>
      mediaPreferences;

  @override
  Future<int> saveMediaPreferences(
    String machineId,
    api.MediaPreferences request,
  ) async {
    if (failMediaSave) throw StateError('These settings changed.');
    mediaSaves.add(request);
    mediaPreferences = request;
    return request.revision + 1;
  }

  @override
  Future<void> setDefaultMachine(String machineId) async {
    defaultChanges.add(machineId);
    for (var i = 0; i < machines.length; i++) {
      final machine = machines[i];
      machines[i] = api.MachineSummary(
        id: machine.id,
        label: machine.label,
        isDefault: machine.id == machineId,
      );
    }
  }

  @override
  Future<void> clearDefaultMachine() async {
    for (var i = 0; i < machines.length; i++) {
      final machine = machines[i];
      machines[i] = api.MachineSummary(
        id: machine.id,
        label: machine.label,
        isDefault: false,
      );
    }
  }

  @override
  Future<void> forgetMachine(String machineId) async {
    forgotten.add(machineId);
    machines.removeWhere((machine) => machine.id == machineId);
  }

  @override
  Future<List<api.DeviceRow>> pairedDevices(String machineId) async =>
      pairedDevicesValue;

  @override
  Future<bool> revokeDevice({
    required String machineId,
    required String deviceId,
  }) async {
    revokedDevices.add(deviceId);
    pairedDevicesValue = pairedDevicesValue
        .where((device) => device.id != deviceId)
        .toList();
    return true;
  }

  @override
  Future<api.PairingOfferView> createPairingOffer(String machineId) async =>
      pairingOfferValue ??
      api.PairingOfferView(ticket: 'ticket-for-tests', expiresAt: 0);

  @override
  Future<api.DiagnosticsView> diagnostics(String machineId) async {
    diagnosticsCalls++;
    return diagnosticsValue ??
        api.DiagnosticsView(
          signedInAs: null,
          runtimeId: '',
          endpointId: '',
          address: '',
          protocolVersion: 0,
        );
  }

  @override
  Future<List<api.ScheduleRow>> schedulesList(String machineId) async =>
      schedulesValue;

  @override
  Future<void> setSchedulePaused({
    required String machineId,
    required String id,
    required int revision,
    required bool paused,
  }) async {
    pauseChanges.add((id: id, revision: revision, paused: paused));
  }

  @override
  Future<void> removeSchedule({
    required String machineId,
    required String id,
    required int revision,
  }) async {
    removedSchedules.add(id);
  }

  String skillPreviews = '[]';
  String? previewSource;
  final List<String> installedSkills = [];
  final List<String> installedExtensions = [];
  final List<String> savedMcpServers = [];
  final List<String> savedConnectors = [];
  final List<String> savedPools = [];
  final List<String> savedSchedules = [];
  final List<String> savedDefaults = [];
  final List<String> providerToolChanges = [];
  bool settingsSaveFails = false;
  String providerToolsValue = '[]';
  String defaultsValue = '{"revision":1,"selection":null}';
  String poolFormValue =
      '{"draft":{"slug":"","label":"","description":"","paused":false,"members":[],"aliases":[],"strategy":"quota_aware","max_alternates":1,"queue_deadline_seconds":30,"limits":{"concurrent_operations":4,"physical_attempts":null,"reserved_tokens":null},"reset_policy":"manual_only"},"accounts":[],"pools":[]}';
  Future<void> _settingsSave(List<String> saved, String request) async {
    if (settingsSaveFails) throw StateError('Save failed');
    saved.add(request);
  }

  @override
  Future<String> previewSkills(String machineId, String source) async {
    previewSource = source;
    return skillPreviews;
  }

  @override
  Future<void> installSkill(String machineId, String request) =>
      _settingsSave(installedSkills, request);
  @override
  Future<void> installExtension(String machineId, String request) =>
      _settingsSave(installedExtensions, request);
  @override
  Future<api.PhoneMcpServer> saveMcpServer(
    String machineId,
    String request,
  ) async {
    await _settingsSave(savedMcpServers, request);
    final definition = (jsonDecode(request) as Map)['definition'] as Map;
    return api.PhoneMcpServer(
      reference: api.PhoneMcpRef(id: definition['id'] as String, revision: 1),
      name: definition['label'] as String,
      definition: jsonEncode(definition),
      enabled: false,
      tools: const [],
      grantedTools: const [],
      discovery: '',
    );
  }

  @override
  Future<api.PhoneConnectorDetail> saveConnector(
    String machineId,
    String request,
  ) async {
    await _settingsSave(savedConnectors, request);
    final body = jsonDecode(request) as Map<String, dynamic>;
    final draft = body['draft'] as Map<String, dynamic>;
    return api.PhoneConnectorDetail(
      id: (body['id'] as String?) ?? 'connector-test',
      revision: ((body['expected_revision'] as int?) ?? 0) + 1,
      draft: jsonEncode(draft),
      botId: draft['bot_id'] as String,
      bindingRevision: 0,
      credentialConfigured: true,
      status: 'Saved',
      explanation: '',
    );
  }

  @override
  Future<api.PhoneConnectorDetail> connectorDetail(
    String machineId,
    String connectionId,
  ) async => throw UnimplementedError();

  @override
  Future<api.PhoneConnectorDelivery> testConnectorMessage(
    String machineId,
    api.PhoneConnectorTest request,
  ) async => throw UnimplementedError();

  @override
  Future<api.PhoneConnectorActivityPage> connectorActivity(
    String machineId,
    String connectionId,
    int after,
    int limit,
  ) async => throw UnimplementedError();

  @override
  Future<api.PhoneSenderGrantPage> connectorSenderGrants(
    String machineId,
    String connectionId,
    String? after,
    int limit,
  ) async => throw UnimplementedError();

  @override
  Future<api.PhoneSenderGrantReceipt> saveConnectorSenderGrant(
    String machineId,
    String request,
  ) async => throw UnimplementedError();

  @override
  Future<void> revokeConnectorSenderGrant(
    String machineId,
    String grantId,
    int expectedRevision,
    bool confirmed,
  ) async => throw UnimplementedError();
  @override
  Future<String> providerTools(String machineId) async => providerToolsValue;
  @override
  Future<void> updateProviderTool(String machineId, String request) =>
      _settingsSave(providerToolChanges, request);
  @override
  Future<String> poolForm(String machineId) async => poolFormValue;
  @override
  Future<void> savePool(String machineId, String request) =>
      _settingsSave(savedPools, request);
  @override
  Future<String> machineDefaults(String machineId) async => defaultsValue;
  @override
  Future<void> saveMachineDefaults(String machineId, String request) =>
      _settingsSave(savedDefaults, request);
  @override
  Future<String> newScheduleId(String machineId) async =>
      '11111111-1111-4111-8111-111111111111';
  @override
  Future<void> saveSchedule(String machineId, String request) =>
      _settingsSave(savedSchedules, request);
  @override
  Future<String> resolveScheduleTime(String machineId, String request) async =>
      '{"at":2000000000}';

  @override
  Future<api.PhoneSkillPage> skillsList(
    String machineId, {
    api.PhoneSkillListingScope scope =
        const api.PhoneSkillListingScope.personal(),
    int limit = 100,
    String? cursor,
  }) async => api.PhoneSkillPage(entries: skillsValue);

  @override
  Future<void> updateSkill(
    String machineId,
    api.PhoneSkillTarget target,
  ) async => throw UnimplementedError();

  @override
  Future<void> removeSkill(
    String machineId,
    api.PhoneSkillTarget target,
  ) async => throw UnimplementedError();

  @override
  Future<void> transferSkill(
    String machineId,
    api.PhoneSkillTarget source,
    api.PhoneSkillTarget destination, {
    required bool removeOriginal,
  }) async => throw UnimplementedError();

  @override
  Future<void> setSkillEnabled({
    required String machineId,
    required String name,
    required bool enabled,
  }) async {
    skillChanges.add((name: name, enabled: enabled));
  }

  @override
  Future<api.PhoneExtensionPage> extensionsList(
    String machineId, {
    String? after,
  }) async => api.PhoneExtensionPage(items: extensionsValue);

  @override
  Future<api.PhoneExtensionView> configureExtension(
    String machineId,
    api.PhoneExtensionRef reference, {
    required bool enabled,
    required List<String> grantedTools,
    required bool instructionsGranted,
  }) async => throw UnimplementedError();

  @override
  Future<api.PhoneExtensionVersionPage> extensionVersions(
    String machineId,
    api.PhoneExtensionRef reference, {
    int? before,
  }) async => throw UnimplementedError();

  @override
  Future<api.PhoneExtensionView> rollbackExtension(
    String machineId,
    api.PhoneExtensionRef reference,
    int versionRevision,
  ) async => throw UnimplementedError();

  @override
  Future<void> uninstallExtension(
    String machineId,
    api.PhoneExtensionRef reference,
  ) async => throw UnimplementedError();

  @override
  Future<api.PhoneMcpPage> mcpList(String machineId, {String? after}) async =>
      api.PhoneMcpPage(items: mcpValue);

  @override
  Future<api.PhoneMcpServer> configureMcpServer(
    String machineId,
    api.PhoneMcpRef reference, {
    required bool enabled,
    required List<String> grantedTools,
  }) async => throw UnimplementedError();

  @override
  Future<api.PhoneMcpServer> discoverMcpTools(
    String machineId,
    api.PhoneMcpRef reference,
    String operationId,
  ) async => throw UnimplementedError();

  @override
  Future<api.PhoneMcpDiscovery> inspectMcpDiscovery(
    String machineId,
    api.PhoneMcpRef reference,
    String operationId,
  ) async => throw UnimplementedError();

  @override
  Future<void> removeMcpServer(
    String machineId,
    api.PhoneMcpRef reference,
  ) async => throw UnimplementedError();

  @override
  Future<String> secretAudit(
    String machineId,
    String id, {
    int? before,
  }) async => throw UnimplementedError();

  @override
  Future<String> secretConsumerCandidates(
    String machineId, {
    String? projectDirectoryId,
    String? after,
  }) async => throw UnimplementedError();

  @override
  Future<api.SecretRow> saveSecretConsumers(
    String machineId,
    api.SecretRow selected,
    String consumers,
  ) async => throw UnimplementedError();

  @override
  Future<List<api.ConnectorRow>> connectorsList(String machineId) async =>
      connectorsValue;

  @override
  Future<List<api.SecretRow>> secretsList(String machineId) async =>
      secretsValue;

  final List<int> projectSecretReads = [];
  @override
  Future<List<api.SecretRow>> projectSecrets(
    String machineId,
    int projectId,
  ) async {
    projectSecretReads.add(projectId);
    return secretsValue;
  }

  String diagnosticsBundleValue =
      '{"runtime_version":"0.1.0","observed_at":"2026-11-03","checks":[{"name":"Storage","state":"ready","explanation":"SQLite is available"}],"events":[],"exclusions":["Messages are left out"],"protected_backup_support":"Protected backups are not available"}';
  int diagnosticsBundleCalls = 0;
  @override
  Future<String> diagnosticsBundle(String machineId) async {
    diagnosticsBundleCalls++;
    return diagnosticsBundleValue;
  }

  final List<int> networkChecks = [];
  @override
  Future<String> checkNetworkSettings(String machineId, int revision) async {
    networkChecks.add(revision);
    return '{"revision":$revision,"explanation":"Configuration checked"}';
  }

  String editorSettingsValue =
      '{"revision":1,"preferences":{"editor":{"vim_mode":false,"external_editor":null,"shell":null,"language_servers":[],"code_tools":false,"format_after_edits":false}}}';
  final List<String> editorSaves = [];
  bool editorSaveFails = false;
  @override
  Future<String> editorSettings(String machineId) async => editorSettingsValue;
  @override
  Future<String> saveEditorSettings(
    String machineId,
    String configuration,
  ) async {
    if (editorSaveFails) throw StateError('Settings changed elsewhere.');
    editorSaves.add(configuration);
    return editorSettingsValue = configuration;
  }

  String networkSettingsValue =
      '{"revision":3,"configuration":{"default_egress":{"kind":"inherit"},"proxies":[],"overrides":[]},"applicability":[]}';
  String networkTargetsValue = '[]';
  final List<String> networkSaves = [];
  bool networkSaveFails = false;
  @override
  Future<String> networkSettings(String machineId) async =>
      networkSettingsValue;
  @override
  Future<String> networkTargets(String machineId) async => networkTargetsValue;
  @override
  Future<String> saveNetworkSettings(String machineId, String request) async {
    if (networkSaveFails) {
      throw StateError('Network settings changed elsewhere.');
    }
    networkSaves.add(request);
    final value = jsonDecode(request);
    return networkSettingsValue = jsonEncode({
      'revision': (value['expected_revision'] as int) + 1,
      'configuration': value['configuration'],
      'applicability': <dynamic>[],
    });
  }

  String backupBotsValue = '[{"id":"bot-one","name":"My bot"}]';
  String backupExportValue =
      '{"format_version":1,"data":{"agent_profiles":[]}}';
  final List<String> backupExports = [];
  final List<String> backupPreviews = [];
  final List<String> backupImports = [];
  bool backupImportFails = false;
  @override
  Future<String> backupBots(String machineId) async => backupBotsValue;
  @override
  Future<String> exportBackup(String machineId, String request) async {
    backupExports.add(request);
    return backupExportValue;
  }

  @override
  Future<String> previewBackupImport(String machineId, String request) async {
    backupPreviews.add(request);
    return '{"id":"preview-one","revision":7,"items":2,"messages":0,"collisions":[],"can_apply":true,"preservation":["Existing drafts are kept."]}';
  }

  @override
  Future<String> applyBackupImport(String machineId, String request) async {
    backupImports.add(request);
    if (backupImportFails) throw StateError('Connection lost.');
    final sent = jsonDecode(request) as Map<String, dynamic>;
    return jsonEncode({
      'preview_id': 'preview-one',
      'expected_revision': 7,
      'decisions': sent['decisions'],
      'outcome': 'applied',
      'verified': true,
    });
  }

  String updateSettingsValue =
      '{"runtime_id":"server-one","revision":7,"daemon":{"version":"0.1.0","build_id":"build-one","source_revision":"source-one","target":"linux","installed_at":null},"update_support":{"state":"manual","reason":"Managed by whoever installed Kanto"}}';
  String updateCheckValue = '{"state":"current","checked_at":"2026-11-03"}';
  String updatePreviewValue =
      '{"expected_revision":7,"candidate_id":"candidate-one","preview_id":"preview-one","impact":{"explanation":"Server restarts; the Kanto app reconnects"},"can_apply":true,"blocked_reason":null}';
  String updateOutcomeValue = '{"state":"accepted","operation_id":"unused"}';
  final List<int> updateChecks = [];
  final List<(int, String)> updatePreviews = [];
  final List<String> updateApplies = [];
  final List<String> updateStatusChecks = [];
  bool updateApplyFails = false;

  @override
  Future<String> updateSettings(String machineId) async => updateSettingsValue;
  @override
  Future<String> serverLicences(String machineId) async =>
      '{"build_id":"build-one","complete":false,"notices":[{"package":"Test package","version":"1","expression":"MIT","notice":"Exact notice Ω\\r\\n"}]}';
  @override
  Future<String> checkServerUpdate(String machineId, int revision) async {
    updateChecks.add(revision);
    return updateCheckValue;
  }

  @override
  Future<String> previewServerUpdate(
    String machineId,
    int revision,
    String candidateId,
  ) async {
    updatePreviews.add((revision, candidateId));
    return updatePreviewValue;
  }

  @override
  Future<String> applyServerUpdate(String machineId, String request) async {
    updateApplies.add(request);
    if (updateApplyFails) throw StateError('Connection lost.');
    return updateOutcomeValue;
  }

  @override
  Future<String> serverUpdateStatus(
    String machineId,
    String operationId,
  ) async {
    updateStatusChecks.add(operationId);
    return updateOutcomeValue;
  }

  String storageSettingsValue =
      '{"infrastructure":{"storage_path":"/var/lib/kanto/attachments","vector_kind":"edge"},"usage":{"sqlite":{"bytes":1153434,"complete":true},"local_files":{"bytes":262144,"complete":false},"saved_count":4,"retention":{"usage_cache_days":30}}}';
  @override
  Future<String> storageSettings(String machineId) async =>
      storageSettingsValue;

  final List<String> secretSaves = [];
  final List<(String, int)> secretRevokes = [];
  final List<(String, int)> secretDeletes = [];
  bool secretSaveFails = false;
  @override
  Future<void> saveSecret(String machineId, String request) async {
    if (secretSaveFails) throw StateError('Secret changed elsewhere.');
    secretSaves.add(request);
  }

  @override
  Future<void> revokeSecret(String machineId, String id, int revision) async {
    secretRevokes.add((id, revision));
  }

  @override
  Future<void> deleteSecret(String machineId, String id, int revision) async {
    secretDeletes.add((id, revision));
  }

  @override
  Future<api.AppearanceOptions> appearanceOptions() async =>
      api.AppearanceOptions(
        scales: Uint16List.fromList([80, 90, 100, 110, 125, 150]),
        codeSizeMin: 10,
        codeSizeMax: 18,
      );

  @override
  Future<void> saveDevicePreferences(api.DevicePreferences value) async {
    if (devicePreferencesSaveFails) {
      throw StateError("Couldn't save phone settings.");
    }
    devicePreferencesSaves.add(value);
    devicePreferencesValue = value;
  }

  @override
  Future<api.PhoneCheckout> phoneCheckout(String machineId, int chatId) async =>
      const api.PhoneCheckout(
        branch: 'main',
        path: '/project',
        branches: [],
        worktrees: [],
      );
  @override
  Future<void> phoneSelectCheckout(
    String machineId,
    int chatId, {
    api.PhoneBranch? branch,
    String? worktree,
  }) async {}
  @override
  Future<api.PhoneDirectory> phoneFiles(
    String machineId,
    int chatId,
    String path,
  ) async => const api.PhoneDirectory(entries: [], truncated: false);
  @override
  Future<api.PhoneFile> phoneOpenFile(
    String machineId,
    int chatId,
    String path,
  ) => throw UnimplementedError('phoneOpenFile');
  @override
  Future<api.PhoneFile> phoneSaveFile(
    String machineId,
    int chatId,
    api.PhoneFile file,
  ) => throw UnimplementedError('phoneSaveFile');
  @override
  Future<api.PhoneTerminalView> phoneStartTerminal(
    String machineId,
    int chatId,
    String operationId,
    int cols,
    int rows,
  ) => throw UnimplementedError('phoneStartTerminal');
  @override
  Future<api.PhoneTerminalView> phoneReadTerminal(
    String machineId,
    int chatId,
    String sessionId,
  ) => throw UnimplementedError('phoneReadTerminal');
  @override
  Future<api.PhoneTerminalView> phoneTerminalInput(
    String machineId,
    int chatId,
    String sessionId,
    BigInt sequence,
    String text, {
    bool close = false,
  }) => throw UnimplementedError('phoneTerminalInput');
  @override
  Future<api.PhoneTerminalView> phoneResizeTerminal(
    String machineId,
    int chatId,
    String sessionId,
    BigInt sequence,
    int cols,
    int rows,
  ) => throw UnimplementedError('phoneResizeTerminal');
  List<api.PhoneWorker> workers = const [];
  @override
  Future<List<api.PhoneWorker>> phoneSubagents(
    String machineId,
    int chatId,
  ) async => workers;
  @override
  Future<String> phoneBrowserProfiles(String machineId) async => """
    {"revision":0,"default_profile":"default","agent_profile":null,"profiles":[
      {"id":"default","name":"Default"},{"id":"personal","name":"Personal"},
      {"id":"work","name":"Work"}
    ]}
    """;

  @override
  Future<String> phoneChangeBrowserProfiles(String machineId, String requestJson) =>
      throw UnimplementedError('phoneChangeBrowserProfiles');

  @override
  Stream<api.PhoneBrowserUpdate> phoneWatchBrowser(
    String machineId, {
    String profile = 'sandbox',
  }) => const Stream.empty();
  @override
  Future<api.PhoneBrowserView> phoneBrowserGrant(
    String machineId,
    String profile,
    String grant,
  ) => throw UnimplementedError('phoneBrowserGrant');
  @override
  Future<api.PhoneBrowserView> phoneBrowserControl(
    String machineId,
    bool take,
    List<int> lease, {
    String profile = 'sandbox',
  }) => throw UnimplementedError('phoneBrowserControl');
  @override
  Future<api.PhoneBrowserView> phoneBrowserInput(
    String machineId,
    List<int> lease,
    api.PhoneBrowserAction action, {
    String profile = 'sandbox',
    String text = '',
    double x = 0,
    double y = 0,
  }) => throw UnimplementedError('phoneBrowserInput');

  /// The dashboard's runs; [runsList] returns those overlapping the window.
  List<api.RunHistoryRow> historyRuns = [];
  final List<({int from, int to, int? before})> runQueries = [];
  @override
  Future<api.RunHistoryPage> runsList(
    String machineId, {
    required int from,
    required int to,
    int? before,
    required int limit,
  }) async {
    runQueries.add((from: from, to: to, before: before));
    final rows = historyRuns.where((run) {
      final end = run.settledAt ?? to;
      return run.createdAt < to && end >= from;
    }).toList()..sort((a, b) => b.createdAt.compareTo(a.createdAt));
    return api.RunHistoryPage(runs: rows);
  }

  final List<String> dismissed = [];
  @override
  Future<void> attentionDismiss(String machineId, String eventId) async {
    dismissed.add(eventId);
  }

  final List<String> pausedSchedules = [];
  @override
  Future<void> schedulePause(String machineId, String scheduleId) async {
    pausedSchedules.add(scheduleId);
  }

  final List<String> reconnected = [];

  /// When set, actions fail with this message, as a machine refusal would.
  String? refuse;
  @override
  Future<void> connectorReconnect(String machineId, String connectionId) async {
    if (refuse != null) throw refuse!;
    reconnected.add(connectionId);
  }

  List<api.ProjectName> projectNamesValue = [];
  @override
  Future<List<api.ProjectName>> projectNames(String machineId) async =>
      projectNamesValue;

  List<api.BotChangeInfo> botChanges = [];
  @override
  Future<List<api.BotChangeInfo>> listBotChanges(String machineId) async =>
      botChanges;

  final List<String> discarded = [];
  @override
  Future<void> discardBotChanges(
    String machineId,
    String botId,
    String projectId,
  ) async {
    discarded.add('$botId:$projectId');
  }

  final List<String> merged = [];
  @override
  Future<String> mergeBotChanges(
    String machineId,
    String botId,
    String projectId,
  ) async {
    if (refuse != null) throw refuse!;
    merged.add('$botId:$projectId');
    return 'Merged';
  }

  final List<String> uploads = [];

  @override
  Future<api.AttachmentInfo> uploadAttachment(
    String machineId,
    int chatId,
    String name,
    String contentType,
    List<int> bytes,
  ) async {
    uploads.add(name);
    return api.AttachmentInfo(
      id: 'att-${uploads.length}',
      name: name,
      contentType: contentType,
      size: BigInt.from(bytes.length),
    );
  }
}

/// This phone's settings, from the bridge's defaults unless a test changes them.
api.DevicePreferences phonePreferences({
  api.PhoneTheme theme = api.PhoneTheme.system,
  int scale = 100,
  int codeSize = 12,
  api.PhoneMotion motion = api.PhoneMotion.system,
  api.PhoneThinkingView thinking = api.PhoneThinkingView.full,
  bool expandReasoning = false,
  bool confirmDelete = true,
  api.PhoneChatWidth chatWidth = api.PhoneChatWidth.reading,
  api.PhoneSendShortcut sendShortcut = api.PhoneSendShortcut.controlEnter,
  bool clipboardCopy = true,
}) => api.DevicePreferences(
  developerMode: false,
  showStats: false,
  showContextInjection: false,
  theme: theme,
  scale: scale,
  codeSize: codeSize,
  motion: motion,
  toolCalls: api.PhoneToolCallView.minimal,
  thinking: thinking,
  expandReasoning: expandReasoning,
  confirmDelete: confirmDelete,
  chatWidth: chatWidth,
  codemodeCalls: api.PhoneCodemodeCallView.tools,
  sendShortcut: sendShortcut,
  clipboardCopy: clipboardCopy,
  startupDestination: api.PhoneStartupDestination.lastChat,
);
