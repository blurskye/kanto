import 'dart:async';
import 'dart:typed_data';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/services.dart';

import 'rust/api.dart' as api;

export 'rust/api.dart' show FailedRunNotice;

/// Everything the screens need from the native client. The app uses
/// [RustKantoBridge]; widget tests substitute a fake.
abstract interface class KantoBridge {
  /// Gives the Rust side the app's private files directory. Runs before pairing.
  Future<void> initialize();

  Future<List<api.MachineSummary>> pairedMachines();

  Future<api.MachineDetails> machineDetails(String machineId);

  Future<api.MachineSummary> pairMachine(String ticket);

  Future<List<api.ProjectGroup>> listChats(String machineId);
  Future<api.ChatSidebar> chatSidebar(String machineId);
  Future<int> placeChat(
    String machineId,
    int chatId,
    int anchorId,
    bool after,
    int revision,
  );

  Future<int> createChat(String machineId, int? projectId);
  Future<int> createProject(String machineId, String title);
  Future<List<api.BotInfo>> listBots(String machineId);
  Future<List<api.BotPoolChoice>> botPoolChoices(String machineId);
  Future<api.BotInfo> saveBot(String machineId, api.BotInfo bot);

  /// An engine's name, the line its bot's prompt gets, and what stops a save.
  api.BotEngineText botEngineText(api.BotEngine engine);

  List<api.BotScopeRow> botScopeRows(
    api.BotProjects projects,
    List<String> secrets,
    List<api.ProjectChoice> directories,
  );

  /// The registered project directories a bot can be given.
  Future<List<api.ProjectChoice>> botProjects(String machineId);
  Future<void> deleteBot(String machineId, String id);
  Future<List<String>> addChatBot(String machineId, int chatId, String botId);

  /// Each bot's own newest chat and every group chat, with the last thing said.
  Future<List<api.LatestWords>> latestWords(String machineId);

  /// What needs the person on one machine.
  Future<api.AttentionFeed> attentionList(String machineId);

  /// One machine's live changes; cancel the subscription to stop.
  Future<api.PhoneResetView> inspectReset(
    String machineId,
    String providerId,
    String accountId,
  );
  Future<api.PhoneResetView> redeemReset(
    String machineId,
    String providerId,
    String accountId,
    BigInt expectedQuotaRevision,
  );
  Future<api.PhoneResetView> checkReset(
    String machineId,
    String providerId,
    String accountId,
    String operationId,
    BigInt quotaRevision,
  );
  Future<api.PhoneResetView> refreshResetQuota(
    String machineId,
    String providerId,
    String accountId,
  );

  Stream<api.MachineUpdate> watchMachine(String machineId);
  Future<int> chatLastMessage(String machineId, int chatId);
  Future<void> markChatSeen(String machineId, int chatId, int through);
  Future<void> editChat(
    String machineId,
    int chatId,
    String expectedTitle,
    int? projectId,
    String? title,
    int lastMessageId,
  );
  Future<void> moveChat(
    String machineId,
    int chatId,
    int? projectId,
    int? expectedProjectId,
  );
  Future<api.ChatSummary> forkChat(String machineId, int chatId, int messageId);
  Future<api.AttachmentChunk> attachmentChunk(
    String machineId,
    int chatId,
    String id,
    BigInt offset,
  );
  Future<Uint8List?> attachmentPreview(
    String machineId,
    int chatId,
    String id,
    bool expanded,
  );

  api.GoalIntent? parseGoalCommand(String text);

  Future<api.ChatGoal> applyChatGoal(
    String machineId,
    int chatId,
    api.GoalIntent intent, {
    int? expectedRevision,
  });

  /// Saved error rows can carry a failed run notice for the selected machine.
  Future<api.ChatHistory> openChat(String machineId, int chatId);
  Future<api.PhoneUsageLimit> readChatUsageLimit(
    String machineId, int chatId, String runId,
  );
  Future<api.PhoneUsageLimit> setChatResumeAtReset(
    String machineId, int chatId, String runId, bool on,
  );
  Future<List<api.PhoneUsageAccount>> chatUsageAccounts(
    String machineId, int chatId, String runId,
  );
  Future<api.PhoneUsageLimit> resumeChatOnAccount(
    String machineId, int chatId, String runId, String accountId,
  );

  /// Older saved rows carry the same notice metadata as the initial page.
  Future<api.EarlierRows> earlierRows(String machineId, int chatId, int before);

  Future<api.DraftState> loadDraft(String machineId, int chatId);

  Future<api.DraftState> saveDraft(
    String machineId,
    int chatId,
    int expectedRevision,
    String text,
  );

  Future<api.SendOutcome> sendMessage(
    String machineId,
    int chatId,
    String text,
    int draftRevision,
    List<String> attachmentIds,
    String speed, {
    String? botId,
  });

  Future<api.SendOutcome> sendQueuedMessage(
    String machineId,
    int chatId,
    String text,
    List<String> attachmentIds,
    String speed,
    String clientId, {
    String? botId,
  });

  /// Pass the same retry request with [readOnly] to check an uncertain result.
  Future<String> retryFailedTurn(
    String machineId,
    String request, {
    required bool readOnly,
  });

  Future<bool> steerChat(
    String machineId,
    int chatId,
    String text,
    List<String> attachmentIds,
    String clientId,
  );

  Future<bool> dismissQuestion(
    String machineId,
    String runId,
    String questionId,
  );

  Future<void> answerQuestion(
    String machineId,
    int chatId,
    String questionId,
    List<List<int>> selected,
    List<String> other,
  );

  Future<void> answerBotAsk(String machineId, String askId, bool allow);

  Future<void> stopRun(String machineId, String runId);

  Stream<api.RunUpdate> watchRun(
    String machineId,
    int chatId,
    String runId,
    int afterSequence,
  );

  /// The agents the runtime has configured.
  Future<List<api.AgentChoice>> agents(String machineId);

  /// Conversation models grouped by their exact accounts.
  Future<List<api.ProviderModels>> modelMenu(String machineId);

  /// The agent, model, effort and access a chat runs with, or null before it has any.
  Future<api.ChatRuntime?> chatRuntime(String machineId, int chatId);

  /// An explicit model pick replaces the chat's saved model selection.
  Future<void> saveChatRuntime(
    String machineId,
    int chatId, {
    required String agentId,
    required String providerId,
    required String modelId,
    required String effort,
    api.PhoneModelSelection? modelSelection,
  });

  Future<api.ModelSettingsPage> loadModelSettings(
    String machineId,
    api.PhoneModelSelection_Direct model,
    int? chatId,
  );

  Future<void> saveModelSettings(
    String machineId,
    api.ModelSettingsSave request,
  );

  List<api.AccessOption> get accessOptions;
  Future<String> phoneLoadAccountModelSettings(String machineId, String targetJson);
  Future<String> phoneSaveAccountModelSettings(String machineId, String requestJson);
  Future<String> phoneLoadModelSettingsInheritance(String machineId, String targetJson);

  Future<void> saveChatAccess(
    String machineId,
    int chatId,
    api.AccessChoice access,
  );

  /// The projects a chat can open in; the value "" is the default project.
  Future<List<api.ProjectChoice>> projects(String machineId);

  Future<void> openProject(String machineId, int chatId, String value);
  Future<api.ProjectChoice> openProjectDirectory(
    String machineId,
    int? chatId,
    String path,
  );

  /// The chat's context window and cost, or null before it has any.
  Future<api.ContextUsage?> contextUsage(String machineId, int chatId);

  /// Whether the chat has a project workspace, which the terminal and editor need.
  Future<bool> workspaceReady(String machineId, int chatId);

  /// Uploads a picked file into the chat, for the next send.
  Future<api.AttachmentInfo> uploadAttachment(
    String machineId,
    int chatId,
    String name,
    String contentType,
    List<int> bytes,
  );

  /// This phone's saved name and how many machines still need it, or null before one is saved.
  Future<api.DeviceProfileInfo?> deviceProfile();

  /// Saves this phone's name.
  Future<api.DeviceProfileInfo> saveDeviceName(String name);

  /// The account a machine reports for this phone's session, and whether it has an owner password.
  Future<api.AccountStatus> accountStatus(String machineId);

  /// Sets the owner password on a machine. Replacing one needs the current password.
  Future<void> saveOwnerPassword({
    required String machineId,
    String? currentPassword,
    required String password,
    required String repeat,
  });

  /// This phone's display settings.
  Future<String> notificationPage(String machineId, BigInt? after);
  Future<String> shortcutSettings();
  Future<String> saveShortcutSettings(String overrides);
  Future<String> hooksList(String machineId);
  Future<String> hookIdentity(String machineId);
  Future<String> saveHook(String machineId, String request);
  Future<String> enableHook(String machineId, String request);
  Future<String> deleteHook(String machineId, String request);
  Future<String> duplicateHook(String machineId, String request);
  Future<String> importHooks(String machineId, String request);
  Future<String> hookActivity(String machineId, String request);
  Future<String> previewHookTest(String machineId, String id, int revision);
  Future<String> testHook(String machineId, String request);

  Future<api.DevicePreferences> devicePreferences();

  /// Saves this phone's display settings.
  Future<void> saveDevicePreferences(api.DevicePreferences value);

  /// The interface scales and code sizes this phone offers.
  Future<api.AppearanceOptions> appearanceOptions();

  /// Every provider account on the machine, with the words and actions the shared rules give them.
  Future<api.AccountsPage> providerAccountsPage(String machineId);

  /// The providers the phone can add an API-key connection for.
  Future<List<api.ProviderChoice>> apiKeyProviders();

  /// Save the returned ID with the machine and target before submitting.
  Future<String> newProviderOperationId();

  Future<String> providerAccountUsage({
    required String machineId,
    required String providerId,
    required String accountId,
  });

  Future<api.ProviderAccountRow> renameProviderAccount({
    required String machineId,
    required api.ProviderAccountTarget target,
    required String operationId,
    required String label,
    required bool enabled,
  });

  Future<api.ProviderAccountRow> replaceProviderKey({
    required String machineId,
    required api.ProviderAccountTarget target,
    required String operationId,
    required String label,
    required String credential,
  });

  Future<api.ProviderRefresh> refreshProviderAccount({
    required String machineId,
    required api.ProviderAccountTarget target,
    required String operationId,
  });

  Future<api.ProviderOperations> pendingProviderOperations(String machineId);

  Future<api.ProviderOperation> providerOperationStatus({
    required String machineId,
    required String providerId,
    required String? accountId,
    required api.ProviderOperationKind kind,
    required String operationId,
  });

  Future<List<api.ProviderSignInMethod>> providerSignInMethods();

  Future<api.ProviderSignInAttempt> startProviderSignIn({
    required String machineId,
    required api.ProviderSignInIntent intent,
  });

  Future<api.ProviderSignInAttempt> providerSignInStatus({
    required String machineId,
    required api.ProviderSignInIntent intent,
  });

  Future<void> submitProviderSignInRedirect({
    required String machineId,
    required api.ProviderSignInIntent intent,
    required String redirectUrl,
  });

  /// Pauses or resumes an account. `revision` is the one the page last read.
  Future<void> setProviderAccountEnabled({
    required String machineId,
    required String providerId,
    required String accountId,
    required String label,
    required bool enabled,
    required int revision,
  });

  /// Adds an API-key connection for a provider.
  Future<void> connectApiKeyAccount({
    required String machineId,
    required String providerId,
    required String label,
    required String credential,
  });

  /// Removes an account.
  Future<void> deleteProviderAccount({
    required String machineId,
    required String providerId,
    required String accountId,
  });

  /// The pools the machine has.
  Future<List<api.PoolRow>> poolRows(String machineId);

  /// The agent profiles the machine has.
  Future<List<api.AgentRow>> agentRows(String machineId);

  Future<String> networkSettings(String machineId);

  Future<String> networkTargets(String machineId);

  Future<String> saveNetworkSettings(String machineId, String request);

  Future<String> backupBots(String machineId);

  Future<String> exportBackup(String machineId, String request);

  Future<String> previewBackupImport(String machineId, String request);

  Future<String> applyBackupImport(String machineId, String request);

  Future<String> storageSettings(String machineId);

  Future<void> saveSecret(String machineId, String request);

  Future<void> revokeSecret(String machineId, String id, int revision);

  Future<void> deleteSecret(String machineId, String id, int revision);

  Future<String> editorSettings(String machineId);

  Future<String> saveEditorSettings(String machineId, String configuration);

  Future<api.AgentEditor> loadAgentEditor(String machineId, String id);

  Future<void> saveAgentEditor(
    String machineId,
    api.AgentEditor request, {
    bool delete = false,
  });

  Future<void> duplicateAgent(String machineId, String id, int revision);

  Future<String> transcribeRecording(
    String machineId,
    int chatId,
    Uint8List bytes,
  );

  Future<api.MediaPreferences> loadMediaPreferences(String machineId);

  Future<int> saveMediaPreferences(
    String machineId,
    api.MediaPreferences request,
  );

  /// The tool rules the machine keeps.
  Future<List<api.ToolRuleRow>> toolRules(String machineId);
  Future<List<api.ToolRuleChoice>> toolRuleChoices(String machineId);

  /// Changes a tool rule's switches and choice.
  Future<void> updateToolRule({
    required String machineId,
    required String tool,
    required bool enabled,
    required bool granted,
    required api.PhoneRule choice,
  });

  Future<bool> internet(String machineId);

  Future<void> setInternet(String machineId, bool enabled);

  /// The ranges the usage page offers.
  Future<List<api.UsageRangeChoice>> usageRanges();

  Future<api.PhoneUsageReport> usageReport(
    String machineId,
    api.PhoneUsageQuery query,
  );

  Future<api.PhoneUsageRequestPage> usageRequests(
    String machineId,
    api.PhoneUsageQuery query,
  );
  Future<api.PhoneUsageRequest> usageRequest(
    String machineId,
    api.PhoneUsageQuery query,
    api.UsageCursor selected,
  );
  Future<api.PhoneUsageExport> exportUsageReport(
    String machineId,
    api.PhoneUsageQuery query,
    api.UsageExportFormat format,
  );

  /// The machine's usage over the last `days` days.
  Future<api.UsageSummary> usageSummary({
    required String machineId,
    required int days,
    String? providerId,
    String search = '',
  });

  /// Each account's plan and state.
  Future<List<api.UsageAccountRow>> usageAccounts(String machineId);

  /// The memory mode and the context budget.
  Future<api.MemorySettingsView> memorySettings(String machineId);

  Future<void> saveMemorySettings(
    String machineId,
    api.MemorySettingsView request,
  );

  Future<api.SavedMemoriesPage> savedMemories({
    required String machineId,
    required int chatId,
    required String query,
    String? after,
  });

  Future<void> saveSavedMemory({
    required String machineId,
    required int chatId,
    required api.SavedMemoryRow record,
    required String title,
    required String content,
    bool delete = false,
  });

  /// The memory file's text.
  Future<String> memoryFile(String machineId);

  Future<api.InstructionsView> loadInstructions(String machineId);

  Future<void> saveInstructions(String machineId, int revision, String text);

  Future<void> saveMemoryFile(String machineId, String expected, String text);

  /// Makes a paired machine the one the app opens first.
  Future<void> setDefaultMachine(String machineId);

  /// Stops choosing a machine first.
  Future<void> clearDefaultMachine();

  /// Removes a paired machine from this phone.
  Future<void> forgetMachine(String machineId);

  /// The devices paired with the machine.
  Future<List<api.DeviceRow>> pairedDevices(String machineId);

  /// Revokes a paired device. Returns whether the machine removed it.
  Future<bool> revokeDevice({
    required String machineId,
    required String deviceId,
  });

  /// A pairing ticket for another phone.
  Future<api.PairingOfferView> createPairingOffer(String machineId);

  /// What the connected machine reports about this phone's sign-in and connection.
  Future<api.DiagnosticsView> diagnostics(String machineId);

  /// The schedules that are not removed.
  Future<List<api.ScheduleRow>> schedulesList(String machineId);

  /// Pauses or resumes a schedule.
  Future<void> setSchedulePaused({
    required String machineId,
    required String id,
    required int revision,
    required bool paused,
  });

  /// Removes a schedule.
  Future<void> removeSchedule({
    required String machineId,
    required String id,
    required int revision,
  });

  /// The skills the machine has.
  Future<api.PhoneSkillPage> skillsList(
    String machineId, {
    api.PhoneSkillListingScope scope =
        const api.PhoneSkillListingScope.personal(),
    int limit = 100,
    String? cursor,
  });
  Future<void> updateSkill(String machineId, api.PhoneSkillTarget target);
  Future<void> removeSkill(String machineId, api.PhoneSkillTarget target);
  Future<void> transferSkill(
    String machineId,
    api.PhoneSkillTarget source,
    api.PhoneSkillTarget destination, {
    required bool removeOriginal,
  });

  Future<String> previewSkills(String machineId, String source);
  Future<void> installSkill(String machineId, String request);

  /// Turns a skill on or off.
  Future<void> setSkillEnabled({
    required String machineId,
    required String name,
    required bool enabled,
  });

  Future<String> updateSettings(String machineId);
  Future<String> serverLicences(String machineId);
  Future<String> checkServerUpdate(String machineId, int revision);
  Future<String> previewServerUpdate(
    String machineId,
    int revision,
    String candidateId,
  );
  Future<String> applyServerUpdate(String machineId, String request);
  Future<String> serverUpdateStatus(String machineId, String operationId);

  Future<String> poolForm(String machineId);
  Future<void> savePool(String machineId, String request);
  Future<String> machineDefaults(String machineId);
  Future<void> saveMachineDefaults(String machineId, String request);
  Future<String> newScheduleId(String machineId);
  Future<void> saveSchedule(String machineId, String request);
  Future<String> resolveScheduleTime(String machineId, String request);
  Future<String> providerTools(String machineId);
  Future<void> updateProviderTool(String machineId, String request);
  Future<api.PhoneConnectorDetail> saveConnector(
    String machineId,
    String request,
  );
  Future<api.PhoneConnectorDetail> connectorDetail(
    String machineId,
    String connectionId,
  );
  Future<api.PhoneConnectorDelivery> testConnectorMessage(
    String machineId,
    api.PhoneConnectorTest request,
  );
  Future<api.PhoneConnectorActivityPage> connectorActivity(
    String machineId,
    String connectionId,
    int after,
    int limit,
  );
  Future<api.PhoneSenderGrantPage> connectorSenderGrants(
    String machineId,
    String connectionId,
    String? after,
    int limit,
  );
  Future<api.PhoneSenderGrantReceipt> saveConnectorSenderGrant(
    String machineId,
    String request,
  );
  Future<void> revokeConnectorSenderGrant(
    String machineId,
    String grantId,
    int expectedRevision,
    bool confirmed,
  );
  Future<void> installExtension(String machineId, String request);
  Future<api.PhoneMcpServer> saveMcpServer(String machineId, String request);

  /// The extensions installed on the machine.
  Future<api.PhoneExtensionPage> extensionsList(
    String machineId, {
    String? after,
  });
  Future<api.PhoneExtensionView> configureExtension(
    String machineId,
    api.PhoneExtensionRef reference, {
    required bool enabled,
    required List<String> grantedTools,
    required bool instructionsGranted,
  });
  Future<api.PhoneExtensionVersionPage> extensionVersions(
    String machineId,
    api.PhoneExtensionRef reference, {
    int? before,
  });
  Future<api.PhoneExtensionView> rollbackExtension(
    String machineId,
    api.PhoneExtensionRef reference,
    int versionRevision,
  );
  Future<void> uninstallExtension(
    String machineId,
    api.PhoneExtensionRef reference,
  );

  /// The MCP servers configured on the machine.
  Future<api.PhoneMcpPage> mcpList(String machineId, {String? after});
  Future<api.PhoneMcpServer> configureMcpServer(
    String machineId,
    api.PhoneMcpRef reference, {
    required bool enabled,
    required List<String> grantedTools,
  });
  Future<api.PhoneMcpServer> discoverMcpTools(
    String machineId,
    api.PhoneMcpRef reference,
    String operationId,
  );
  Future<api.PhoneMcpDiscovery> inspectMcpDiscovery(
    String machineId,
    api.PhoneMcpRef reference,
    String operationId,
  );
  Future<void> removeMcpServer(String machineId, api.PhoneMcpRef reference);

  Future<String> secretAudit(String machineId, String id, {int? before});
  Future<String> secretConsumerCandidates(
    String machineId, {
    String? projectDirectoryId,
    String? after,
  });
  Future<api.SecretRow> saveSecretConsumers(
    String machineId,
    api.SecretRow selected,
    String consumers,
  );

  /// The bot connectors configured on the machine.
  Future<List<api.ConnectorRow>> connectorsList(String machineId);

  /// The stored secrets on the machine: names and states only.
  Future<List<api.SecretRow>> secretsList(String machineId);
  Future<List<api.SecretRow>> projectSecrets(String machineId, int projectId);
  Future<String> diagnosticsBundle(String machineId);
  Future<String> checkNetworkSettings(String machineId, int revision);

  /// The files saved in a project folder.
  Future<api.SavedFilePage> savedFiles(
    String machineId,
    String directoryId,
    String? after,
  );
  Future<api.AttachmentInfo> attachSavedFile(
    String machineId,
    int chatId,
    int expectedRevision,
    String directoryId,
    String id, {
    required bool copyToChat,
  });
  Future<String> retireSavedFile(
    String machineId,
    String directoryId,
    String id,
  );
  Future<Uint8List?> savedFilePreview(
    String machineId,
    String directoryId,
    String id,
    bool expanded,
  );
  Future<api.AttachmentChunk> savedFileChunk(
    String machineId,
    String directoryId,
    String id,
    BigInt offset,
  );

  Future<api.PhoneCheckout> phoneCheckout(String machineId, int chatId);
  Future<void> phoneSelectCheckout(
    String machineId,
    int chatId, {
    api.PhoneBranch? branch,
    String? worktree,
  });

  Future<api.PhoneDirectory> phoneFiles(
    String machineId,
    int chatId,
    String path,
  );
  Future<api.PhoneFile> phoneOpenFile(
    String machineId,
    int chatId,
    String path,
  );
  Future<api.PhoneFile> phoneSaveFile(
    String machineId,
    int chatId,
    api.PhoneFile file,
  );
  Future<api.PhoneTerminalView> phoneStartTerminal(
    String machineId,
    int chatId,
    String operationId,
    int cols,
    int rows,
  );
  Future<api.PhoneTerminalView> phoneReadTerminal(
    String machineId,
    int chatId,
    String sessionId,
  );
  Future<api.PhoneTerminalView> phoneTerminalInput(
    String machineId,
    int chatId,
    String sessionId,
    BigInt sequence,
    String text, {
    bool close = false,
  });
  Future<api.PhoneTerminalView> phoneResizeTerminal(
    String machineId,
    int chatId,
    String sessionId,
    BigInt sequence,
    int cols,
    int rows,
  );
  Future<List<api.PhoneWorker>> phoneSubagents(String machineId, int chatId);
  Future<api.PhoneSubagentBar> phoneSubagentBar(
    String machineId, int chatId, int? viewingWorkerChat,
  );
  Future<String> phoneBrowserProfiles(String machineId);
  Future<String> phoneChangeBrowserProfiles(String machineId, String requestJson);
  Stream<api.PhoneBrowserUpdate> phoneWatchBrowser(
    String machineId, {
    String profile = 'sandbox',
  });
  Future<api.PhoneBrowserView> phoneBrowserGrant(
    String machineId,
    String profile,
    String grant,
  );
  Future<api.PhoneBrowserView> phoneBrowserControl(
    String machineId,
    bool take,
    List<int> lease, {
    String profile = 'sandbox',
  });
  Future<api.PhoneBrowserView> phoneBrowserInput(
    String machineId,
    List<int> lease,
    api.PhoneBrowserAction action, {
    String profile = 'sandbox',
    String text = '',
    double x = 0,
    double y = 0,
  });

  // The dashboard: what needs the person, the day's runs, and bots' changes.

  /// Runs that overlap `[from, to)` seconds, newest first; `before` pages on.
  Future<api.RunHistoryPage> runsList(
    String machineId, {
    required int from,
    required int to,
    int? before,
    required int limit,
  });

  /// Clears an informational row on every device.
  Future<void> attentionDismiss(String machineId, String eventId);
  Future<void> schedulePause(String machineId, String scheduleId);
  Future<void> connectorReconnect(String machineId, String connectionId);

  /// Project names under the ids rows carry: saved ids and directory ids.
  Future<List<api.ProjectName>> projectNames(String machineId);
  Future<List<api.BotChangeInfo>> listBotChanges(String machineId);
  Future<void> discardBotChanges(
    String machineId,
    String botId,
    String projectId,
  );

  /// Merges a bot's branch; returns the machine's own summary of the merge.
  Future<String> mergeBotChanges(
    String machineId,
    String botId,
    String projectId,
  );
}

extension AccessOptions on KantoBridge {
  api.AccessOption accessOption(api.AccessChoice choice) =>
      accessOptions.firstWhere((option) => option.choice == choice);
}

/// Reread the selected account after committed changes or a new baseline.
extension ResetUpdates on KantoBridge {
  Stream<api.PhoneResetView> watchReset(
    String machineId,
    String providerId,
    String accountId,
  ) => watchMachine(machineId)
      .where(
        (update) => switch (update) {
          api.MachineUpdate_AttentionChanged() => true,
          api.MachineUpdate_DataChanged(
            machineId: final changed,
            :final domain,
          ) =>
            changed == machineId &&
                (domain == api.PhoneChangeDomain.all ||
                    domain == api.PhoneChangeDomain.usage ||
                    domain == api.PhoneChangeDomain.accounts),
          _ => false,
        },
      )
      .asyncExpand((_) async* {
        try {
          yield await inspectReset(machineId, providerId, accountId);
        } catch (_) {
          // Keep the last view. The next change or baseline reads it again.
        }
      });
}

extension BotProjectUpdates on KantoBridge {
  Stream<List<api.ProjectChoice>> watchBotProjects(String machineId) =>
      _watchDomain(
        this,
        machineId,
        api.PhoneChangeDomain.sidebar,
        () => botProjects(machineId),
      );
}

/// Account and sign-in reads follow committed changes, including reconnects.
extension ProviderAccountUpdates on KantoBridge {
  Stream<List<api.BotPoolChoice>> watchBotPoolChoices(String machineId) =>
      watchProviderAccountChanges(
        machineId,
        () => botPoolChoices(machineId),
        also: {api.PhoneChangeDomain.pools},
      );

  Stream<T> watchProviderAccountChanges<T>(
    String machineId,
    Future<T> Function() read, {
    Set<api.PhoneChangeDomain> also = const {},
  }) =>
      Stream<void>.multi((controller) {
        final updates = watchMachine(machineId).listen(
          (update) {
            if (update
                case api.MachineUpdate_DataChanged(
                  machineId: final changed,
                  :final domain,
                )
                when changed == machineId &&
                    (domain == api.PhoneChangeDomain.all ||
                        domain == api.PhoneChangeDomain.accounts ||
                        domain == api.PhoneChangeDomain.catalog ||
                        also.contains(domain))) {
              controller.add(null);
            }
          },
          onError: (Object _) {},
          onDone: controller.close,
        );
        controller.onCancel = updates.cancel;
        // A shared machine watch may have delivered its baseline before we joined.
        controller.add(null);
      }).asyncExpand((_) async* {
        try {
          yield await read();
        } catch (_) {
          // Keep the last view until the next committed change or baseline.
        }
      });
}

extension UsageReportUpdates on KantoBridge {
  /// Rereads the same filters after a usage change, reconnect or event gap.
  Stream<api.PhoneUsageReport> watchUsageReport(
    String machineId,
    api.PhoneUsageQuery query,
  ) => _watchDomain(
    this,
    machineId,
    api.PhoneChangeDomain.usage,
    () => usageReport(machineId, query),
  );

  Stream<api.PhoneUsageRequestPage> watchUsageRequests(
    String machineId,
    api.PhoneUsageQuery query,
  ) => _watchDomain(
    this,
    machineId,
    api.PhoneChangeDomain.usage,
    () => usageRequests(machineId, query),
  );

  /// If the selection moves out of this page, keep the last selected row.
  Stream<api.PhoneUsageRequest> watchUsageRequest(
    String machineId,
    api.PhoneUsageQuery query,
    api.UsageCursor selected,
  ) => _watchDomain(
    this,
    machineId,
    api.PhoneChangeDomain.usage,
    () => usageRequest(machineId, query, selected),
  );
}

extension ExtensionUpdates on KantoBridge {
  Stream<api.PhoneExtensionPage> watchExtensions(
    String machineId, {
    String? after,
  }) => _watchDomain(
    this,
    machineId,
    api.PhoneChangeDomain.extensions,
    () => extensionsList(machineId, after: after),
  );
}

extension DefinitionUpdates on KantoBridge {
  Stream<api.PhoneMcpPage> watchMcpServers(String machineId, {String? after}) =>
      _watchDomain(
        this,
        machineId,
        api.PhoneChangeDomain.extensions,
        () => mcpList(machineId, after: after),
      );

  Stream<api.PhoneSkillPage> watchSkills(
    String machineId,
    api.PhoneSkillListingScope scope, {
    int limit = 100,
    String? cursor,
  }) => _watchDomain(
    this,
    machineId,
    api.PhoneChangeDomain.configuration,
    () => skillsList(machineId, scope: scope, limit: limit, cursor: cursor),
  );

  Stream<List<api.SecretRow>> watchSecrets(
    String machineId, {
    int? projectId,
  }) => _watchDomain(
    this,
    machineId,
    api.PhoneChangeDomain.secrets,
    () => projectId == null
        ? secretsList(machineId)
        : projectSecrets(machineId, projectId),
  );

  Stream<String> watchSecretAudit(String machineId, String id, {int? before}) =>
      _watchDomain(
        this,
        machineId,
        api.PhoneChangeDomain.secrets,
        () => secretAudit(machineId, id, before: before),
      );
}

extension MachineDetailsUpdates on KantoBridge {
  /// Rereads the selected runtime after its data changes or a reconnect baseline.
  Stream<api.MachineDetails> watchMachineDetails(String machineId) =>
      _watchDomain(
        this,
        machineId,
        api.PhoneChangeDomain.machines,
        () => machineDetails(machineId),
        also: {api.PhoneChangeDomain.configuration},
      );
}

Stream<T> _watchDomain<T>(
  KantoBridge bridge,
  String machineId,
  api.PhoneChangeDomain domain,
  Future<T> Function() read, {
  Set<api.PhoneChangeDomain> also = const {},
}) =>
    Stream<void>.multi((controller) {
      final updates = bridge
          .watchMachine(machineId)
          .listen(
            (update) {
              if (update
                  case api.MachineUpdate_DataChanged(
                    machineId: final changed,
                    domain: final changedDomain,
                  )
                  when changed == machineId &&
                      (changedDomain == domain ||
                          changedDomain == api.PhoneChangeDomain.all ||
                          also.contains(changedDomain))) {
                controller.add(null);
              }
            },
            onError: (Object _) {},
            onDone: controller.close,
          );
      controller.onCancel = updates.cancel;
      controller.add(null);
    }).asyncExpand((_) async* {
      try {
        yield await read();
      } catch (_) {
        // Keep the last value. The next committed change or baseline reads it again.
      }
    });

/// Uses the same native save dialog as backups. A dismissed dialog returns null.
Future<Uri?> saveUsageExport(api.PhoneUsageExport file) => FilePicker.saveFile(
  dialogTitle: 'Export',
  fileName: file.name,
  mimeType: file.mimeType,
  bytes: file.bytes,
);

extension NotificationMachineWatch on KantoBridge {
  Stream<api.MachineUpdate> watchNotificationMachine(String machineId) {
    final bridge = this;
    if (bridge is! RustKantoBridge) return watchMachine(machineId);
    return Stream.multi((controller) {
      final subscription = bridge.watchMachine(machineId).listen(
        controller.add,
        onError: controller.addError,
        onDone: controller.close,
      );
      controller.onCancel = subscription.cancel;
      final link = RustKantoBridge._machineLinks[machineId];
      if (link != null) controller.add(link);
    });
  }
}

extension AccountModelSelection on api.ProviderModels {
  api.PhoneModelSelection_Direct select(api.ModelChoice model) =>
      api.PhoneModelSelection_Direct(
        providerId: providerId,
        accountId: accountId,
        modelId: model.id,
        protocol: model.protocol,
      );
}

/// The real bridge: plain calls into the Rust library.
final class RustKantoBridge implements KantoBridge {
  static final _accessOptions = List<api.AccessOption>.unmodifiable(
    api.accessOptions(),
  );

  @override
  List<api.AccessOption> get accessOptions => _accessOptions;

  @override
  Future<String> networkSettings(String machineId) =>
      api.networkSettings(machineId: machineId);

  @override
  Future<String> networkTargets(String machineId) =>
      api.networkTargets(machineId: machineId);

  @override
  Future<String> saveNetworkSettings(String machineId, String request) =>
      api.saveNetworkSettings(machineId: machineId, request: request);

  @override
  Future<String> backupBots(String machineId) =>
      api.backupBots(machineId: machineId);

  @override
  Future<String> exportBackup(String machineId, String request) =>
      api.exportBackup(machineId: machineId, request: request);

  @override
  Future<String> previewBackupImport(String machineId, String request) =>
      api.previewBackupImport(machineId: machineId, request: request);

  @override
  Future<String> applyBackupImport(String machineId, String request) =>
      api.applyBackupImport(machineId: machineId, request: request);

  @override
  Future<String> storageSettings(String machineId) =>
      api.storageSettings(machineId: machineId);

  @override
  Future<void> saveSecret(String machineId, String request) =>
      api.saveSecret(machineId: machineId, request: request);

  @override
  Future<void> revokeSecret(String machineId, String id, int revision) =>
      api.revokeSecret(machineId: machineId, id: id, revision: revision);

  @override
  Future<void> deleteSecret(String machineId, String id, int revision) =>
      api.deleteSecret(machineId: machineId, id: id, revision: revision);

  @override
  Future<String> editorSettings(String machineId) =>
      api.editorSettings(machineId: machineId);

  @override
  Future<String> saveEditorSettings(String machineId, String configuration) =>
      api.saveEditorSettings(
        machineId: machineId,
        configuration: configuration,
      );

  @override
  Future<String> updateSettings(String machineId) =>
      api.updateSettings(machineId: machineId);

  @override
  Future<String> serverLicences(String machineId) =>
      api.serverLicences(machineId: machineId);

  @override
  Future<String> checkServerUpdate(String machineId, int revision) => api
      .checkServerUpdate(machineId: machineId, revision: BigInt.from(revision));

  @override
  Future<String> previewServerUpdate(
    String machineId,
    int revision,
    String candidateId,
  ) => api.previewServerUpdate(
    machineId: machineId,
    revision: BigInt.from(revision),
    candidateId: candidateId,
  );

  @override
  Future<String> applyServerUpdate(String machineId, String request) =>
      api.applyServerUpdate(machineId: machineId, request: request);

  @override
  Future<String> serverUpdateStatus(String machineId, String operationId) =>
      api.serverUpdateStatus(machineId: machineId, operationId: operationId);

  const RustKantoBridge();

  static const _filesChannel = MethodChannel('bot.kanto.flutter/files');

  @override
  Future<void> initialize() async {
    final path = await _filesChannel.invokeMethod<String>('filesDir');
    if (path == null || path.isEmpty) {
      throw StateError('The app files directory is not available.');
    }
    await api.initAppFiles(path: path);
  }

  @override
  Future<List<api.MachineSummary>> pairedMachines() => api.pairedMachines();

  @override
  Future<api.MachineDetails> machineDetails(String machineId) =>
      api.machineDetails(machineId: machineId);

  @override
  Future<api.MachineSummary> pairMachine(String ticket) =>
      api.pairMachine(ticket: ticket);

  @override
  Future<List<api.ProjectGroup>> listChats(String machineId) =>
      api.listChats(machineId: machineId);

  @override
  Future<List<api.BotInfo>> listBots(String machineId) =>
      api.listBots(machineId: machineId);
  @override
  Future<List<api.BotPoolChoice>> botPoolChoices(String machineId) =>
      api.botPoolChoices(machineId: machineId);
  @override
  Future<api.BotInfo> saveBot(String machineId, api.BotInfo bot) =>
      api.saveBot(machineId: machineId, bot: bot);
  @override
  api.BotEngineText botEngineText(api.BotEngine engine) =>
      api.botEngineText(engine: engine);
  @override
  List<api.BotScopeRow> botScopeRows(
    api.BotProjects projects,
    List<String> secrets,
    List<api.ProjectChoice> directories,
  ) => api.botScopeRows(
    projects: projects,
    secrets: secrets,
    directories: directories,
  );
  @override
  Future<List<api.ProjectChoice>> botProjects(String machineId) =>
      api.botProjects(machineId: machineId);
  @override
  Future<void> deleteBot(String machineId, String id) =>
      api.deleteBot(machineId: machineId, id: id);
  @override
  Future<List<String>> addChatBot(String machineId, int chatId, String botId) =>
      api.addChatBot(machineId: machineId, chatId: chatId, botId: botId);

  @override
  Future<List<api.LatestWords>> latestWords(String machineId) =>
      api.latestWords(machineId: machineId);

  @override
  Future<api.AttentionFeed> attentionList(String machineId) =>
      api.attentionList(machineId: machineId);

  @override
  Future<api.PhoneResetView> inspectReset(
    String machineId,
    String providerId,
    String accountId,
  ) => api.inspectReset(
    machineId: machineId,
    providerId: providerId,
    accountId: accountId,
  );

  @override
  Future<api.PhoneResetView> redeemReset(
    String machineId,
    String providerId,
    String accountId,
    BigInt expectedQuotaRevision,
  ) => api.redeemReset(
    machineId: machineId,
    providerId: providerId,
    accountId: accountId,
    expectedQuotaRevision: expectedQuotaRevision,
  );

  @override
  Future<api.PhoneResetView> checkReset(
    String machineId,
    String providerId,
    String accountId,
    String operationId,
    BigInt quotaRevision,
  ) => api.checkReset(
    machineId: machineId,
    providerId: providerId,
    accountId: accountId,
    operationId: operationId,
    quotaRevision: quotaRevision,
  );

  @override
  Future<api.PhoneResetView> refreshResetQuota(
    String machineId,
    String providerId,
    String accountId,
  ) => api.refreshResetQuota(
    machineId: machineId,
    providerId: providerId,
    accountId: accountId,
  );

  @override
  Stream<api.MachineUpdate> watchMachine(String machineId) =>
      _machineWatches.putIfAbsent(machineId, () => _watchMachine(machineId));

  static final Map<String, Stream<api.MachineUpdate>> _machineWatches = {};
  static final Map<String, api.MachineUpdate> _machineLinks = {};

  // The sidebar, dashboard and tools share the machine's connection.
  Stream<api.MachineUpdate> _watchMachine(String machineId) {
    api.MachineWatch? watch;
    StreamSubscription<api.MachineUpdate>? subscription;
    late final Stream<api.MachineUpdate> stream;
    late final StreamController<api.MachineUpdate> controller;
    controller = StreamController<api.MachineUpdate>.broadcast(
      onListen: () {
        final current = api.newMachineWatch();
        watch = current;
        subscription = api
            .watchMachine(machineId: machineId, watch: current)
            .listen(
              (update) {
                if (identical(_machineWatches[machineId], stream) &&
                    (update is api.MachineUpdate_Reconnecting ||
                        update is api.MachineUpdate_Ended ||
                        update is api.MachineUpdate_DataChanged &&
                            update.domain == api.PhoneChangeDomain.all)) {
                  _machineLinks[machineId] = update;
                }
                controller.add(update);
              },
              onError: controller.addError,
              onDone: controller.close,
            );
      },
      onCancel: () {
        if (identical(_machineWatches[machineId], stream)) {
          _machineWatches.remove(machineId);
          _machineLinks.remove(machineId);
        }
        final current = watch;
        if (current != null) api.cancelMachineWatch(watch: current);
        unawaited(subscription?.cancel());
      },
    );
    stream = controller.stream;
    return stream;
  }

  @override
  Future<int> chatLastMessage(String machineId, int chatId) =>
      api.chatLastMessage(machineId: machineId, chatId: chatId);
  @override
  Future<void> markChatSeen(String machineId, int chatId, int through) =>
      api.markChatSeen(machineId: machineId, chatId: chatId, through: through);
  @override
  Future<void> editChat(
    String machineId,
    int chatId,
    String expectedTitle,
    int? projectId,
    String? title,
    int lastMessageId,
  ) => api.editChat(
    machineId: machineId,
    chatId: chatId,
    expectedTitle: expectedTitle,
    projectId: projectId,
    title: title,
    lastMessageId: lastMessageId,
  );
  @override
  Future<api.ChatSidebar> chatSidebar(String machineId) =>
      api.chatSidebar(machineId: machineId);

  @override
  Future<int> placeChat(
    String machineId,
    int chatId,
    int anchorId,
    bool after,
    int revision,
  ) => api.placeChat(
    machineId: machineId,
    chatId: chatId,
    anchorId: anchorId,
    after: after,
    revision: revision,
  );

  @override
  Future<void> moveChat(
    String machineId,
    int chatId,
    int? projectId,
    int? expectedProjectId,
  ) => api.moveChat(
    machineId: machineId,
    chatId: chatId,
    projectId: projectId,
    expectedProjectId: expectedProjectId,
  );
  @override
  Future<api.ChatSummary> forkChat(
    String machineId,
    int chatId,
    int messageId,
  ) => api.forkChat(machineId: machineId, chatId: chatId, messageId: messageId);
  @override
  Future<api.AttachmentChunk> attachmentChunk(
    String machineId,
    int chatId,
    String id,
    BigInt offset,
  ) => api.attachmentChunk(
    machineId: machineId,
    chatId: chatId,
    id: id,
    offset: offset,
  );

  @override
  Future<Uint8List?> attachmentPreview(
    String machineId,
    int chatId,
    String id,
    bool expanded,
  ) => api.attachmentPreview(
    machineId: machineId,
    chatId: chatId,
    id: id,
    expanded: expanded,
  );

  @override
  Future<int> createProject(String machineId, String title) =>
      api.createProject(machineId: machineId, title: title);

  @override
  Future<int> createChat(String machineId, int? projectId) =>
      api.createChat(machineId: machineId, projectId: projectId);

  @override
  api.GoalIntent? parseGoalCommand(String text) =>
      api.parseGoalCommand(text: text);

  @override
  Future<api.ChatGoal> applyChatGoal(
    String machineId,
    int chatId,
    api.GoalIntent intent, {
    int? expectedRevision,
  }) => api.applyChatGoal(
    machineId: machineId,
    chatId: chatId,
    intent: intent,
    expectedRevision: expectedRevision,
  );

  @override
  Future<api.ChatHistory> openChat(String machineId, int chatId) =>
      api.openChat(machineId: machineId, chatId: chatId);

  @override
  Future<api.PhoneUsageLimit> readChatUsageLimit(
    String machineId, int chatId, String runId,
  ) => api.readChatUsageLimit(machineId: machineId, chatId: chatId, runId: runId);

  @override
  Future<api.PhoneUsageLimit> setChatResumeAtReset(
    String machineId, int chatId, String runId, bool on,
  ) => api.setChatResumeAtReset(
    machineId: machineId, chatId: chatId, runId: runId, on_: on,
  );

  @override
  Future<List<api.PhoneUsageAccount>> chatUsageAccounts(
    String machineId, int chatId, String runId,
  ) => api.chatUsageAccounts(machineId: machineId, chatId: chatId, runId: runId);

  @override
  Future<api.PhoneUsageLimit> resumeChatOnAccount(
    String machineId, int chatId, String runId, String accountId,
  ) => api.resumeChatOnAccount(
    machineId: machineId, chatId: chatId, runId: runId, accountId: accountId,
  );

  @override
  Future<api.EarlierRows> earlierRows(
    String machineId,
    int chatId,
    int before,
  ) => api.earlierRows(machineId: machineId, chatId: chatId, before: before);

  @override
  Future<api.DraftState> loadDraft(String machineId, int chatId) =>
      api.loadDraft(machineId: machineId, chatId: chatId);

  @override
  Future<api.DraftState> saveDraft(
    String machineId,
    int chatId,
    int expectedRevision,
    String text,
  ) => api.saveDraft(
    machineId: machineId,
    chatId: chatId,
    expectedRevision: expectedRevision,
    text: text,
  );

  @override
  Future<api.SendOutcome> sendMessage(
    String machineId,
    int chatId,
    String text,
    int draftRevision,
    List<String> attachmentIds,
    String speed, {
    String? botId,
  }) => api.sendMessage(
    machineId: machineId,
    chatId: chatId,
    text: text,
    draftRevision: draftRevision,
    attachmentIds: attachmentIds,
    speed: speed,
    botId: botId,
  );

  @override
  Future<api.SendOutcome> sendQueuedMessage(
    String machineId,
    int chatId,
    String text,
    List<String> attachmentIds,
    String speed,
    String clientId, {
    String? botId,
  }) => api.sendQueuedMessage(
    machineId: machineId,
    chatId: chatId,
    text: text,
    attachmentIds: attachmentIds,
    speed: speed,
    clientId: clientId,
    botId: botId,
  );

  @override
  Future<String> retryFailedTurn(
    String machineId,
    String request, {
    required bool readOnly,
  }) => api.retryFailedTurn(
    machineId: machineId,
    request: request,
    readOnly: readOnly,
  );

  @override
  Future<bool> steerChat(
    String machineId,
    int chatId,
    String text,
    List<String> attachmentIds,
    String clientId,
  ) => api.steerChat(
    machineId: machineId,
    chatId: chatId,
    text: text,
    attachmentIds: attachmentIds,
    clientId: clientId,
  );

  @override
  Future<bool> dismissQuestion(
    String machineId,
    String runId,
    String questionId,
  ) => api.dismissQuestion(
    machineId: machineId,
    runId: runId,
    questionId: questionId,
  );

  @override
  Future<void> answerQuestion(
    String machineId,
    int chatId,
    String questionId,
    List<List<int>> selected,
    List<String> other,
  ) => api.answerQuestion(
    machineId: machineId,
    chatId: chatId,
    questionId: questionId,
    selected: [for (final choices in selected) Uint32List.fromList(choices)],
    other: other,
  );

  @override
  Future<void> answerBotAsk(String machineId, String askId, bool allow) =>
      api.answerBotAsk(machineId: machineId, askId: askId, allow: allow);

  @override
  Future<void> stopRun(String machineId, String runId) =>
      api.stopRun(machineId: machineId, runId: runId);

  @override
  Stream<api.RunUpdate> watchRun(
    String machineId,
    int chatId,
    String runId,
    int afterSequence,
  ) {
    final watch = api.newRunWatch();
    StreamSubscription<api.RunUpdate>? subscription;
    late final StreamController<api.RunUpdate> controller;
    controller = StreamController<api.RunUpdate>(
      onListen: () {
        subscription = api
            .watchRun(
              machineId: machineId,
              chatId: chatId,
              runId: runId,
              afterSequence: afterSequence,
              watch: watch,
            )
            .listen(
              controller.add,
              onError: controller.addError,
              onDone: controller.close,
            );
      },
      onPause: () => subscription?.pause(),
      onResume: () => subscription?.resume(),
      onCancel: () async {
        api.cancelRunWatch(watch: watch);
        await subscription?.cancel();
      },
    );
    return controller.stream;
  }

  @override
  Future<List<api.AgentChoice>> agents(String machineId) =>
      api.agents(machineId: machineId);

  @override
  Future<List<api.ProviderModels>> modelMenu(String machineId) =>
      api.modelMenu(machineId: machineId);

  @override
  Future<api.ChatRuntime?> chatRuntime(String machineId, int chatId) =>
      api.chatRuntime(machineId: machineId, chatId: chatId);

  @override
  Future<api.ModelSettingsPage> loadModelSettings(
    String machineId,
    api.PhoneModelSelection_Direct model,
    int? chatId,
  ) =>
      api.loadModelSettings(machineId: machineId, model: model, chatId: chatId);

  @override
  Future<void> saveModelSettings(
    String machineId,
    api.ModelSettingsSave request,
  ) => api.saveModelSettings(machineId: machineId, request: request);

  @override
  Future<String> phoneLoadAccountModelSettings(String machineId, String targetJson) =>
      api.phoneLoadAccountModelSettings(machineId: machineId, targetJson: targetJson);

  @override
  Future<String> phoneSaveAccountModelSettings(String machineId, String requestJson) =>
      api.phoneSaveAccountModelSettings(machineId: machineId, requestJson: requestJson);

  @override
  Future<String> phoneLoadModelSettingsInheritance(String machineId, String targetJson) =>
      api.phoneLoadModelSettingsInheritance(machineId: machineId, targetJson: targetJson);

  @override
  Future<void> saveChatRuntime(
    String machineId,
    int chatId, {
    required String agentId,
    required String providerId,
    required String modelId,
    required String effort,
    api.PhoneModelSelection? modelSelection,
  }) => api.saveChatRuntime(
    machineId: machineId,
    chatId: chatId,
    agentId: agentId,
    providerId: providerId,
    modelId: modelId,
    effort: effort,
    modelSelection: modelSelection,
  );

  @override
  Future<void> saveChatAccess(
    String machineId,
    int chatId,
    api.AccessChoice access,
  ) => api.saveChatAccess(machineId: machineId, chatId: chatId, access: access);

  @override
  Future<List<api.ProjectChoice>> projects(String machineId) =>
      api.projects(machineId: machineId);

  @override
  Future<void> openProject(String machineId, int chatId, String value) =>
      api.openProject(machineId: machineId, chatId: chatId, value: value);

  @override
  Future<api.ProjectChoice> openProjectDirectory(
    String machineId,
    int? chatId,
    String path,
  ) => api.openProjectDirectory(
    machineId: machineId,
    chatId: chatId,
    path: path,
  );

  @override
  Future<api.ContextUsage?> contextUsage(String machineId, int chatId) =>
      api.contextUsage(machineId: machineId, chatId: chatId);

  @override
  Future<bool> workspaceReady(String machineId, int chatId) =>
      api.workspaceReady(machineId: machineId, chatId: chatId);

  @override
  Future<api.DeviceProfileInfo?> deviceProfile() => api.deviceProfile();

  @override
  Future<api.DeviceProfileInfo> saveDeviceName(String name) =>
      api.saveDeviceName(name: name);

  @override
  Future<api.AccountStatus> accountStatus(String machineId) =>
      api.accountStatus(machineId: machineId);

  @override
  Future<void> saveOwnerPassword({
    required String machineId,
    String? currentPassword,
    required String password,
    required String repeat,
  }) => api.saveOwnerPassword(
    machineId: machineId,
    currentPassword: currentPassword,
    password: password,
    repeat: repeat,
  );

  @override
  Future<String> notificationPage(String machineId, BigInt? after) =>
      api.notificationPage(machineId: machineId, after: after);

  @override
  Future<String> shortcutSettings() => api.shortcutSettings();
  @override
  Future<String> saveShortcutSettings(String overrides) =>
      api.saveShortcutSettings(overrides: overrides);
  @override
  Future<String> hooksList(String machineId) =>
      api.hooksList(machineId: machineId);
  @override
  Future<String> hookIdentity(String machineId) =>
      api.hookIdentity(machineId: machineId);
  @override
  Future<String> saveHook(String machineId, String request) =>
      api.saveHook(machineId: machineId, request: request);
  @override
  Future<String> enableHook(String machineId, String request) =>
      api.enableHook(machineId: machineId, request: request);
  @override
  Future<String> deleteHook(String machineId, String request) =>
      api.deleteHook(machineId: machineId, request: request);
  @override
  Future<String> duplicateHook(String machineId, String request) =>
      api.duplicateHook(machineId: machineId, request: request);
  @override
  Future<String> importHooks(String machineId, String request) =>
      api.importHooks(machineId: machineId, request: request);
  @override
  Future<String> hookActivity(String machineId, String request) =>
      api.hookActivity(machineId: machineId, request: request);
  @override
  Future<String> previewHookTest(String machineId, String id, int revision) =>
      api.previewHookTest(machineId: machineId, id: id, revision: revision);
  @override
  Future<String> testHook(String machineId, String request) =>
      api.testHook(machineId: machineId, request: request);
  @override
  Future<api.DevicePreferences> devicePreferences() => api.devicePreferences();

  @override
  Future<void> saveDevicePreferences(api.DevicePreferences value) =>
      api.saveDevicePreferences(value: value);

  @override
  Future<api.AppearanceOptions> appearanceOptions() => api.appearanceOptions();

  @override
  Future<api.AccountsPage> providerAccountsPage(String machineId) =>
      api.providerAccountsPage(machineId: machineId);

  @override
  Future<List<api.ProviderChoice>> apiKeyProviders() => api.apiKeyProviders();

  @override
  Future<String> newProviderOperationId() => api.newProviderOperationId();

  @override
  Future<String> providerAccountUsage({
    required String machineId,
    required String providerId,
    required String accountId,
  }) => api.providerAccountUsage(
    machineId: machineId,
    providerId: providerId,
    accountId: accountId,
  );

  @override
  Future<api.ProviderAccountRow> renameProviderAccount({
    required String machineId,
    required api.ProviderAccountTarget target,
    required String operationId,
    required String label,
    required bool enabled,
  }) => api.renameProviderAccount(
    machineId: machineId,
    target: target,
    operationId: operationId,
    label: label,
    enabled: enabled,
  );

  @override
  Future<api.ProviderAccountRow> replaceProviderKey({
    required String machineId,
    required api.ProviderAccountTarget target,
    required String operationId,
    required String label,
    required String credential,
  }) => api.replaceProviderKey(
    machineId: machineId,
    target: target,
    operationId: operationId,
    label: label,
    credential: credential,
  );

  @override
  Future<api.ProviderRefresh> refreshProviderAccount({
    required String machineId,
    required api.ProviderAccountTarget target,
    required String operationId,
  }) => api.refreshProviderAccount(
    machineId: machineId,
    target: target,
    operationId: operationId,
  );

  @override
  Future<api.ProviderOperations> pendingProviderOperations(String machineId) =>
      api.pendingProviderOperations(machineId: machineId);

  @override
  Future<api.ProviderOperation> providerOperationStatus({
    required String machineId,
    required String providerId,
    required String? accountId,
    required api.ProviderOperationKind kind,
    required String operationId,
  }) => api.providerOperationStatus(
    machineId: machineId,
    providerId: providerId,
    accountId: accountId,
    kind: kind,
    operationId: operationId,
  );

  @override
  Future<List<api.ProviderSignInMethod>> providerSignInMethods() =>
      api.providerSignInMethods();

  @override
  Future<api.ProviderSignInAttempt> startProviderSignIn({
    required String machineId,
    required api.ProviderSignInIntent intent,
  }) => api.startProviderSignIn(machineId: machineId, intent: intent);

  @override
  Future<api.ProviderSignInAttempt> providerSignInStatus({
    required String machineId,
    required api.ProviderSignInIntent intent,
  }) => api.providerSignInStatus(machineId: machineId, intent: intent);

  @override
  Future<void> submitProviderSignInRedirect({
    required String machineId,
    required api.ProviderSignInIntent intent,
    required String redirectUrl,
  }) => api.submitProviderSignInRedirect(
    machineId: machineId,
    intent: intent,
    redirectUrl: redirectUrl,
  );

  @override
  Future<void> setProviderAccountEnabled({
    required String machineId,
    required String providerId,
    required String accountId,
    required String label,
    required bool enabled,
    required int revision,
  }) => api.setProviderAccountEnabled(
    machineId: machineId,
    providerId: providerId,
    accountId: accountId,
    label: label,
    enabled: enabled,
    revision: revision,
  );

  @override
  Future<void> connectApiKeyAccount({
    required String machineId,
    required String providerId,
    required String label,
    required String credential,
  }) => api.connectApiKeyAccount(
    machineId: machineId,
    providerId: providerId,
    label: label,
    credential: credential,
  );

  @override
  Future<List<api.PoolRow>> poolRows(String machineId) =>
      api.poolsList(machineId: machineId);

  @override
  Future<List<api.AgentRow>> agentRows(String machineId) =>
      api.agentsList(machineId: machineId);

  @override
  Future<api.AgentEditor> loadAgentEditor(String machineId, String id) =>
      api.loadAgentEditor(machineId: machineId, id: id);

  @override
  Future<void> saveAgentEditor(
    String machineId,
    api.AgentEditor request, {
    bool delete = false,
  }) => api.saveAgentEditor(
    machineId: machineId,
    request: request,
    delete: delete,
  );

  @override
  Future<void> duplicateAgent(String machineId, String id, int revision) =>
      api.duplicateAgent(machineId: machineId, id: id, revision: revision);

  @override
  Future<String> transcribeRecording(
    String machineId,
    int chatId,
    Uint8List bytes,
  ) => api.transcribeRecording(
    machineId: machineId,
    chatId: chatId,
    bytes: bytes,
  );

  @override
  Future<api.MediaPreferences> loadMediaPreferences(String machineId) =>
      api.loadMediaPreferences(machineId: machineId);

  @override
  Future<int> saveMediaPreferences(
    String machineId,
    api.MediaPreferences request,
  ) => api.saveMediaPreferences(machineId: machineId, request: request);

  @override
  Future<List<api.ToolRuleRow>> toolRules(String machineId) =>
      api.toolRules(machineId: machineId);

  @override
  Future<List<api.ToolRuleChoice>> toolRuleChoices(String machineId) =>
      api.toolRuleChoices(machineId: machineId);

  @override
  Future<void> updateToolRule({
    required String machineId,
    required String tool,
    required bool enabled,
    required bool granted,
    required api.PhoneRule choice,
  }) => api.updateToolRule(
    machineId: machineId,
    tool: tool,
    enabled: enabled,
    granted: granted,
    choice: choice,
  );

  @override
  Future<bool> internet(String machineId) => api.internet(machineId: machineId);

  @override
  Future<void> setInternet(String machineId, bool enabled) =>
      api.setInternet(machineId: machineId, enabled: enabled);

  @override
  Future<api.PhoneUsageReport> usageReport(
    String machineId,
    api.PhoneUsageQuery query,
  ) => api.usageReport(machineId: machineId, query: query);

  @override
  Future<api.PhoneUsageRequestPage> usageRequests(
    String machineId,
    api.PhoneUsageQuery query,
  ) => api.usageRequests(machineId: machineId, query: query);

  @override
  Future<api.PhoneUsageRequest> usageRequest(
    String machineId,
    api.PhoneUsageQuery query,
    api.UsageCursor selected,
  ) => api.usageRequest(machineId: machineId, query: query, selected: selected);

  @override
  Future<api.PhoneUsageExport> exportUsageReport(
    String machineId,
    api.PhoneUsageQuery query,
    api.UsageExportFormat format,
  ) =>
      api.exportUsageReport(machineId: machineId, query: query, format: format);

  @override
  Future<List<api.UsageRangeChoice>> usageRanges() => api.usageRanges();

  @override
  Future<api.UsageSummary> usageSummary({
    required String machineId,
    required int days,
    String? providerId,
    String search = '',
  }) => api.usageSummary(
    machineId: machineId,
    days: days,
    providerId: providerId,
    search: search,
  );

  @override
  Future<List<api.UsageAccountRow>> usageAccounts(String machineId) =>
      api.usageAccounts(machineId: machineId);

  @override
  Future<api.MemorySettingsView> memorySettings(String machineId) =>
      api.memorySettings(machineId: machineId);

  @override
  Future<void> saveMemorySettings(
    String machineId,
    api.MemorySettingsView request,
  ) => api.saveMemorySettings(machineId: machineId, request: request);

  @override
  Future<api.SavedMemoriesPage> savedMemories({
    required String machineId,
    required int chatId,
    required String query,
    String? after,
  }) => api.savedMemories(
    machineId: machineId,
    chatId: chatId,
    query: query,
    after: after,
  );

  @override
  Future<void> saveSavedMemory({
    required String machineId,
    required int chatId,
    required api.SavedMemoryRow record,
    required String title,
    required String content,
    bool delete = false,
  }) => api.saveSavedMemory(
    machineId: machineId,
    chatId: chatId,
    record: record,
    title: title,
    content: content,
    delete: delete,
  );

  @override
  Future<String> memoryFile(String machineId) =>
      api.memoryFile(machineId: machineId);

  @override
  Future<api.InstructionsView> loadInstructions(String machineId) =>
      api.loadInstructions(machineId: machineId);

  @override
  Future<void> saveInstructions(String machineId, int revision, String text) =>
      api.saveInstructions(
        machineId: machineId,
        revision: revision,
        text: text,
      );

  @override
  Future<void> saveMemoryFile(String machineId, String expected, String text) =>
      api.saveMemoryFile(machineId: machineId, expected: expected, text: text);

  @override
  Future<void> setDefaultMachine(String machineId) =>
      api.setDefaultMachine(machineId: machineId);

  @override
  Future<void> clearDefaultMachine() => api.clearDefaultMachine();

  @override
  Future<void> forgetMachine(String machineId) =>
      api.forgetMachine(machineId: machineId);

  @override
  Future<List<api.DeviceRow>> pairedDevices(String machineId) =>
      api.pairedDevices(machineId: machineId);

  @override
  Future<bool> revokeDevice({
    required String machineId,
    required String deviceId,
  }) => api.revokeDevice(machineId: machineId, deviceId: deviceId);

  @override
  Future<api.PairingOfferView> createPairingOffer(String machineId) =>
      api.createPairingOffer(machineId: machineId);

  @override
  Future<api.DiagnosticsView> diagnostics(String machineId) =>
      api.diagnostics(machineId: machineId);

  @override
  Future<List<api.ScheduleRow>> schedulesList(String machineId) =>
      api.schedulesList(machineId: machineId);

  @override
  Future<void> setSchedulePaused({
    required String machineId,
    required String id,
    required int revision,
    required bool paused,
  }) => api.setSchedulePaused(
    machineId: machineId,
    id: id,
    revision: revision,
    paused: paused,
  );

  @override
  Future<void> removeSchedule({
    required String machineId,
    required String id,
    required int revision,
  }) => api.removeSchedule(machineId: machineId, id: id, revision: revision);

  @override
  Future<api.PhoneSkillPage> skillsList(
    String machineId, {
    api.PhoneSkillListingScope scope =
        const api.PhoneSkillListingScope.personal(),
    int limit = 100,
    String? cursor,
  }) => api.skillsList(
    machineId: machineId,
    scope: scope,
    limit: limit,
    cursor: cursor,
  );

  @override
  Future<void> updateSkill(String machineId, api.PhoneSkillTarget target) =>
      api.updateSkill(machineId: machineId, target: target);

  @override
  Future<void> removeSkill(String machineId, api.PhoneSkillTarget target) =>
      api.removeSkill(machineId: machineId, target: target);

  @override
  Future<void> transferSkill(
    String machineId,
    api.PhoneSkillTarget source,
    api.PhoneSkillTarget destination, {
    required bool removeOriginal,
  }) => api.transferSkill(
    machineId: machineId,
    source: source,
    destination: destination,
    removeOriginal: removeOriginal,
  );

  @override
  Future<String> previewSkills(String machineId, String source) =>
      api.previewSkills(machineId: machineId, source: source);

  @override
  Future<void> installSkill(String machineId, String request) =>
      api.installSkill(machineId: machineId, request: request);

  @override
  Future<void> setSkillEnabled({
    required String machineId,
    required String name,
    required bool enabled,
  }) => api.setSkillEnabled(machineId: machineId, name: name, enabled: enabled);

  @override
  Future<void> deleteProviderAccount({
    required String machineId,
    required String providerId,
    required String accountId,
  }) => api.deleteProviderAccount(
    machineId: machineId,
    providerId: providerId,
    accountId: accountId,
  );

  @override
  Future<api.AttachmentInfo> uploadAttachment(
    String machineId,
    int chatId,
    String name,
    String contentType,
    List<int> bytes,
  ) => api.uploadAttachment(
    machineId: machineId,
    chatId: chatId,
    name: name,
    contentType: contentType,
    bytes: bytes,
  );

  @override
  Future<String> poolForm(String machineId) =>
      api.poolForm(machineId: machineId);
  @override
  Future<void> savePool(String machineId, String request) =>
      api.savePool(machineId: machineId, request: request);
  @override
  Future<String> machineDefaults(String machineId) =>
      api.machineDefaults(machineId: machineId);
  @override
  Future<void> saveMachineDefaults(String machineId, String request) =>
      api.saveMachineDefaults(machineId: machineId, request: request);
  @override
  Future<String> newScheduleId(String machineId) =>
      api.newScheduleId(machineId: machineId);
  @override
  Future<void> saveSchedule(String machineId, String request) =>
      api.saveSchedule(machineId: machineId, request: request);
  @override
  Future<String> resolveScheduleTime(String machineId, String request) =>
      api.resolveScheduleTime(machineId: machineId, request: request);

  @override
  Future<String> providerTools(String machineId) =>
      api.providerTools(machineId: machineId);

  @override
  Future<void> updateProviderTool(String machineId, String request) =>
      api.updateProviderTool(machineId: machineId, request: request);

  @override
  Future<api.PhoneConnectorDetail> saveConnector(
    String machineId,
    String request,
  ) => api.saveConnector(machineId: machineId, request: request);

  @override
  Future<api.PhoneConnectorDetail> connectorDetail(
    String machineId,
    String connectionId,
  ) => api.connectorDetail(machineId: machineId, connectionId: connectionId);

  @override
  Future<api.PhoneConnectorDelivery> testConnectorMessage(
    String machineId,
    api.PhoneConnectorTest request,
  ) => api.testConnectorMessage(machineId: machineId, request: request);

  @override
  Future<api.PhoneConnectorActivityPage> connectorActivity(
    String machineId,
    String connectionId,
    int after,
    int limit,
  ) => api.connectorActivity(
    machineId: machineId,
    connectionId: connectionId,
    after: after,
    limit: limit,
  );

  @override
  Future<api.PhoneSenderGrantPage> connectorSenderGrants(
    String machineId,
    String connectionId,
    String? after,
    int limit,
  ) => api.connectorSenderGrants(
    machineId: machineId,
    connectionId: connectionId,
    after: after,
    limit: limit,
  );

  @override
  Future<api.PhoneSenderGrantReceipt> saveConnectorSenderGrant(
    String machineId,
    String request,
  ) => api.saveConnectorSenderGrant(machineId: machineId, request: request);

  @override
  Future<void> revokeConnectorSenderGrant(
    String machineId,
    String grantId,
    int expectedRevision,
    bool confirmed,
  ) => api.revokeConnectorSenderGrant(
    machineId: machineId,
    grantId: grantId,
    expectedRevision: expectedRevision,
    confirmed: confirmed,
  );

  @override
  Future<void> installExtension(String machineId, String request) =>
      api.installExtension(machineId: machineId, request: request);

  @override
  Future<api.PhoneMcpServer> saveMcpServer(String machineId, String request) =>
      api.saveMcpServer(machineId: machineId, request: request);

  @override
  Future<api.PhoneExtensionPage> extensionsList(
    String machineId, {
    String? after,
  }) => api.extensionsList(machineId: machineId, after: after);

  @override
  Future<api.PhoneExtensionView> configureExtension(
    String machineId,
    api.PhoneExtensionRef reference, {
    required bool enabled,
    required List<String> grantedTools,
    required bool instructionsGranted,
  }) => api.configureExtension(
    machineId: machineId,
    reference: reference,
    enabled: enabled,
    grantedTools: grantedTools,
    instructionsGranted: instructionsGranted,
  );

  @override
  Future<api.PhoneExtensionVersionPage> extensionVersions(
    String machineId,
    api.PhoneExtensionRef reference, {
    int? before,
  }) => api.extensionVersions(
    machineId: machineId,
    reference: reference,
    before: before,
  );

  @override
  Future<api.PhoneExtensionView> rollbackExtension(
    String machineId,
    api.PhoneExtensionRef reference,
    int versionRevision,
  ) => api.rollbackExtension(
    machineId: machineId,
    reference: reference,
    versionRevision: versionRevision,
  );

  @override
  Future<void> uninstallExtension(
    String machineId,
    api.PhoneExtensionRef reference,
  ) => api.uninstallExtension(machineId: machineId, reference: reference);

  @override
  Future<api.PhoneMcpPage> mcpList(String machineId, {String? after}) =>
      api.mcpList(machineId: machineId, after: after);

  @override
  Future<api.PhoneMcpServer> configureMcpServer(
    String machineId,
    api.PhoneMcpRef reference, {
    required bool enabled,
    required List<String> grantedTools,
  }) => api.configureMcpServer(
    machineId: machineId,
    reference: reference,
    enabled: enabled,
    grantedTools: grantedTools,
  );

  @override
  Future<api.PhoneMcpServer> discoverMcpTools(
    String machineId,
    api.PhoneMcpRef reference,
    String operationId,
  ) => api.discoverMcpTools(
    machineId: machineId,
    reference: reference,
    operationId: operationId,
  );

  @override
  Future<api.PhoneMcpDiscovery> inspectMcpDiscovery(
    String machineId,
    api.PhoneMcpRef reference,
    String operationId,
  ) => api.inspectMcpDiscovery(
    machineId: machineId,
    reference: reference,
    operationId: operationId,
  );

  @override
  Future<void> removeMcpServer(String machineId, api.PhoneMcpRef reference) =>
      api.removeMcpServer(machineId: machineId, reference: reference);

  @override
  Future<String> secretAudit(String machineId, String id, {int? before}) =>
      api.secretAudit(machineId: machineId, id: id, before: before);

  @override
  Future<String> secretConsumerCandidates(
    String machineId, {
    String? projectDirectoryId,
    String? after,
  }) => api.secretConsumerCandidates(
    machineId: machineId,
    projectDirectoryId: projectDirectoryId,
    after: after,
  );

  @override
  Future<api.SecretRow> saveSecretConsumers(
    String machineId,
    api.SecretRow selected,
    String consumers,
  ) => api.saveSecretConsumers(
    machineId: machineId,
    selected: selected,
    consumers: consumers,
  );

  @override
  Future<List<api.ConnectorRow>> connectorsList(String machineId) =>
      api.connectorsList(machineId: machineId);

  @override
  Future<List<api.SecretRow>> secretsList(String machineId) =>
      api.secretsList(machineId: machineId);

  @override
  Future<List<api.SecretRow>> projectSecrets(String machineId, int projectId) =>
      api.projectSecrets(machineId: machineId, projectId: projectId);

  @override
  Future<String> diagnosticsBundle(String machineId) =>
      api.diagnosticsBundle(machineId: machineId);

  @override
  Future<String> checkNetworkSettings(String machineId, int revision) =>
      api.checkNetworkSettings(machineId: machineId, revision: revision);

  @override
  Future<api.SavedFilePage> savedFiles(
    String machineId,
    String directoryId,
    String? after,
  ) => api.savedFiles(
    machineId: machineId,
    directoryId: directoryId,
    after: after,
  );

  @override
  Future<api.AttachmentInfo> attachSavedFile(
    String machineId,
    int chatId,
    int expectedRevision,
    String directoryId,
    String id, {
    required bool copyToChat,
  }) => api.attachSavedFile(
    machineId: machineId,
    chatId: chatId,
    expectedRevision: expectedRevision,
    directoryId: directoryId,
    id: id,
    copyToChat: copyToChat,
  );

  @override
  Future<String> retireSavedFile(
    String machineId,
    String directoryId,
    String id,
  ) => api.retireSavedFile(
    machineId: machineId,
    directoryId: directoryId,
    id: id,
  );

  @override
  Future<Uint8List?> savedFilePreview(
    String machineId,
    String directoryId,
    String id,
    bool expanded,
  ) => api.savedFilePreview(
    machineId: machineId,
    directoryId: directoryId,
    id: id,
    expanded: expanded,
  );

  @override
  Future<api.AttachmentChunk> savedFileChunk(
    String machineId,
    String directoryId,
    String id,
    BigInt offset,
  ) => api.savedFileChunk(
    machineId: machineId,
    directoryId: directoryId,
    id: id,
    offset: offset,
  );

  @override
  Future<api.PhoneCheckout> phoneCheckout(String machineId, int chatId) =>
      api.phoneCheckout(machineId: machineId, chatId: chatId);
  @override
  Future<void> phoneSelectCheckout(
    String machineId,
    int chatId, {
    api.PhoneBranch? branch,
    String? worktree,
  }) => api.phoneSelectCheckout(
    machineId: machineId,
    chatId: chatId,
    branch: branch,
    worktree: worktree,
  );
  @override
  Future<api.PhoneDirectory> phoneFiles(
    String machineId,
    int chatId,
    String path,
  ) => api.phoneFiles(machineId: machineId, chatId: chatId, path: path);
  @override
  Future<api.PhoneFile> phoneOpenFile(
    String machineId,
    int chatId,
    String path,
  ) => api.phoneOpenFile(machineId: machineId, chatId: chatId, path: path);
  @override
  Future<api.PhoneFile> phoneSaveFile(
    String machineId,
    int chatId,
    api.PhoneFile file,
  ) => api.phoneSaveFile(machineId: machineId, chatId: chatId, file: file);
  @override
  Future<api.PhoneTerminalView> phoneStartTerminal(
    String machineId,
    int chatId,
    String operationId,
    int cols,
    int rows,
  ) => api.phoneStartTerminal(
    machineId: machineId,
    chatId: chatId,
    operationId: operationId,
    cols: cols,
    rows: rows,
  );
  @override
  Future<api.PhoneTerminalView> phoneReadTerminal(
    String machineId,
    int chatId,
    String sessionId,
  ) => api.phoneReadTerminal(
    machineId: machineId,
    chatId: chatId,
    sessionId: sessionId,
  );
  @override
  Future<api.PhoneTerminalView> phoneTerminalInput(
    String machineId,
    int chatId,
    String sessionId,
    BigInt sequence,
    String text, {
    bool close = false,
  }) => api.phoneTerminalInput(
    machineId: machineId,
    chatId: chatId,
    sessionId: sessionId,
    sequence: sequence,
    text: text,
    close: close,
  );
  @override
  Future<api.PhoneTerminalView> phoneResizeTerminal(
    String machineId,
    int chatId,
    String sessionId,
    BigInt sequence,
    int cols,
    int rows,
  ) => api.phoneResizeTerminal(
    machineId: machineId,
    chatId: chatId,
    sessionId: sessionId,
    sequence: sequence,
    cols: cols,
    rows: rows,
  );
  @override
  Future<List<api.PhoneWorker>> phoneSubagents(String machineId, int chatId) =>
      api.phoneSubagents(machineId: machineId, chatId: chatId);

  @override
  Future<String> phoneBrowserProfiles(String machineId) =>
      api.phoneBrowserProfiles(machineId: machineId);

  @override
  Future<String> phoneChangeBrowserProfiles(String machineId, String requestJson) =>
      api.phoneChangeBrowserProfiles(machineId: machineId, requestJson: requestJson);

  @override
  Future<api.PhoneSubagentBar> phoneSubagentBar(
    String machineId, int chatId, int? viewingWorkerChat,
  ) => api.phoneSubagentBar(
    machineId: machineId, chatId: chatId, viewingWorkerChat: viewingWorkerChat,
  );
  @override
  Stream<api.PhoneBrowserUpdate> phoneWatchBrowser(
    String machineId, {
    String profile = 'sandbox',
  }) {
    final watch = api.newBrowserWatch();
    StreamSubscription<api.PhoneBrowserUpdate>? subscription;
    late final StreamController<api.PhoneBrowserUpdate> controller;
    controller = StreamController<api.PhoneBrowserUpdate>(
      onListen: () {
        subscription = api
            .phoneWatchBrowser(
              machineId: machineId,
              profile: profile,
              watch: watch,
            )
            .listen(
              controller.add,
              onError: controller.addError,
              onDone: controller.close,
            );
      },
      onCancel: () async {
        api.cancelBrowserWatch(watch: watch);
        await subscription?.cancel();
      },
    );
    return controller.stream;
  }

  @override
  Future<api.PhoneBrowserView> phoneBrowserControl(
    String machineId,
    bool take,
    List<int> lease, {
    String profile = 'sandbox',
  }) => api.phoneBrowserControl(
    machineId: machineId,
    profile: profile,
    take: take,
    lease: Uint8List.fromList(lease),
  );
  @override
  Future<api.PhoneBrowserView> phoneBrowserInput(
    String machineId,
    List<int> lease,
    api.PhoneBrowserAction action, {
    String profile = 'sandbox',
    String text = '',
    double x = 0,
    double y = 0,
  }) => api.phoneBrowserInput(
    machineId: machineId,
    profile: profile,
    lease: Uint8List.fromList(lease),
    action: action,
    text: text,
    x: x,
    y: y,
  );
  @override
  Future<api.PhoneBrowserView> phoneBrowserGrant(
    String machineId,
    String profile,
    String grant,
  ) => api.phoneBrowserGrant(
    machineId: machineId,
    profile: profile,
    grant: grant,
  );
  @override
  Future<api.RunHistoryPage> runsList(
    String machineId, {
    required int from,
    required int to,
    int? before,
    required int limit,
  }) => api.runsList(
    machineId: machineId,
    from: from,
    to: to,
    before: before,
    limit: limit,
  );
  @override
  Future<void> attentionDismiss(String machineId, String eventId) =>
      api.attentionDismiss(machineId: machineId, eventId: eventId);
  @override
  Future<void> schedulePause(String machineId, String scheduleId) =>
      api.schedulePause(machineId: machineId, scheduleId: scheduleId);
  @override
  Future<void> connectorReconnect(String machineId, String connectionId) =>
      api.connectorReconnect(machineId: machineId, connectionId: connectionId);
  @override
  Future<List<api.ProjectName>> projectNames(String machineId) =>
      api.projectNames(machineId: machineId);
  @override
  Future<List<api.BotChangeInfo>> listBotChanges(String machineId) =>
      api.listBotChanges(machineId: machineId);
  @override
  Future<void> discardBotChanges(
    String machineId,
    String botId,
    String projectId,
  ) => api.discardBotChanges(
    machineId: machineId,
    botId: botId,
    projectId: projectId,
  );
  @override
  Future<String> mergeBotChanges(
    String machineId,
    String botId,
    String projectId,
  ) => api.mergeBotChanges(
    machineId: machineId,
    botId: botId,
    projectId: projectId,
  );
}
