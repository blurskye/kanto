// GENERATED CODE - DO NOT MODIFY BY HAND
// coverage:ignore-file
// ignore_for_file: type=lint
// ignore_for_file: unused_element, deprecated_member_use, deprecated_member_use_from_same_package, use_function_type_syntax_for_parameters, unnecessary_const, avoid_init_to_null, invalid_override_different_default_values_named, prefer_expression_function_bodies, annotate_overrides, invalid_annotation_target, unnecessary_question_mark

part of 'api.dart';

// **************************************************************************
// FreezedGenerator
// **************************************************************************

// dart format off
T _$identity<T>(T value) => value;
/// @nodoc
mixin _$AttentionKind {





@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is AttentionKind);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'AttentionKind()';
}


}

/// @nodoc
class $AttentionKindCopyWith<$Res>  {
$AttentionKindCopyWith(AttentionKind _, $Res Function(AttentionKind) __);
}


/// Adds pattern-matching-related methods to [AttentionKind].
extension AttentionKindPatterns on AttentionKind {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( AttentionKind_BotAsk value)?  botAsk,TResult Function( AttentionKind_Question value)?  question,TResult Function( AttentionKind_FailedRun value)?  failedRun,TResult Function( AttentionKind_Changes value)?  changes,TResult Function( AttentionKind_ConnectorDown value)?  connectorDown,TResult Function( AttentionKind_ScheduleBlocked value)?  scheduleBlocked,TResult Function( AttentionKind_ScheduleResult value)?  scheduleResult,TResult Function( AttentionKind_SecretExpiring value)?  secretExpiring,TResult Function( AttentionKind_AccountSignIn value)?  accountSignIn,TResult Function( AttentionKind_QuotaLow value)?  quotaLow,TResult Function( AttentionKind_ResetExpiring value)?  resetExpiring,required TResult orElse(),}){
final _that = this;
switch (_that) {
case AttentionKind_BotAsk() when botAsk != null:
return botAsk(_that);case AttentionKind_Question() when question != null:
return question(_that);case AttentionKind_FailedRun() when failedRun != null:
return failedRun(_that);case AttentionKind_Changes() when changes != null:
return changes(_that);case AttentionKind_ConnectorDown() when connectorDown != null:
return connectorDown(_that);case AttentionKind_ScheduleBlocked() when scheduleBlocked != null:
return scheduleBlocked(_that);case AttentionKind_ScheduleResult() when scheduleResult != null:
return scheduleResult(_that);case AttentionKind_SecretExpiring() when secretExpiring != null:
return secretExpiring(_that);case AttentionKind_AccountSignIn() when accountSignIn != null:
return accountSignIn(_that);case AttentionKind_QuotaLow() when quotaLow != null:
return quotaLow(_that);case AttentionKind_ResetExpiring() when resetExpiring != null:
return resetExpiring(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( AttentionKind_BotAsk value)  botAsk,required TResult Function( AttentionKind_Question value)  question,required TResult Function( AttentionKind_FailedRun value)  failedRun,required TResult Function( AttentionKind_Changes value)  changes,required TResult Function( AttentionKind_ConnectorDown value)  connectorDown,required TResult Function( AttentionKind_ScheduleBlocked value)  scheduleBlocked,required TResult Function( AttentionKind_ScheduleResult value)  scheduleResult,required TResult Function( AttentionKind_SecretExpiring value)  secretExpiring,required TResult Function( AttentionKind_AccountSignIn value)  accountSignIn,required TResult Function( AttentionKind_QuotaLow value)  quotaLow,required TResult Function( AttentionKind_ResetExpiring value)  resetExpiring,}){
final _that = this;
switch (_that) {
case AttentionKind_BotAsk():
return botAsk(_that);case AttentionKind_Question():
return question(_that);case AttentionKind_FailedRun():
return failedRun(_that);case AttentionKind_Changes():
return changes(_that);case AttentionKind_ConnectorDown():
return connectorDown(_that);case AttentionKind_ScheduleBlocked():
return scheduleBlocked(_that);case AttentionKind_ScheduleResult():
return scheduleResult(_that);case AttentionKind_SecretExpiring():
return secretExpiring(_that);case AttentionKind_AccountSignIn():
return accountSignIn(_that);case AttentionKind_QuotaLow():
return quotaLow(_that);case AttentionKind_ResetExpiring():
return resetExpiring(_that);}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( AttentionKind_BotAsk value)?  botAsk,TResult? Function( AttentionKind_Question value)?  question,TResult? Function( AttentionKind_FailedRun value)?  failedRun,TResult? Function( AttentionKind_Changes value)?  changes,TResult? Function( AttentionKind_ConnectorDown value)?  connectorDown,TResult? Function( AttentionKind_ScheduleBlocked value)?  scheduleBlocked,TResult? Function( AttentionKind_ScheduleResult value)?  scheduleResult,TResult? Function( AttentionKind_SecretExpiring value)?  secretExpiring,TResult? Function( AttentionKind_AccountSignIn value)?  accountSignIn,TResult? Function( AttentionKind_QuotaLow value)?  quotaLow,TResult? Function( AttentionKind_ResetExpiring value)?  resetExpiring,}){
final _that = this;
switch (_that) {
case AttentionKind_BotAsk() when botAsk != null:
return botAsk(_that);case AttentionKind_Question() when question != null:
return question(_that);case AttentionKind_FailedRun() when failedRun != null:
return failedRun(_that);case AttentionKind_Changes() when changes != null:
return changes(_that);case AttentionKind_ConnectorDown() when connectorDown != null:
return connectorDown(_that);case AttentionKind_ScheduleBlocked() when scheduleBlocked != null:
return scheduleBlocked(_that);case AttentionKind_ScheduleResult() when scheduleResult != null:
return scheduleResult(_that);case AttentionKind_SecretExpiring() when secretExpiring != null:
return secretExpiring(_that);case AttentionKind_AccountSignIn() when accountSignIn != null:
return accountSignIn(_that);case AttentionKind_QuotaLow() when quotaLow != null:
return quotaLow(_that);case AttentionKind_ResetExpiring() when resetExpiring != null:
return resetExpiring(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function( String askId,  String runId,  String botName,  String action,  String? command,  String scope)?  botAsk,TResult Function( String questionId,  List<QuestionPrompt> prompts)?  question,TResult Function( String runId,  String title,  String message,  PlatformInt64 settledAt)?  failedRun,TResult Function( String botId,  String projectId,  String revision,  int files,  int added,  int removed)?  changes,TResult Function( String connectionId,  String service,  String status,  String explanation)?  connectorDown,TResult Function( String scheduleId,  String title,  String reason)?  scheduleBlocked,TResult Function( String occurrenceId,  String title,  PlatformInt64 messageId)?  scheduleResult,TResult Function( String name,  PlatformInt64? expiresAt,  SecretCondition state)?  secretExpiring,TResult Function( AttentionAccount account)?  accountSignIn,TResult Function( AttentionAccount account,  String window,  double usedPercent,  PlatformInt64? resetsAt)?  quotaLow,TResult Function( AttentionAccount account,  String benefitId,  PlatformInt64 expiresAt)?  resetExpiring,required TResult orElse(),}) {final _that = this;
switch (_that) {
case AttentionKind_BotAsk() when botAsk != null:
return botAsk(_that.askId,_that.runId,_that.botName,_that.action,_that.command,_that.scope);case AttentionKind_Question() when question != null:
return question(_that.questionId,_that.prompts);case AttentionKind_FailedRun() when failedRun != null:
return failedRun(_that.runId,_that.title,_that.message,_that.settledAt);case AttentionKind_Changes() when changes != null:
return changes(_that.botId,_that.projectId,_that.revision,_that.files,_that.added,_that.removed);case AttentionKind_ConnectorDown() when connectorDown != null:
return connectorDown(_that.connectionId,_that.service,_that.status,_that.explanation);case AttentionKind_ScheduleBlocked() when scheduleBlocked != null:
return scheduleBlocked(_that.scheduleId,_that.title,_that.reason);case AttentionKind_ScheduleResult() when scheduleResult != null:
return scheduleResult(_that.occurrenceId,_that.title,_that.messageId);case AttentionKind_SecretExpiring() when secretExpiring != null:
return secretExpiring(_that.name,_that.expiresAt,_that.state);case AttentionKind_AccountSignIn() when accountSignIn != null:
return accountSignIn(_that.account);case AttentionKind_QuotaLow() when quotaLow != null:
return quotaLow(_that.account,_that.window,_that.usedPercent,_that.resetsAt);case AttentionKind_ResetExpiring() when resetExpiring != null:
return resetExpiring(_that.account,_that.benefitId,_that.expiresAt);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function( String askId,  String runId,  String botName,  String action,  String? command,  String scope)  botAsk,required TResult Function( String questionId,  List<QuestionPrompt> prompts)  question,required TResult Function( String runId,  String title,  String message,  PlatformInt64 settledAt)  failedRun,required TResult Function( String botId,  String projectId,  String revision,  int files,  int added,  int removed)  changes,required TResult Function( String connectionId,  String service,  String status,  String explanation)  connectorDown,required TResult Function( String scheduleId,  String title,  String reason)  scheduleBlocked,required TResult Function( String occurrenceId,  String title,  PlatformInt64 messageId)  scheduleResult,required TResult Function( String name,  PlatformInt64? expiresAt,  SecretCondition state)  secretExpiring,required TResult Function( AttentionAccount account)  accountSignIn,required TResult Function( AttentionAccount account,  String window,  double usedPercent,  PlatformInt64? resetsAt)  quotaLow,required TResult Function( AttentionAccount account,  String benefitId,  PlatformInt64 expiresAt)  resetExpiring,}) {final _that = this;
switch (_that) {
case AttentionKind_BotAsk():
return botAsk(_that.askId,_that.runId,_that.botName,_that.action,_that.command,_that.scope);case AttentionKind_Question():
return question(_that.questionId,_that.prompts);case AttentionKind_FailedRun():
return failedRun(_that.runId,_that.title,_that.message,_that.settledAt);case AttentionKind_Changes():
return changes(_that.botId,_that.projectId,_that.revision,_that.files,_that.added,_that.removed);case AttentionKind_ConnectorDown():
return connectorDown(_that.connectionId,_that.service,_that.status,_that.explanation);case AttentionKind_ScheduleBlocked():
return scheduleBlocked(_that.scheduleId,_that.title,_that.reason);case AttentionKind_ScheduleResult():
return scheduleResult(_that.occurrenceId,_that.title,_that.messageId);case AttentionKind_SecretExpiring():
return secretExpiring(_that.name,_that.expiresAt,_that.state);case AttentionKind_AccountSignIn():
return accountSignIn(_that.account);case AttentionKind_QuotaLow():
return quotaLow(_that.account,_that.window,_that.usedPercent,_that.resetsAt);case AttentionKind_ResetExpiring():
return resetExpiring(_that.account,_that.benefitId,_that.expiresAt);}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function( String askId,  String runId,  String botName,  String action,  String? command,  String scope)?  botAsk,TResult? Function( String questionId,  List<QuestionPrompt> prompts)?  question,TResult? Function( String runId,  String title,  String message,  PlatformInt64 settledAt)?  failedRun,TResult? Function( String botId,  String projectId,  String revision,  int files,  int added,  int removed)?  changes,TResult? Function( String connectionId,  String service,  String status,  String explanation)?  connectorDown,TResult? Function( String scheduleId,  String title,  String reason)?  scheduleBlocked,TResult? Function( String occurrenceId,  String title,  PlatformInt64 messageId)?  scheduleResult,TResult? Function( String name,  PlatformInt64? expiresAt,  SecretCondition state)?  secretExpiring,TResult? Function( AttentionAccount account)?  accountSignIn,TResult? Function( AttentionAccount account,  String window,  double usedPercent,  PlatformInt64? resetsAt)?  quotaLow,TResult? Function( AttentionAccount account,  String benefitId,  PlatformInt64 expiresAt)?  resetExpiring,}) {final _that = this;
switch (_that) {
case AttentionKind_BotAsk() when botAsk != null:
return botAsk(_that.askId,_that.runId,_that.botName,_that.action,_that.command,_that.scope);case AttentionKind_Question() when question != null:
return question(_that.questionId,_that.prompts);case AttentionKind_FailedRun() when failedRun != null:
return failedRun(_that.runId,_that.title,_that.message,_that.settledAt);case AttentionKind_Changes() when changes != null:
return changes(_that.botId,_that.projectId,_that.revision,_that.files,_that.added,_that.removed);case AttentionKind_ConnectorDown() when connectorDown != null:
return connectorDown(_that.connectionId,_that.service,_that.status,_that.explanation);case AttentionKind_ScheduleBlocked() when scheduleBlocked != null:
return scheduleBlocked(_that.scheduleId,_that.title,_that.reason);case AttentionKind_ScheduleResult() when scheduleResult != null:
return scheduleResult(_that.occurrenceId,_that.title,_that.messageId);case AttentionKind_SecretExpiring() when secretExpiring != null:
return secretExpiring(_that.name,_that.expiresAt,_that.state);case AttentionKind_AccountSignIn() when accountSignIn != null:
return accountSignIn(_that.account);case AttentionKind_QuotaLow() when quotaLow != null:
return quotaLow(_that.account,_that.window,_that.usedPercent,_that.resetsAt);case AttentionKind_ResetExpiring() when resetExpiring != null:
return resetExpiring(_that.account,_that.benefitId,_that.expiresAt);case _:
  return null;

}
}

}

/// @nodoc


class AttentionKind_BotAsk extends AttentionKind {
  const AttentionKind_BotAsk({required this.askId, required this.runId, required this.botName, required this.action, this.command, required this.scope}): super._();
  

 final  String askId;
 final  String runId;
 final  String botName;
 final  String action;
 final  String? command;
 final  String scope;

/// Create a copy of AttentionKind
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AttentionKind_BotAskCopyWith<AttentionKind_BotAsk> get copyWith => _$AttentionKind_BotAskCopyWithImpl<AttentionKind_BotAsk>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is AttentionKind_BotAsk&&(identical(other.askId, askId) || other.askId == askId)&&(identical(other.runId, runId) || other.runId == runId)&&(identical(other.botName, botName) || other.botName == botName)&&(identical(other.action, action) || other.action == action)&&(identical(other.command, command) || other.command == command)&&(identical(other.scope, scope) || other.scope == scope));
}


@override
int get hashCode => Object.hash(runtimeType,askId,runId,botName,action,command,scope);

@override
String toString() {
  return 'AttentionKind.botAsk(askId: $askId, runId: $runId, botName: $botName, action: $action, command: $command, scope: $scope)';
}


}

/// @nodoc
abstract mixin class $AttentionKind_BotAskCopyWith<$Res> implements $AttentionKindCopyWith<$Res> {
  factory $AttentionKind_BotAskCopyWith(AttentionKind_BotAsk value, $Res Function(AttentionKind_BotAsk) _then) = _$AttentionKind_BotAskCopyWithImpl;
@useResult
$Res call({
 String askId, String runId, String botName, String action, String? command, String scope
});




}
/// @nodoc
class _$AttentionKind_BotAskCopyWithImpl<$Res>
    implements $AttentionKind_BotAskCopyWith<$Res> {
  _$AttentionKind_BotAskCopyWithImpl(this._self, this._then);

  final AttentionKind_BotAsk _self;
  final $Res Function(AttentionKind_BotAsk) _then;

/// Create a copy of AttentionKind
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? askId = null,Object? runId = null,Object? botName = null,Object? action = null,Object? command = freezed,Object? scope = null,}) {
  return _then(AttentionKind_BotAsk(
askId: null == askId ? _self.askId : askId // ignore: cast_nullable_to_non_nullable
as String,runId: null == runId ? _self.runId : runId // ignore: cast_nullable_to_non_nullable
as String,botName: null == botName ? _self.botName : botName // ignore: cast_nullable_to_non_nullable
as String,action: null == action ? _self.action : action // ignore: cast_nullable_to_non_nullable
as String,command: freezed == command ? _self.command : command // ignore: cast_nullable_to_non_nullable
as String?,scope: null == scope ? _self.scope : scope // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class AttentionKind_Question extends AttentionKind {
  const AttentionKind_Question({required this.questionId, required final  List<QuestionPrompt> prompts}): _prompts = prompts,super._();
  

 final  String questionId;
 final  List<QuestionPrompt> _prompts;
 List<QuestionPrompt> get prompts {
  if (_prompts is EqualUnmodifiableListView) return _prompts;
  // ignore: implicit_dynamic_type
  return EqualUnmodifiableListView(_prompts);
}


/// Create a copy of AttentionKind
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AttentionKind_QuestionCopyWith<AttentionKind_Question> get copyWith => _$AttentionKind_QuestionCopyWithImpl<AttentionKind_Question>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is AttentionKind_Question&&(identical(other.questionId, questionId) || other.questionId == questionId)&&const DeepCollectionEquality().equals(other._prompts, _prompts));
}


@override
int get hashCode => Object.hash(runtimeType,questionId,const DeepCollectionEquality().hash(_prompts));

@override
String toString() {
  return 'AttentionKind.question(questionId: $questionId, prompts: $prompts)';
}


}

/// @nodoc
abstract mixin class $AttentionKind_QuestionCopyWith<$Res> implements $AttentionKindCopyWith<$Res> {
  factory $AttentionKind_QuestionCopyWith(AttentionKind_Question value, $Res Function(AttentionKind_Question) _then) = _$AttentionKind_QuestionCopyWithImpl;
@useResult
$Res call({
 String questionId, List<QuestionPrompt> prompts
});




}
/// @nodoc
class _$AttentionKind_QuestionCopyWithImpl<$Res>
    implements $AttentionKind_QuestionCopyWith<$Res> {
  _$AttentionKind_QuestionCopyWithImpl(this._self, this._then);

  final AttentionKind_Question _self;
  final $Res Function(AttentionKind_Question) _then;

/// Create a copy of AttentionKind
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? questionId = null,Object? prompts = null,}) {
  return _then(AttentionKind_Question(
questionId: null == questionId ? _self.questionId : questionId // ignore: cast_nullable_to_non_nullable
as String,prompts: null == prompts ? _self._prompts : prompts // ignore: cast_nullable_to_non_nullable
as List<QuestionPrompt>,
  ));
}


}

/// @nodoc


class AttentionKind_FailedRun extends AttentionKind {
  const AttentionKind_FailedRun({required this.runId, required this.title, required this.message, required this.settledAt}): super._();
  

 final  String runId;
 final  String title;
 final  String message;
 final  PlatformInt64 settledAt;

/// Create a copy of AttentionKind
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AttentionKind_FailedRunCopyWith<AttentionKind_FailedRun> get copyWith => _$AttentionKind_FailedRunCopyWithImpl<AttentionKind_FailedRun>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is AttentionKind_FailedRun&&(identical(other.runId, runId) || other.runId == runId)&&(identical(other.title, title) || other.title == title)&&(identical(other.message, message) || other.message == message)&&(identical(other.settledAt, settledAt) || other.settledAt == settledAt));
}


@override
int get hashCode => Object.hash(runtimeType,runId,title,message,settledAt);

@override
String toString() {
  return 'AttentionKind.failedRun(runId: $runId, title: $title, message: $message, settledAt: $settledAt)';
}


}

/// @nodoc
abstract mixin class $AttentionKind_FailedRunCopyWith<$Res> implements $AttentionKindCopyWith<$Res> {
  factory $AttentionKind_FailedRunCopyWith(AttentionKind_FailedRun value, $Res Function(AttentionKind_FailedRun) _then) = _$AttentionKind_FailedRunCopyWithImpl;
@useResult
$Res call({
 String runId, String title, String message, PlatformInt64 settledAt
});




}
/// @nodoc
class _$AttentionKind_FailedRunCopyWithImpl<$Res>
    implements $AttentionKind_FailedRunCopyWith<$Res> {
  _$AttentionKind_FailedRunCopyWithImpl(this._self, this._then);

  final AttentionKind_FailedRun _self;
  final $Res Function(AttentionKind_FailedRun) _then;

/// Create a copy of AttentionKind
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? runId = null,Object? title = null,Object? message = null,Object? settledAt = null,}) {
  return _then(AttentionKind_FailedRun(
runId: null == runId ? _self.runId : runId // ignore: cast_nullable_to_non_nullable
as String,title: null == title ? _self.title : title // ignore: cast_nullable_to_non_nullable
as String,message: null == message ? _self.message : message // ignore: cast_nullable_to_non_nullable
as String,settledAt: null == settledAt ? _self.settledAt : settledAt // ignore: cast_nullable_to_non_nullable
as PlatformInt64,
  ));
}


}

/// @nodoc


class AttentionKind_Changes extends AttentionKind {
  const AttentionKind_Changes({required this.botId, required this.projectId, required this.revision, required this.files, required this.added, required this.removed}): super._();
  

 final  String botId;
 final  String projectId;
 final  String revision;
 final  int files;
 final  int added;
 final  int removed;

/// Create a copy of AttentionKind
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AttentionKind_ChangesCopyWith<AttentionKind_Changes> get copyWith => _$AttentionKind_ChangesCopyWithImpl<AttentionKind_Changes>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is AttentionKind_Changes&&(identical(other.botId, botId) || other.botId == botId)&&(identical(other.projectId, projectId) || other.projectId == projectId)&&(identical(other.revision, revision) || other.revision == revision)&&(identical(other.files, files) || other.files == files)&&(identical(other.added, added) || other.added == added)&&(identical(other.removed, removed) || other.removed == removed));
}


@override
int get hashCode => Object.hash(runtimeType,botId,projectId,revision,files,added,removed);

@override
String toString() {
  return 'AttentionKind.changes(botId: $botId, projectId: $projectId, revision: $revision, files: $files, added: $added, removed: $removed)';
}


}

/// @nodoc
abstract mixin class $AttentionKind_ChangesCopyWith<$Res> implements $AttentionKindCopyWith<$Res> {
  factory $AttentionKind_ChangesCopyWith(AttentionKind_Changes value, $Res Function(AttentionKind_Changes) _then) = _$AttentionKind_ChangesCopyWithImpl;
@useResult
$Res call({
 String botId, String projectId, String revision, int files, int added, int removed
});




}
/// @nodoc
class _$AttentionKind_ChangesCopyWithImpl<$Res>
    implements $AttentionKind_ChangesCopyWith<$Res> {
  _$AttentionKind_ChangesCopyWithImpl(this._self, this._then);

  final AttentionKind_Changes _self;
  final $Res Function(AttentionKind_Changes) _then;

/// Create a copy of AttentionKind
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? botId = null,Object? projectId = null,Object? revision = null,Object? files = null,Object? added = null,Object? removed = null,}) {
  return _then(AttentionKind_Changes(
botId: null == botId ? _self.botId : botId // ignore: cast_nullable_to_non_nullable
as String,projectId: null == projectId ? _self.projectId : projectId // ignore: cast_nullable_to_non_nullable
as String,revision: null == revision ? _self.revision : revision // ignore: cast_nullable_to_non_nullable
as String,files: null == files ? _self.files : files // ignore: cast_nullable_to_non_nullable
as int,added: null == added ? _self.added : added // ignore: cast_nullable_to_non_nullable
as int,removed: null == removed ? _self.removed : removed // ignore: cast_nullable_to_non_nullable
as int,
  ));
}


}

/// @nodoc


class AttentionKind_ConnectorDown extends AttentionKind {
  const AttentionKind_ConnectorDown({required this.connectionId, required this.service, required this.status, required this.explanation}): super._();
  

 final  String connectionId;
/// The connection's service, such as "Telegram"; empty when it cannot be read.
 final  String service;
/// Plain label such as "Reconnect required".
 final  String status;
 final  String explanation;

/// Create a copy of AttentionKind
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AttentionKind_ConnectorDownCopyWith<AttentionKind_ConnectorDown> get copyWith => _$AttentionKind_ConnectorDownCopyWithImpl<AttentionKind_ConnectorDown>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is AttentionKind_ConnectorDown&&(identical(other.connectionId, connectionId) || other.connectionId == connectionId)&&(identical(other.service, service) || other.service == service)&&(identical(other.status, status) || other.status == status)&&(identical(other.explanation, explanation) || other.explanation == explanation));
}


@override
int get hashCode => Object.hash(runtimeType,connectionId,service,status,explanation);

@override
String toString() {
  return 'AttentionKind.connectorDown(connectionId: $connectionId, service: $service, status: $status, explanation: $explanation)';
}


}

/// @nodoc
abstract mixin class $AttentionKind_ConnectorDownCopyWith<$Res> implements $AttentionKindCopyWith<$Res> {
  factory $AttentionKind_ConnectorDownCopyWith(AttentionKind_ConnectorDown value, $Res Function(AttentionKind_ConnectorDown) _then) = _$AttentionKind_ConnectorDownCopyWithImpl;
@useResult
$Res call({
 String connectionId, String service, String status, String explanation
});




}
/// @nodoc
class _$AttentionKind_ConnectorDownCopyWithImpl<$Res>
    implements $AttentionKind_ConnectorDownCopyWith<$Res> {
  _$AttentionKind_ConnectorDownCopyWithImpl(this._self, this._then);

  final AttentionKind_ConnectorDown _self;
  final $Res Function(AttentionKind_ConnectorDown) _then;

/// Create a copy of AttentionKind
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? connectionId = null,Object? service = null,Object? status = null,Object? explanation = null,}) {
  return _then(AttentionKind_ConnectorDown(
connectionId: null == connectionId ? _self.connectionId : connectionId // ignore: cast_nullable_to_non_nullable
as String,service: null == service ? _self.service : service // ignore: cast_nullable_to_non_nullable
as String,status: null == status ? _self.status : status // ignore: cast_nullable_to_non_nullable
as String,explanation: null == explanation ? _self.explanation : explanation // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class AttentionKind_ScheduleBlocked extends AttentionKind {
  const AttentionKind_ScheduleBlocked({required this.scheduleId, required this.title, required this.reason}): super._();
  

 final  String scheduleId;
 final  String title;
 final  String reason;

/// Create a copy of AttentionKind
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AttentionKind_ScheduleBlockedCopyWith<AttentionKind_ScheduleBlocked> get copyWith => _$AttentionKind_ScheduleBlockedCopyWithImpl<AttentionKind_ScheduleBlocked>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is AttentionKind_ScheduleBlocked&&(identical(other.scheduleId, scheduleId) || other.scheduleId == scheduleId)&&(identical(other.title, title) || other.title == title)&&(identical(other.reason, reason) || other.reason == reason));
}


@override
int get hashCode => Object.hash(runtimeType,scheduleId,title,reason);

@override
String toString() {
  return 'AttentionKind.scheduleBlocked(scheduleId: $scheduleId, title: $title, reason: $reason)';
}


}

/// @nodoc
abstract mixin class $AttentionKind_ScheduleBlockedCopyWith<$Res> implements $AttentionKindCopyWith<$Res> {
  factory $AttentionKind_ScheduleBlockedCopyWith(AttentionKind_ScheduleBlocked value, $Res Function(AttentionKind_ScheduleBlocked) _then) = _$AttentionKind_ScheduleBlockedCopyWithImpl;
@useResult
$Res call({
 String scheduleId, String title, String reason
});




}
/// @nodoc
class _$AttentionKind_ScheduleBlockedCopyWithImpl<$Res>
    implements $AttentionKind_ScheduleBlockedCopyWith<$Res> {
  _$AttentionKind_ScheduleBlockedCopyWithImpl(this._self, this._then);

  final AttentionKind_ScheduleBlocked _self;
  final $Res Function(AttentionKind_ScheduleBlocked) _then;

/// Create a copy of AttentionKind
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? scheduleId = null,Object? title = null,Object? reason = null,}) {
  return _then(AttentionKind_ScheduleBlocked(
scheduleId: null == scheduleId ? _self.scheduleId : scheduleId // ignore: cast_nullable_to_non_nullable
as String,title: null == title ? _self.title : title // ignore: cast_nullable_to_non_nullable
as String,reason: null == reason ? _self.reason : reason // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class AttentionKind_ScheduleResult extends AttentionKind {
  const AttentionKind_ScheduleResult({required this.occurrenceId, required this.title, required this.messageId}): super._();
  

 final  String occurrenceId;
 final  String title;
 final  PlatformInt64 messageId;

/// Create a copy of AttentionKind
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AttentionKind_ScheduleResultCopyWith<AttentionKind_ScheduleResult> get copyWith => _$AttentionKind_ScheduleResultCopyWithImpl<AttentionKind_ScheduleResult>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is AttentionKind_ScheduleResult&&(identical(other.occurrenceId, occurrenceId) || other.occurrenceId == occurrenceId)&&(identical(other.title, title) || other.title == title)&&(identical(other.messageId, messageId) || other.messageId == messageId));
}


@override
int get hashCode => Object.hash(runtimeType,occurrenceId,title,messageId);

@override
String toString() {
  return 'AttentionKind.scheduleResult(occurrenceId: $occurrenceId, title: $title, messageId: $messageId)';
}


}

/// @nodoc
abstract mixin class $AttentionKind_ScheduleResultCopyWith<$Res> implements $AttentionKindCopyWith<$Res> {
  factory $AttentionKind_ScheduleResultCopyWith(AttentionKind_ScheduleResult value, $Res Function(AttentionKind_ScheduleResult) _then) = _$AttentionKind_ScheduleResultCopyWithImpl;
@useResult
$Res call({
 String occurrenceId, String title, PlatformInt64 messageId
});




}
/// @nodoc
class _$AttentionKind_ScheduleResultCopyWithImpl<$Res>
    implements $AttentionKind_ScheduleResultCopyWith<$Res> {
  _$AttentionKind_ScheduleResultCopyWithImpl(this._self, this._then);

  final AttentionKind_ScheduleResult _self;
  final $Res Function(AttentionKind_ScheduleResult) _then;

/// Create a copy of AttentionKind
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? occurrenceId = null,Object? title = null,Object? messageId = null,}) {
  return _then(AttentionKind_ScheduleResult(
occurrenceId: null == occurrenceId ? _self.occurrenceId : occurrenceId // ignore: cast_nullable_to_non_nullable
as String,title: null == title ? _self.title : title // ignore: cast_nullable_to_non_nullable
as String,messageId: null == messageId ? _self.messageId : messageId // ignore: cast_nullable_to_non_nullable
as PlatformInt64,
  ));
}


}

/// @nodoc


class AttentionKind_SecretExpiring extends AttentionKind {
  const AttentionKind_SecretExpiring({required this.name, this.expiresAt, required this.state}): super._();
  

 final  String name;
 final  PlatformInt64? expiresAt;
 final  SecretCondition state;

/// Create a copy of AttentionKind
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AttentionKind_SecretExpiringCopyWith<AttentionKind_SecretExpiring> get copyWith => _$AttentionKind_SecretExpiringCopyWithImpl<AttentionKind_SecretExpiring>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is AttentionKind_SecretExpiring&&(identical(other.name, name) || other.name == name)&&(identical(other.expiresAt, expiresAt) || other.expiresAt == expiresAt)&&(identical(other.state, state) || other.state == state));
}


@override
int get hashCode => Object.hash(runtimeType,name,expiresAt,state);

@override
String toString() {
  return 'AttentionKind.secretExpiring(name: $name, expiresAt: $expiresAt, state: $state)';
}


}

/// @nodoc
abstract mixin class $AttentionKind_SecretExpiringCopyWith<$Res> implements $AttentionKindCopyWith<$Res> {
  factory $AttentionKind_SecretExpiringCopyWith(AttentionKind_SecretExpiring value, $Res Function(AttentionKind_SecretExpiring) _then) = _$AttentionKind_SecretExpiringCopyWithImpl;
@useResult
$Res call({
 String name, PlatformInt64? expiresAt, SecretCondition state
});




}
/// @nodoc
class _$AttentionKind_SecretExpiringCopyWithImpl<$Res>
    implements $AttentionKind_SecretExpiringCopyWith<$Res> {
  _$AttentionKind_SecretExpiringCopyWithImpl(this._self, this._then);

  final AttentionKind_SecretExpiring _self;
  final $Res Function(AttentionKind_SecretExpiring) _then;

/// Create a copy of AttentionKind
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? name = null,Object? expiresAt = freezed,Object? state = null,}) {
  return _then(AttentionKind_SecretExpiring(
name: null == name ? _self.name : name // ignore: cast_nullable_to_non_nullable
as String,expiresAt: freezed == expiresAt ? _self.expiresAt : expiresAt // ignore: cast_nullable_to_non_nullable
as PlatformInt64?,state: null == state ? _self.state : state // ignore: cast_nullable_to_non_nullable
as SecretCondition,
  ));
}


}

/// @nodoc


class AttentionKind_AccountSignIn extends AttentionKind {
  const AttentionKind_AccountSignIn({required this.account}): super._();
  

 final  AttentionAccount account;

/// Create a copy of AttentionKind
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AttentionKind_AccountSignInCopyWith<AttentionKind_AccountSignIn> get copyWith => _$AttentionKind_AccountSignInCopyWithImpl<AttentionKind_AccountSignIn>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is AttentionKind_AccountSignIn&&(identical(other.account, account) || other.account == account));
}


@override
int get hashCode => Object.hash(runtimeType,account);

@override
String toString() {
  return 'AttentionKind.accountSignIn(account: $account)';
}


}

/// @nodoc
abstract mixin class $AttentionKind_AccountSignInCopyWith<$Res> implements $AttentionKindCopyWith<$Res> {
  factory $AttentionKind_AccountSignInCopyWith(AttentionKind_AccountSignIn value, $Res Function(AttentionKind_AccountSignIn) _then) = _$AttentionKind_AccountSignInCopyWithImpl;
@useResult
$Res call({
 AttentionAccount account
});




}
/// @nodoc
class _$AttentionKind_AccountSignInCopyWithImpl<$Res>
    implements $AttentionKind_AccountSignInCopyWith<$Res> {
  _$AttentionKind_AccountSignInCopyWithImpl(this._self, this._then);

  final AttentionKind_AccountSignIn _self;
  final $Res Function(AttentionKind_AccountSignIn) _then;

/// Create a copy of AttentionKind
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? account = null,}) {
  return _then(AttentionKind_AccountSignIn(
account: null == account ? _self.account : account // ignore: cast_nullable_to_non_nullable
as AttentionAccount,
  ));
}


}

/// @nodoc


class AttentionKind_QuotaLow extends AttentionKind {
  const AttentionKind_QuotaLow({required this.account, required this.window, required this.usedPercent, this.resetsAt}): super._();
  

 final  AttentionAccount account;
 final  String window;
 final  double usedPercent;
 final  PlatformInt64? resetsAt;

/// Create a copy of AttentionKind
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AttentionKind_QuotaLowCopyWith<AttentionKind_QuotaLow> get copyWith => _$AttentionKind_QuotaLowCopyWithImpl<AttentionKind_QuotaLow>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is AttentionKind_QuotaLow&&(identical(other.account, account) || other.account == account)&&(identical(other.window, window) || other.window == window)&&(identical(other.usedPercent, usedPercent) || other.usedPercent == usedPercent)&&(identical(other.resetsAt, resetsAt) || other.resetsAt == resetsAt));
}


@override
int get hashCode => Object.hash(runtimeType,account,window,usedPercent,resetsAt);

@override
String toString() {
  return 'AttentionKind.quotaLow(account: $account, window: $window, usedPercent: $usedPercent, resetsAt: $resetsAt)';
}


}

/// @nodoc
abstract mixin class $AttentionKind_QuotaLowCopyWith<$Res> implements $AttentionKindCopyWith<$Res> {
  factory $AttentionKind_QuotaLowCopyWith(AttentionKind_QuotaLow value, $Res Function(AttentionKind_QuotaLow) _then) = _$AttentionKind_QuotaLowCopyWithImpl;
@useResult
$Res call({
 AttentionAccount account, String window, double usedPercent, PlatformInt64? resetsAt
});




}
/// @nodoc
class _$AttentionKind_QuotaLowCopyWithImpl<$Res>
    implements $AttentionKind_QuotaLowCopyWith<$Res> {
  _$AttentionKind_QuotaLowCopyWithImpl(this._self, this._then);

  final AttentionKind_QuotaLow _self;
  final $Res Function(AttentionKind_QuotaLow) _then;

/// Create a copy of AttentionKind
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? account = null,Object? window = null,Object? usedPercent = null,Object? resetsAt = freezed,}) {
  return _then(AttentionKind_QuotaLow(
account: null == account ? _self.account : account // ignore: cast_nullable_to_non_nullable
as AttentionAccount,window: null == window ? _self.window : window // ignore: cast_nullable_to_non_nullable
as String,usedPercent: null == usedPercent ? _self.usedPercent : usedPercent // ignore: cast_nullable_to_non_nullable
as double,resetsAt: freezed == resetsAt ? _self.resetsAt : resetsAt // ignore: cast_nullable_to_non_nullable
as PlatformInt64?,
  ));
}


}

/// @nodoc


class AttentionKind_ResetExpiring extends AttentionKind {
  const AttentionKind_ResetExpiring({required this.account, required this.benefitId, required this.expiresAt}): super._();
  

 final  AttentionAccount account;
 final  String benefitId;
 final  PlatformInt64 expiresAt;

/// Create a copy of AttentionKind
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AttentionKind_ResetExpiringCopyWith<AttentionKind_ResetExpiring> get copyWith => _$AttentionKind_ResetExpiringCopyWithImpl<AttentionKind_ResetExpiring>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is AttentionKind_ResetExpiring&&(identical(other.account, account) || other.account == account)&&(identical(other.benefitId, benefitId) || other.benefitId == benefitId)&&(identical(other.expiresAt, expiresAt) || other.expiresAt == expiresAt));
}


@override
int get hashCode => Object.hash(runtimeType,account,benefitId,expiresAt);

@override
String toString() {
  return 'AttentionKind.resetExpiring(account: $account, benefitId: $benefitId, expiresAt: $expiresAt)';
}


}

/// @nodoc
abstract mixin class $AttentionKind_ResetExpiringCopyWith<$Res> implements $AttentionKindCopyWith<$Res> {
  factory $AttentionKind_ResetExpiringCopyWith(AttentionKind_ResetExpiring value, $Res Function(AttentionKind_ResetExpiring) _then) = _$AttentionKind_ResetExpiringCopyWithImpl;
@useResult
$Res call({
 AttentionAccount account, String benefitId, PlatformInt64 expiresAt
});




}
/// @nodoc
class _$AttentionKind_ResetExpiringCopyWithImpl<$Res>
    implements $AttentionKind_ResetExpiringCopyWith<$Res> {
  _$AttentionKind_ResetExpiringCopyWithImpl(this._self, this._then);

  final AttentionKind_ResetExpiring _self;
  final $Res Function(AttentionKind_ResetExpiring) _then;

/// Create a copy of AttentionKind
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? account = null,Object? benefitId = null,Object? expiresAt = null,}) {
  return _then(AttentionKind_ResetExpiring(
account: null == account ? _self.account : account // ignore: cast_nullable_to_non_nullable
as AttentionAccount,benefitId: null == benefitId ? _self.benefitId : benefitId // ignore: cast_nullable_to_non_nullable
as String,expiresAt: null == expiresAt ? _self.expiresAt : expiresAt // ignore: cast_nullable_to_non_nullable
as PlatformInt64,
  ));
}


}

/// @nodoc
mixin _$BotEngine {





@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is BotEngine);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'BotEngine()';
}


}

/// @nodoc
class $BotEngineCopyWith<$Res>  {
$BotEngineCopyWith(BotEngine _, $Res Function(BotEngine) __);
}


/// Adds pattern-matching-related methods to [BotEngine].
extension BotEnginePatterns on BotEngine {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( BotEngine_Host value)?  host,TResult Function( BotEngine_Sandbox value)?  sandbox,TResult Function( BotEngine_Container value)?  container,TResult Function( BotEngine_VirtualMachine value)?  virtualMachine,TResult Function( BotEngine_Remote value)?  remote,required TResult orElse(),}){
final _that = this;
switch (_that) {
case BotEngine_Host() when host != null:
return host(_that);case BotEngine_Sandbox() when sandbox != null:
return sandbox(_that);case BotEngine_Container() when container != null:
return container(_that);case BotEngine_VirtualMachine() when virtualMachine != null:
return virtualMachine(_that);case BotEngine_Remote() when remote != null:
return remote(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( BotEngine_Host value)  host,required TResult Function( BotEngine_Sandbox value)  sandbox,required TResult Function( BotEngine_Container value)  container,required TResult Function( BotEngine_VirtualMachine value)  virtualMachine,required TResult Function( BotEngine_Remote value)  remote,}){
final _that = this;
switch (_that) {
case BotEngine_Host():
return host(_that);case BotEngine_Sandbox():
return sandbox(_that);case BotEngine_Container():
return container(_that);case BotEngine_VirtualMachine():
return virtualMachine(_that);case BotEngine_Remote():
return remote(_that);}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( BotEngine_Host value)?  host,TResult? Function( BotEngine_Sandbox value)?  sandbox,TResult? Function( BotEngine_Container value)?  container,TResult? Function( BotEngine_VirtualMachine value)?  virtualMachine,TResult? Function( BotEngine_Remote value)?  remote,}){
final _that = this;
switch (_that) {
case BotEngine_Host() when host != null:
return host(_that);case BotEngine_Sandbox() when sandbox != null:
return sandbox(_that);case BotEngine_Container() when container != null:
return container(_that);case BotEngine_VirtualMachine() when virtualMachine != null:
return virtualMachine(_that);case BotEngine_Remote() when remote != null:
return remote(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function()?  host,TResult Function( bool network)?  sandbox,TResult Function( String image,  bool network)?  container,TResult Function( BotVmImage image,  int cpus,  int memoryMb)?  virtualMachine,TResult Function( String host,  int port,  String user,  String keySecret)?  remote,required TResult orElse(),}) {final _that = this;
switch (_that) {
case BotEngine_Host() when host != null:
return host();case BotEngine_Sandbox() when sandbox != null:
return sandbox(_that.network);case BotEngine_Container() when container != null:
return container(_that.image,_that.network);case BotEngine_VirtualMachine() when virtualMachine != null:
return virtualMachine(_that.image,_that.cpus,_that.memoryMb);case BotEngine_Remote() when remote != null:
return remote(_that.host,_that.port,_that.user,_that.keySecret);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function()  host,required TResult Function( bool network)  sandbox,required TResult Function( String image,  bool network)  container,required TResult Function( BotVmImage image,  int cpus,  int memoryMb)  virtualMachine,required TResult Function( String host,  int port,  String user,  String keySecret)  remote,}) {final _that = this;
switch (_that) {
case BotEngine_Host():
return host();case BotEngine_Sandbox():
return sandbox(_that.network);case BotEngine_Container():
return container(_that.image,_that.network);case BotEngine_VirtualMachine():
return virtualMachine(_that.image,_that.cpus,_that.memoryMb);case BotEngine_Remote():
return remote(_that.host,_that.port,_that.user,_that.keySecret);}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function()?  host,TResult? Function( bool network)?  sandbox,TResult? Function( String image,  bool network)?  container,TResult? Function( BotVmImage image,  int cpus,  int memoryMb)?  virtualMachine,TResult? Function( String host,  int port,  String user,  String keySecret)?  remote,}) {final _that = this;
switch (_that) {
case BotEngine_Host() when host != null:
return host();case BotEngine_Sandbox() when sandbox != null:
return sandbox(_that.network);case BotEngine_Container() when container != null:
return container(_that.image,_that.network);case BotEngine_VirtualMachine() when virtualMachine != null:
return virtualMachine(_that.image,_that.cpus,_that.memoryMb);case BotEngine_Remote() when remote != null:
return remote(_that.host,_that.port,_that.user,_that.keySecret);case _:
  return null;

}
}

}

/// @nodoc


class BotEngine_Host extends BotEngine {
  const BotEngine_Host(): super._();
  






@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is BotEngine_Host);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'BotEngine.host()';
}


}




/// @nodoc


class BotEngine_Sandbox extends BotEngine {
  const BotEngine_Sandbox({required this.network}): super._();
  

 final  bool network;

/// Create a copy of BotEngine
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$BotEngine_SandboxCopyWith<BotEngine_Sandbox> get copyWith => _$BotEngine_SandboxCopyWithImpl<BotEngine_Sandbox>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is BotEngine_Sandbox&&(identical(other.network, network) || other.network == network));
}


@override
int get hashCode => Object.hash(runtimeType,network);

@override
String toString() {
  return 'BotEngine.sandbox(network: $network)';
}


}

/// @nodoc
abstract mixin class $BotEngine_SandboxCopyWith<$Res> implements $BotEngineCopyWith<$Res> {
  factory $BotEngine_SandboxCopyWith(BotEngine_Sandbox value, $Res Function(BotEngine_Sandbox) _then) = _$BotEngine_SandboxCopyWithImpl;
@useResult
$Res call({
 bool network
});




}
/// @nodoc
class _$BotEngine_SandboxCopyWithImpl<$Res>
    implements $BotEngine_SandboxCopyWith<$Res> {
  _$BotEngine_SandboxCopyWithImpl(this._self, this._then);

  final BotEngine_Sandbox _self;
  final $Res Function(BotEngine_Sandbox) _then;

/// Create a copy of BotEngine
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? network = null,}) {
  return _then(BotEngine_Sandbox(
network: null == network ? _self.network : network // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}

/// @nodoc


class BotEngine_Container extends BotEngine {
  const BotEngine_Container({required this.image, required this.network}): super._();
  

 final  String image;
 final  bool network;

/// Create a copy of BotEngine
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$BotEngine_ContainerCopyWith<BotEngine_Container> get copyWith => _$BotEngine_ContainerCopyWithImpl<BotEngine_Container>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is BotEngine_Container&&(identical(other.image, image) || other.image == image)&&(identical(other.network, network) || other.network == network));
}


@override
int get hashCode => Object.hash(runtimeType,image,network);

@override
String toString() {
  return 'BotEngine.container(image: $image, network: $network)';
}


}

/// @nodoc
abstract mixin class $BotEngine_ContainerCopyWith<$Res> implements $BotEngineCopyWith<$Res> {
  factory $BotEngine_ContainerCopyWith(BotEngine_Container value, $Res Function(BotEngine_Container) _then) = _$BotEngine_ContainerCopyWithImpl;
@useResult
$Res call({
 String image, bool network
});




}
/// @nodoc
class _$BotEngine_ContainerCopyWithImpl<$Res>
    implements $BotEngine_ContainerCopyWith<$Res> {
  _$BotEngine_ContainerCopyWithImpl(this._self, this._then);

  final BotEngine_Container _self;
  final $Res Function(BotEngine_Container) _then;

/// Create a copy of BotEngine
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? image = null,Object? network = null,}) {
  return _then(BotEngine_Container(
image: null == image ? _self.image : image // ignore: cast_nullable_to_non_nullable
as String,network: null == network ? _self.network : network // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}

/// @nodoc


class BotEngine_VirtualMachine extends BotEngine {
  const BotEngine_VirtualMachine({required this.image, required this.cpus, required this.memoryMb}): super._();
  

 final  BotVmImage image;
 final  int cpus;
 final  int memoryMb;

/// Create a copy of BotEngine
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$BotEngine_VirtualMachineCopyWith<BotEngine_VirtualMachine> get copyWith => _$BotEngine_VirtualMachineCopyWithImpl<BotEngine_VirtualMachine>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is BotEngine_VirtualMachine&&(identical(other.image, image) || other.image == image)&&(identical(other.cpus, cpus) || other.cpus == cpus)&&(identical(other.memoryMb, memoryMb) || other.memoryMb == memoryMb));
}


@override
int get hashCode => Object.hash(runtimeType,image,cpus,memoryMb);

@override
String toString() {
  return 'BotEngine.virtualMachine(image: $image, cpus: $cpus, memoryMb: $memoryMb)';
}


}

/// @nodoc
abstract mixin class $BotEngine_VirtualMachineCopyWith<$Res> implements $BotEngineCopyWith<$Res> {
  factory $BotEngine_VirtualMachineCopyWith(BotEngine_VirtualMachine value, $Res Function(BotEngine_VirtualMachine) _then) = _$BotEngine_VirtualMachineCopyWithImpl;
@useResult
$Res call({
 BotVmImage image, int cpus, int memoryMb
});


$BotVmImageCopyWith<$Res> get image;

}
/// @nodoc
class _$BotEngine_VirtualMachineCopyWithImpl<$Res>
    implements $BotEngine_VirtualMachineCopyWith<$Res> {
  _$BotEngine_VirtualMachineCopyWithImpl(this._self, this._then);

  final BotEngine_VirtualMachine _self;
  final $Res Function(BotEngine_VirtualMachine) _then;

/// Create a copy of BotEngine
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? image = null,Object? cpus = null,Object? memoryMb = null,}) {
  return _then(BotEngine_VirtualMachine(
image: null == image ? _self.image : image // ignore: cast_nullable_to_non_nullable
as BotVmImage,cpus: null == cpus ? _self.cpus : cpus // ignore: cast_nullable_to_non_nullable
as int,memoryMb: null == memoryMb ? _self.memoryMb : memoryMb // ignore: cast_nullable_to_non_nullable
as int,
  ));
}

/// Create a copy of BotEngine
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$BotVmImageCopyWith<$Res> get image {
  
  return $BotVmImageCopyWith<$Res>(_self.image, (value) {
    return _then(_self.copyWith(image: value));
  });
}
}

/// @nodoc


class BotEngine_Remote extends BotEngine {
  const BotEngine_Remote({required this.host, required this.port, required this.user, required this.keySecret}): super._();
  

 final  String host;
 final  int port;
 final  String user;
/// The saved secret holding the ssh key, by name.
 final  String keySecret;

/// Create a copy of BotEngine
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$BotEngine_RemoteCopyWith<BotEngine_Remote> get copyWith => _$BotEngine_RemoteCopyWithImpl<BotEngine_Remote>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is BotEngine_Remote&&(identical(other.host, host) || other.host == host)&&(identical(other.port, port) || other.port == port)&&(identical(other.user, user) || other.user == user)&&(identical(other.keySecret, keySecret) || other.keySecret == keySecret));
}


@override
int get hashCode => Object.hash(runtimeType,host,port,user,keySecret);

@override
String toString() {
  return 'BotEngine.remote(host: $host, port: $port, user: $user, keySecret: $keySecret)';
}


}

/// @nodoc
abstract mixin class $BotEngine_RemoteCopyWith<$Res> implements $BotEngineCopyWith<$Res> {
  factory $BotEngine_RemoteCopyWith(BotEngine_Remote value, $Res Function(BotEngine_Remote) _then) = _$BotEngine_RemoteCopyWithImpl;
@useResult
$Res call({
 String host, int port, String user, String keySecret
});




}
/// @nodoc
class _$BotEngine_RemoteCopyWithImpl<$Res>
    implements $BotEngine_RemoteCopyWith<$Res> {
  _$BotEngine_RemoteCopyWithImpl(this._self, this._then);

  final BotEngine_Remote _self;
  final $Res Function(BotEngine_Remote) _then;

/// Create a copy of BotEngine
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? host = null,Object? port = null,Object? user = null,Object? keySecret = null,}) {
  return _then(BotEngine_Remote(
host: null == host ? _self.host : host // ignore: cast_nullable_to_non_nullable
as String,port: null == port ? _self.port : port // ignore: cast_nullable_to_non_nullable
as int,user: null == user ? _self.user : user // ignore: cast_nullable_to_non_nullable
as String,keySecret: null == keySecret ? _self.keySecret : keySecret // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc
mixin _$BotProjects {





@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is BotProjects);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'BotProjects()';
}


}

/// @nodoc
class $BotProjectsCopyWith<$Res>  {
$BotProjectsCopyWith(BotProjects _, $Res Function(BotProjects) __);
}


/// Adds pattern-matching-related methods to [BotProjects].
extension BotProjectsPatterns on BotProjects {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( BotProjects_Chosen value)?  chosen,TResult Function( BotProjects_All value)?  all,required TResult orElse(),}){
final _that = this;
switch (_that) {
case BotProjects_Chosen() when chosen != null:
return chosen(_that);case BotProjects_All() when all != null:
return all(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( BotProjects_Chosen value)  chosen,required TResult Function( BotProjects_All value)  all,}){
final _that = this;
switch (_that) {
case BotProjects_Chosen():
return chosen(_that);case BotProjects_All():
return all(_that);}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( BotProjects_Chosen value)?  chosen,TResult? Function( BotProjects_All value)?  all,}){
final _that = this;
switch (_that) {
case BotProjects_Chosen() when chosen != null:
return chosen(_that);case BotProjects_All() when all != null:
return all(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function( List<BotGrant> grants)?  chosen,TResult Function( bool copy)?  all,required TResult orElse(),}) {final _that = this;
switch (_that) {
case BotProjects_Chosen() when chosen != null:
return chosen(_that.grants);case BotProjects_All() when all != null:
return all(_that.copy);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function( List<BotGrant> grants)  chosen,required TResult Function( bool copy)  all,}) {final _that = this;
switch (_that) {
case BotProjects_Chosen():
return chosen(_that.grants);case BotProjects_All():
return all(_that.copy);}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function( List<BotGrant> grants)?  chosen,TResult? Function( bool copy)?  all,}) {final _that = this;
switch (_that) {
case BotProjects_Chosen() when chosen != null:
return chosen(_that.grants);case BotProjects_All() when all != null:
return all(_that.copy);case _:
  return null;

}
}

}

/// @nodoc


class BotProjects_Chosen extends BotProjects {
  const BotProjects_Chosen({required final  List<BotGrant> grants}): _grants = grants,super._();
  

 final  List<BotGrant> _grants;
 List<BotGrant> get grants {
  if (_grants is EqualUnmodifiableListView) return _grants;
  // ignore: implicit_dynamic_type
  return EqualUnmodifiableListView(_grants);
}


/// Create a copy of BotProjects
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$BotProjects_ChosenCopyWith<BotProjects_Chosen> get copyWith => _$BotProjects_ChosenCopyWithImpl<BotProjects_Chosen>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is BotProjects_Chosen&&const DeepCollectionEquality().equals(other._grants, _grants));
}


@override
int get hashCode => Object.hash(runtimeType,const DeepCollectionEquality().hash(_grants));

@override
String toString() {
  return 'BotProjects.chosen(grants: $grants)';
}


}

/// @nodoc
abstract mixin class $BotProjects_ChosenCopyWith<$Res> implements $BotProjectsCopyWith<$Res> {
  factory $BotProjects_ChosenCopyWith(BotProjects_Chosen value, $Res Function(BotProjects_Chosen) _then) = _$BotProjects_ChosenCopyWithImpl;
@useResult
$Res call({
 List<BotGrant> grants
});




}
/// @nodoc
class _$BotProjects_ChosenCopyWithImpl<$Res>
    implements $BotProjects_ChosenCopyWith<$Res> {
  _$BotProjects_ChosenCopyWithImpl(this._self, this._then);

  final BotProjects_Chosen _self;
  final $Res Function(BotProjects_Chosen) _then;

/// Create a copy of BotProjects
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? grants = null,}) {
  return _then(BotProjects_Chosen(
grants: null == grants ? _self._grants : grants // ignore: cast_nullable_to_non_nullable
as List<BotGrant>,
  ));
}


}

/// @nodoc


class BotProjects_All extends BotProjects {
  const BotProjects_All({required this.copy}): super._();
  

 final  bool copy;

/// Create a copy of BotProjects
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$BotProjects_AllCopyWith<BotProjects_All> get copyWith => _$BotProjects_AllCopyWithImpl<BotProjects_All>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is BotProjects_All&&(identical(other.copy, copy) || other.copy == copy));
}


@override
int get hashCode => Object.hash(runtimeType,copy);

@override
String toString() {
  return 'BotProjects.all(copy: $copy)';
}


}

/// @nodoc
abstract mixin class $BotProjects_AllCopyWith<$Res> implements $BotProjectsCopyWith<$Res> {
  factory $BotProjects_AllCopyWith(BotProjects_All value, $Res Function(BotProjects_All) _then) = _$BotProjects_AllCopyWithImpl;
@useResult
$Res call({
 bool copy
});




}
/// @nodoc
class _$BotProjects_AllCopyWithImpl<$Res>
    implements $BotProjects_AllCopyWith<$Res> {
  _$BotProjects_AllCopyWithImpl(this._self, this._then);

  final BotProjects_All _self;
  final $Res Function(BotProjects_All) _then;

/// Create a copy of BotProjects
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? copy = null,}) {
  return _then(BotProjects_All(
copy: null == copy ? _self.copy : copy // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}

/// @nodoc
mixin _$BotVmImage {





@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is BotVmImage);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'BotVmImage()';
}


}

/// @nodoc
class $BotVmImageCopyWith<$Res>  {
$BotVmImageCopyWith(BotVmImage _, $Res Function(BotVmImage) __);
}


/// Adds pattern-matching-related methods to [BotVmImage].
extension BotVmImagePatterns on BotVmImage {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( BotVmImage_Debian value)?  debian,TResult Function( BotVmImage_Arch value)?  arch,TResult Function( BotVmImage_File value)?  file,required TResult orElse(),}){
final _that = this;
switch (_that) {
case BotVmImage_Debian() when debian != null:
return debian(_that);case BotVmImage_Arch() when arch != null:
return arch(_that);case BotVmImage_File() when file != null:
return file(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( BotVmImage_Debian value)  debian,required TResult Function( BotVmImage_Arch value)  arch,required TResult Function( BotVmImage_File value)  file,}){
final _that = this;
switch (_that) {
case BotVmImage_Debian():
return debian(_that);case BotVmImage_Arch():
return arch(_that);case BotVmImage_File():
return file(_that);}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( BotVmImage_Debian value)?  debian,TResult? Function( BotVmImage_Arch value)?  arch,TResult? Function( BotVmImage_File value)?  file,}){
final _that = this;
switch (_that) {
case BotVmImage_Debian() when debian != null:
return debian(_that);case BotVmImage_Arch() when arch != null:
return arch(_that);case BotVmImage_File() when file != null:
return file(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function()?  debian,TResult Function()?  arch,TResult Function( String path)?  file,required TResult orElse(),}) {final _that = this;
switch (_that) {
case BotVmImage_Debian() when debian != null:
return debian();case BotVmImage_Arch() when arch != null:
return arch();case BotVmImage_File() when file != null:
return file(_that.path);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function()  debian,required TResult Function()  arch,required TResult Function( String path)  file,}) {final _that = this;
switch (_that) {
case BotVmImage_Debian():
return debian();case BotVmImage_Arch():
return arch();case BotVmImage_File():
return file(_that.path);}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function()?  debian,TResult? Function()?  arch,TResult? Function( String path)?  file,}) {final _that = this;
switch (_that) {
case BotVmImage_Debian() when debian != null:
return debian();case BotVmImage_Arch() when arch != null:
return arch();case BotVmImage_File() when file != null:
return file(_that.path);case _:
  return null;

}
}

}

/// @nodoc


class BotVmImage_Debian extends BotVmImage {
  const BotVmImage_Debian(): super._();
  






@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is BotVmImage_Debian);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'BotVmImage.debian()';
}


}




/// @nodoc


class BotVmImage_Arch extends BotVmImage {
  const BotVmImage_Arch(): super._();
  






@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is BotVmImage_Arch);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'BotVmImage.arch()';
}


}




/// @nodoc


class BotVmImage_File extends BotVmImage {
  const BotVmImage_File({required this.path}): super._();
  

 final  String path;

/// Create a copy of BotVmImage
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$BotVmImage_FileCopyWith<BotVmImage_File> get copyWith => _$BotVmImage_FileCopyWithImpl<BotVmImage_File>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is BotVmImage_File&&(identical(other.path, path) || other.path == path));
}


@override
int get hashCode => Object.hash(runtimeType,path);

@override
String toString() {
  return 'BotVmImage.file(path: $path)';
}


}

/// @nodoc
abstract mixin class $BotVmImage_FileCopyWith<$Res> implements $BotVmImageCopyWith<$Res> {
  factory $BotVmImage_FileCopyWith(BotVmImage_File value, $Res Function(BotVmImage_File) _then) = _$BotVmImage_FileCopyWithImpl;
@useResult
$Res call({
 String path
});




}
/// @nodoc
class _$BotVmImage_FileCopyWithImpl<$Res>
    implements $BotVmImage_FileCopyWith<$Res> {
  _$BotVmImage_FileCopyWithImpl(this._self, this._then);

  final BotVmImage_File _self;
  final $Res Function(BotVmImage_File) _then;

/// Create a copy of BotVmImage
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? path = null,}) {
  return _then(BotVmImage_File(
path: null == path ? _self.path : path // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc
mixin _$ChatRow {

 String get id;
/// Create a copy of ChatRow
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$ChatRowCopyWith<ChatRow> get copyWith => _$ChatRowCopyWithImpl<ChatRow>(this as ChatRow, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is ChatRow&&(identical(other.id, id) || other.id == id));
}


@override
int get hashCode => Object.hash(runtimeType,id);

@override
String toString() {
  return 'ChatRow(id: $id)';
}


}

/// @nodoc
abstract mixin class $ChatRowCopyWith<$Res>  {
  factory $ChatRowCopyWith(ChatRow value, $Res Function(ChatRow) _then) = _$ChatRowCopyWithImpl;
@useResult
$Res call({
 String id
});




}
/// @nodoc
class _$ChatRowCopyWithImpl<$Res>
    implements $ChatRowCopyWith<$Res> {
  _$ChatRowCopyWithImpl(this._self, this._then);

  final ChatRow _self;
  final $Res Function(ChatRow) _then;

/// Create a copy of ChatRow
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') @override $Res call({Object? id = null,}) {
  return _then(_self.copyWith(
id: null == id ? _self.id : id // ignore: cast_nullable_to_non_nullable
as String,
  ));
}

}


/// Adds pattern-matching-related methods to [ChatRow].
extension ChatRowPatterns on ChatRow {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( ChatRow_User value)?  user,TResult Function( ChatRow_Assistant value)?  assistant,TResult Function( ChatRow_Thinking value)?  thinking,TResult Function( ChatRow_ToolGroup value)?  toolGroup,TResult Function( ChatRow_Tool value)?  tool,TResult Function( ChatRow_Notice value)?  notice,TResult Function( ChatRow_UsageLimit value)?  usageLimit,TResult Function( ChatRow_Retry value)?  retry,TResult Function( ChatRow_Question value)?  question,required TResult orElse(),}){
final _that = this;
switch (_that) {
case ChatRow_User() when user != null:
return user(_that);case ChatRow_Assistant() when assistant != null:
return assistant(_that);case ChatRow_Thinking() when thinking != null:
return thinking(_that);case ChatRow_ToolGroup() when toolGroup != null:
return toolGroup(_that);case ChatRow_Tool() when tool != null:
return tool(_that);case ChatRow_Notice() when notice != null:
return notice(_that);case ChatRow_UsageLimit() when usageLimit != null:
return usageLimit(_that);case ChatRow_Retry() when retry != null:
return retry(_that);case ChatRow_Question() when question != null:
return question(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( ChatRow_User value)  user,required TResult Function( ChatRow_Assistant value)  assistant,required TResult Function( ChatRow_Thinking value)  thinking,required TResult Function( ChatRow_ToolGroup value)  toolGroup,required TResult Function( ChatRow_Tool value)  tool,required TResult Function( ChatRow_Notice value)  notice,required TResult Function( ChatRow_UsageLimit value)  usageLimit,required TResult Function( ChatRow_Retry value)  retry,required TResult Function( ChatRow_Question value)  question,}){
final _that = this;
switch (_that) {
case ChatRow_User():
return user(_that);case ChatRow_Assistant():
return assistant(_that);case ChatRow_Thinking():
return thinking(_that);case ChatRow_ToolGroup():
return toolGroup(_that);case ChatRow_Tool():
return tool(_that);case ChatRow_Notice():
return notice(_that);case ChatRow_UsageLimit():
return usageLimit(_that);case ChatRow_Retry():
return retry(_that);case ChatRow_Question():
return question(_that);}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( ChatRow_User value)?  user,TResult? Function( ChatRow_Assistant value)?  assistant,TResult? Function( ChatRow_Thinking value)?  thinking,TResult? Function( ChatRow_ToolGroup value)?  toolGroup,TResult? Function( ChatRow_Tool value)?  tool,TResult? Function( ChatRow_Notice value)?  notice,TResult? Function( ChatRow_UsageLimit value)?  usageLimit,TResult? Function( ChatRow_Retry value)?  retry,TResult? Function( ChatRow_Question value)?  question,}){
final _that = this;
switch (_that) {
case ChatRow_User() when user != null:
return user(_that);case ChatRow_Assistant() when assistant != null:
return assistant(_that);case ChatRow_Thinking() when thinking != null:
return thinking(_that);case ChatRow_ToolGroup() when toolGroup != null:
return toolGroup(_that);case ChatRow_Tool() when tool != null:
return tool(_that);case ChatRow_Notice() when notice != null:
return notice(_that);case ChatRow_UsageLimit() when usageLimit != null:
return usageLimit(_that);case ChatRow_Retry() when retry != null:
return retry(_that);case ChatRow_Question() when question != null:
return question(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function( String id,  String text,  List<AttachmentInfo> attachments,  bool steered)?  user,TResult Function( String id,  String text,  bool streaming,  bool finalAnswer)?  assistant,TResult Function( String id,  String text,  bool streaming)?  thinking,TResult Function( String id,  String summary,  PlatformInt64 failed,  PlatformInt64 count,  bool running)?  toolGroup,TResult Function( String id,  String title,  String? target,  ToolState state,  String details,  String? output,  List<DiffFile> files,  BigInt? durationMs,  bool inGroup,  bool? activityPinned,  bool scriptCall,  ToolScript? script)?  tool,TResult Function( String id,  String text,  NoticeKind kind,  FailedRunNotice? failedRun)?  notice,TResult Function( String id,  PhoneUsageLimit limit)?  usageLimit,TResult Function( String id,  int delayMs,  int attempt,  int max)?  retry,TResult Function( String id,  String questionId,  String runId,  List<QuestionPrompt> prompts,  PhoneQuestionStatus status,  List<String> answers)?  question,required TResult orElse(),}) {final _that = this;
switch (_that) {
case ChatRow_User() when user != null:
return user(_that.id,_that.text,_that.attachments,_that.steered);case ChatRow_Assistant() when assistant != null:
return assistant(_that.id,_that.text,_that.streaming,_that.finalAnswer);case ChatRow_Thinking() when thinking != null:
return thinking(_that.id,_that.text,_that.streaming);case ChatRow_ToolGroup() when toolGroup != null:
return toolGroup(_that.id,_that.summary,_that.failed,_that.count,_that.running);case ChatRow_Tool() when tool != null:
return tool(_that.id,_that.title,_that.target,_that.state,_that.details,_that.output,_that.files,_that.durationMs,_that.inGroup,_that.activityPinned,_that.scriptCall,_that.script);case ChatRow_Notice() when notice != null:
return notice(_that.id,_that.text,_that.kind,_that.failedRun);case ChatRow_UsageLimit() when usageLimit != null:
return usageLimit(_that.id,_that.limit);case ChatRow_Retry() when retry != null:
return retry(_that.id,_that.delayMs,_that.attempt,_that.max);case ChatRow_Question() when question != null:
return question(_that.id,_that.questionId,_that.runId,_that.prompts,_that.status,_that.answers);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function( String id,  String text,  List<AttachmentInfo> attachments,  bool steered)  user,required TResult Function( String id,  String text,  bool streaming,  bool finalAnswer)  assistant,required TResult Function( String id,  String text,  bool streaming)  thinking,required TResult Function( String id,  String summary,  PlatformInt64 failed,  PlatformInt64 count,  bool running)  toolGroup,required TResult Function( String id,  String title,  String? target,  ToolState state,  String details,  String? output,  List<DiffFile> files,  BigInt? durationMs,  bool inGroup,  bool? activityPinned,  bool scriptCall,  ToolScript? script)  tool,required TResult Function( String id,  String text,  NoticeKind kind,  FailedRunNotice? failedRun)  notice,required TResult Function( String id,  PhoneUsageLimit limit)  usageLimit,required TResult Function( String id,  int delayMs,  int attempt,  int max)  retry,required TResult Function( String id,  String questionId,  String runId,  List<QuestionPrompt> prompts,  PhoneQuestionStatus status,  List<String> answers)  question,}) {final _that = this;
switch (_that) {
case ChatRow_User():
return user(_that.id,_that.text,_that.attachments,_that.steered);case ChatRow_Assistant():
return assistant(_that.id,_that.text,_that.streaming,_that.finalAnswer);case ChatRow_Thinking():
return thinking(_that.id,_that.text,_that.streaming);case ChatRow_ToolGroup():
return toolGroup(_that.id,_that.summary,_that.failed,_that.count,_that.running);case ChatRow_Tool():
return tool(_that.id,_that.title,_that.target,_that.state,_that.details,_that.output,_that.files,_that.durationMs,_that.inGroup,_that.activityPinned,_that.scriptCall,_that.script);case ChatRow_Notice():
return notice(_that.id,_that.text,_that.kind,_that.failedRun);case ChatRow_UsageLimit():
return usageLimit(_that.id,_that.limit);case ChatRow_Retry():
return retry(_that.id,_that.delayMs,_that.attempt,_that.max);case ChatRow_Question():
return question(_that.id,_that.questionId,_that.runId,_that.prompts,_that.status,_that.answers);}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function( String id,  String text,  List<AttachmentInfo> attachments,  bool steered)?  user,TResult? Function( String id,  String text,  bool streaming,  bool finalAnswer)?  assistant,TResult? Function( String id,  String text,  bool streaming)?  thinking,TResult? Function( String id,  String summary,  PlatformInt64 failed,  PlatformInt64 count,  bool running)?  toolGroup,TResult? Function( String id,  String title,  String? target,  ToolState state,  String details,  String? output,  List<DiffFile> files,  BigInt? durationMs,  bool inGroup,  bool? activityPinned,  bool scriptCall,  ToolScript? script)?  tool,TResult? Function( String id,  String text,  NoticeKind kind,  FailedRunNotice? failedRun)?  notice,TResult? Function( String id,  PhoneUsageLimit limit)?  usageLimit,TResult? Function( String id,  int delayMs,  int attempt,  int max)?  retry,TResult? Function( String id,  String questionId,  String runId,  List<QuestionPrompt> prompts,  PhoneQuestionStatus status,  List<String> answers)?  question,}) {final _that = this;
switch (_that) {
case ChatRow_User() when user != null:
return user(_that.id,_that.text,_that.attachments,_that.steered);case ChatRow_Assistant() when assistant != null:
return assistant(_that.id,_that.text,_that.streaming,_that.finalAnswer);case ChatRow_Thinking() when thinking != null:
return thinking(_that.id,_that.text,_that.streaming);case ChatRow_ToolGroup() when toolGroup != null:
return toolGroup(_that.id,_that.summary,_that.failed,_that.count,_that.running);case ChatRow_Tool() when tool != null:
return tool(_that.id,_that.title,_that.target,_that.state,_that.details,_that.output,_that.files,_that.durationMs,_that.inGroup,_that.activityPinned,_that.scriptCall,_that.script);case ChatRow_Notice() when notice != null:
return notice(_that.id,_that.text,_that.kind,_that.failedRun);case ChatRow_UsageLimit() when usageLimit != null:
return usageLimit(_that.id,_that.limit);case ChatRow_Retry() when retry != null:
return retry(_that.id,_that.delayMs,_that.attempt,_that.max);case ChatRow_Question() when question != null:
return question(_that.id,_that.questionId,_that.runId,_that.prompts,_that.status,_that.answers);case _:
  return null;

}
}

}

/// @nodoc


class ChatRow_User extends ChatRow {
  const ChatRow_User({required this.id, required this.text, required final  List<AttachmentInfo> attachments, required this.steered}): _attachments = attachments,super._();
  

@override final  String id;
 final  String text;
 final  List<AttachmentInfo> _attachments;
 List<AttachmentInfo> get attachments {
  if (_attachments is EqualUnmodifiableListView) return _attachments;
  // ignore: implicit_dynamic_type
  return EqualUnmodifiableListView(_attachments);
}

 final  bool steered;

/// Create a copy of ChatRow
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$ChatRow_UserCopyWith<ChatRow_User> get copyWith => _$ChatRow_UserCopyWithImpl<ChatRow_User>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is ChatRow_User&&(identical(other.id, id) || other.id == id)&&(identical(other.text, text) || other.text == text)&&const DeepCollectionEquality().equals(other._attachments, _attachments)&&(identical(other.steered, steered) || other.steered == steered));
}


@override
int get hashCode => Object.hash(runtimeType,id,text,const DeepCollectionEquality().hash(_attachments),steered);

@override
String toString() {
  return 'ChatRow.user(id: $id, text: $text, attachments: $attachments, steered: $steered)';
}


}

/// @nodoc
abstract mixin class $ChatRow_UserCopyWith<$Res> implements $ChatRowCopyWith<$Res> {
  factory $ChatRow_UserCopyWith(ChatRow_User value, $Res Function(ChatRow_User) _then) = _$ChatRow_UserCopyWithImpl;
@override @useResult
$Res call({
 String id, String text, List<AttachmentInfo> attachments, bool steered
});




}
/// @nodoc
class _$ChatRow_UserCopyWithImpl<$Res>
    implements $ChatRow_UserCopyWith<$Res> {
  _$ChatRow_UserCopyWithImpl(this._self, this._then);

  final ChatRow_User _self;
  final $Res Function(ChatRow_User) _then;

/// Create a copy of ChatRow
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? id = null,Object? text = null,Object? attachments = null,Object? steered = null,}) {
  return _then(ChatRow_User(
id: null == id ? _self.id : id // ignore: cast_nullable_to_non_nullable
as String,text: null == text ? _self.text : text // ignore: cast_nullable_to_non_nullable
as String,attachments: null == attachments ? _self._attachments : attachments // ignore: cast_nullable_to_non_nullable
as List<AttachmentInfo>,steered: null == steered ? _self.steered : steered // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}

/// @nodoc


class ChatRow_Assistant extends ChatRow {
  const ChatRow_Assistant({required this.id, required this.text, required this.streaming, required this.finalAnswer}): super._();
  

@override final  String id;
 final  String text;
 final  bool streaming;
 final  bool finalAnswer;

/// Create a copy of ChatRow
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$ChatRow_AssistantCopyWith<ChatRow_Assistant> get copyWith => _$ChatRow_AssistantCopyWithImpl<ChatRow_Assistant>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is ChatRow_Assistant&&(identical(other.id, id) || other.id == id)&&(identical(other.text, text) || other.text == text)&&(identical(other.streaming, streaming) || other.streaming == streaming)&&(identical(other.finalAnswer, finalAnswer) || other.finalAnswer == finalAnswer));
}


@override
int get hashCode => Object.hash(runtimeType,id,text,streaming,finalAnswer);

@override
String toString() {
  return 'ChatRow.assistant(id: $id, text: $text, streaming: $streaming, finalAnswer: $finalAnswer)';
}


}

/// @nodoc
abstract mixin class $ChatRow_AssistantCopyWith<$Res> implements $ChatRowCopyWith<$Res> {
  factory $ChatRow_AssistantCopyWith(ChatRow_Assistant value, $Res Function(ChatRow_Assistant) _then) = _$ChatRow_AssistantCopyWithImpl;
@override @useResult
$Res call({
 String id, String text, bool streaming, bool finalAnswer
});




}
/// @nodoc
class _$ChatRow_AssistantCopyWithImpl<$Res>
    implements $ChatRow_AssistantCopyWith<$Res> {
  _$ChatRow_AssistantCopyWithImpl(this._self, this._then);

  final ChatRow_Assistant _self;
  final $Res Function(ChatRow_Assistant) _then;

/// Create a copy of ChatRow
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? id = null,Object? text = null,Object? streaming = null,Object? finalAnswer = null,}) {
  return _then(ChatRow_Assistant(
id: null == id ? _self.id : id // ignore: cast_nullable_to_non_nullable
as String,text: null == text ? _self.text : text // ignore: cast_nullable_to_non_nullable
as String,streaming: null == streaming ? _self.streaming : streaming // ignore: cast_nullable_to_non_nullable
as bool,finalAnswer: null == finalAnswer ? _self.finalAnswer : finalAnswer // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}

/// @nodoc


class ChatRow_Thinking extends ChatRow {
  const ChatRow_Thinking({required this.id, required this.text, required this.streaming}): super._();
  

@override final  String id;
 final  String text;
 final  bool streaming;

/// Create a copy of ChatRow
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$ChatRow_ThinkingCopyWith<ChatRow_Thinking> get copyWith => _$ChatRow_ThinkingCopyWithImpl<ChatRow_Thinking>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is ChatRow_Thinking&&(identical(other.id, id) || other.id == id)&&(identical(other.text, text) || other.text == text)&&(identical(other.streaming, streaming) || other.streaming == streaming));
}


@override
int get hashCode => Object.hash(runtimeType,id,text,streaming);

@override
String toString() {
  return 'ChatRow.thinking(id: $id, text: $text, streaming: $streaming)';
}


}

/// @nodoc
abstract mixin class $ChatRow_ThinkingCopyWith<$Res> implements $ChatRowCopyWith<$Res> {
  factory $ChatRow_ThinkingCopyWith(ChatRow_Thinking value, $Res Function(ChatRow_Thinking) _then) = _$ChatRow_ThinkingCopyWithImpl;
@override @useResult
$Res call({
 String id, String text, bool streaming
});




}
/// @nodoc
class _$ChatRow_ThinkingCopyWithImpl<$Res>
    implements $ChatRow_ThinkingCopyWith<$Res> {
  _$ChatRow_ThinkingCopyWithImpl(this._self, this._then);

  final ChatRow_Thinking _self;
  final $Res Function(ChatRow_Thinking) _then;

/// Create a copy of ChatRow
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? id = null,Object? text = null,Object? streaming = null,}) {
  return _then(ChatRow_Thinking(
id: null == id ? _self.id : id // ignore: cast_nullable_to_non_nullable
as String,text: null == text ? _self.text : text // ignore: cast_nullable_to_non_nullable
as String,streaming: null == streaming ? _self.streaming : streaming // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}

/// @nodoc


class ChatRow_ToolGroup extends ChatRow {
  const ChatRow_ToolGroup({required this.id, required this.summary, required this.failed, required this.count, required this.running}): super._();
  

@override final  String id;
/// "Read 2 files, ran 1 shell command"; a script counts as the calls it made.
 final  String summary;
 final  PlatformInt64 failed;
 final  PlatformInt64 count;
/// A call of the stretch is still working.
 final  bool running;

/// Create a copy of ChatRow
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$ChatRow_ToolGroupCopyWith<ChatRow_ToolGroup> get copyWith => _$ChatRow_ToolGroupCopyWithImpl<ChatRow_ToolGroup>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is ChatRow_ToolGroup&&(identical(other.id, id) || other.id == id)&&(identical(other.summary, summary) || other.summary == summary)&&(identical(other.failed, failed) || other.failed == failed)&&(identical(other.count, count) || other.count == count)&&(identical(other.running, running) || other.running == running));
}


@override
int get hashCode => Object.hash(runtimeType,id,summary,failed,count,running);

@override
String toString() {
  return 'ChatRow.toolGroup(id: $id, summary: $summary, failed: $failed, count: $count, running: $running)';
}


}

/// @nodoc
abstract mixin class $ChatRow_ToolGroupCopyWith<$Res> implements $ChatRowCopyWith<$Res> {
  factory $ChatRow_ToolGroupCopyWith(ChatRow_ToolGroup value, $Res Function(ChatRow_ToolGroup) _then) = _$ChatRow_ToolGroupCopyWithImpl;
@override @useResult
$Res call({
 String id, String summary, PlatformInt64 failed, PlatformInt64 count, bool running
});




}
/// @nodoc
class _$ChatRow_ToolGroupCopyWithImpl<$Res>
    implements $ChatRow_ToolGroupCopyWith<$Res> {
  _$ChatRow_ToolGroupCopyWithImpl(this._self, this._then);

  final ChatRow_ToolGroup _self;
  final $Res Function(ChatRow_ToolGroup) _then;

/// Create a copy of ChatRow
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? id = null,Object? summary = null,Object? failed = null,Object? count = null,Object? running = null,}) {
  return _then(ChatRow_ToolGroup(
id: null == id ? _self.id : id // ignore: cast_nullable_to_non_nullable
as String,summary: null == summary ? _self.summary : summary // ignore: cast_nullable_to_non_nullable
as String,failed: null == failed ? _self.failed : failed // ignore: cast_nullable_to_non_nullable
as PlatformInt64,count: null == count ? _self.count : count // ignore: cast_nullable_to_non_nullable
as PlatformInt64,running: null == running ? _self.running : running // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}

/// @nodoc


class ChatRow_Tool extends ChatRow {
  const ChatRow_Tool({required this.id, required this.title, this.target, required this.state, required this.details, this.output, required final  List<DiffFile> files, this.durationMs, required this.inGroup, this.activityPinned, required this.scriptCall, this.script}): _files = files,super._();
  

@override final  String id;
 final  String title;
 final  String? target;
 final  ToolState state;
 final  String details;
/// Exact result received for this call, separate from the expanded details.
 final  String? output;
 final  List<DiffFile> _files;
 List<DiffFile> get files {
  if (_files is EqualUnmodifiableListView) return _files;
  // ignore: implicit_dynamic_type
  return EqualUnmodifiableListView(_files);
}

/// How long the call ran, from the runtime; None while it has no time yet.
 final  BigInt? durationMs;
 final  bool inGroup;
/// A call that remains inspectable even when the turn's work is folded.
 final  bool? activityPinned;
/// A call a loaded script made. The Script view shows it in the script's card.
 final  bool scriptCall;
/// For a codemode `exec` call: its script, the calls it made and its output.
 final  ToolScript? script;

/// Create a copy of ChatRow
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$ChatRow_ToolCopyWith<ChatRow_Tool> get copyWith => _$ChatRow_ToolCopyWithImpl<ChatRow_Tool>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is ChatRow_Tool&&(identical(other.id, id) || other.id == id)&&(identical(other.title, title) || other.title == title)&&(identical(other.target, target) || other.target == target)&&(identical(other.state, state) || other.state == state)&&(identical(other.details, details) || other.details == details)&&(identical(other.output, output) || other.output == output)&&const DeepCollectionEquality().equals(other._files, _files)&&(identical(other.durationMs, durationMs) || other.durationMs == durationMs)&&(identical(other.inGroup, inGroup) || other.inGroup == inGroup)&&(identical(other.activityPinned, activityPinned) || other.activityPinned == activityPinned)&&(identical(other.scriptCall, scriptCall) || other.scriptCall == scriptCall)&&(identical(other.script, script) || other.script == script));
}


@override
int get hashCode => Object.hash(runtimeType,id,title,target,state,details,output,const DeepCollectionEquality().hash(_files),durationMs,inGroup,activityPinned,scriptCall,script);

@override
String toString() {
  return 'ChatRow.tool(id: $id, title: $title, target: $target, state: $state, details: $details, output: $output, files: $files, durationMs: $durationMs, inGroup: $inGroup, activityPinned: $activityPinned, scriptCall: $scriptCall, script: $script)';
}


}

/// @nodoc
abstract mixin class $ChatRow_ToolCopyWith<$Res> implements $ChatRowCopyWith<$Res> {
  factory $ChatRow_ToolCopyWith(ChatRow_Tool value, $Res Function(ChatRow_Tool) _then) = _$ChatRow_ToolCopyWithImpl;
@override @useResult
$Res call({
 String id, String title, String? target, ToolState state, String details, String? output, List<DiffFile> files, BigInt? durationMs, bool inGroup, bool? activityPinned, bool scriptCall, ToolScript? script
});




}
/// @nodoc
class _$ChatRow_ToolCopyWithImpl<$Res>
    implements $ChatRow_ToolCopyWith<$Res> {
  _$ChatRow_ToolCopyWithImpl(this._self, this._then);

  final ChatRow_Tool _self;
  final $Res Function(ChatRow_Tool) _then;

/// Create a copy of ChatRow
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? id = null,Object? title = null,Object? target = freezed,Object? state = null,Object? details = null,Object? output = freezed,Object? files = null,Object? durationMs = freezed,Object? inGroup = null,Object? activityPinned = freezed,Object? scriptCall = null,Object? script = freezed,}) {
  return _then(ChatRow_Tool(
id: null == id ? _self.id : id // ignore: cast_nullable_to_non_nullable
as String,title: null == title ? _self.title : title // ignore: cast_nullable_to_non_nullable
as String,target: freezed == target ? _self.target : target // ignore: cast_nullable_to_non_nullable
as String?,state: null == state ? _self.state : state // ignore: cast_nullable_to_non_nullable
as ToolState,details: null == details ? _self.details : details // ignore: cast_nullable_to_non_nullable
as String,output: freezed == output ? _self.output : output // ignore: cast_nullable_to_non_nullable
as String?,files: null == files ? _self._files : files // ignore: cast_nullable_to_non_nullable
as List<DiffFile>,durationMs: freezed == durationMs ? _self.durationMs : durationMs // ignore: cast_nullable_to_non_nullable
as BigInt?,inGroup: null == inGroup ? _self.inGroup : inGroup // ignore: cast_nullable_to_non_nullable
as bool,activityPinned: freezed == activityPinned ? _self.activityPinned : activityPinned // ignore: cast_nullable_to_non_nullable
as bool?,scriptCall: null == scriptCall ? _self.scriptCall : scriptCall // ignore: cast_nullable_to_non_nullable
as bool,script: freezed == script ? _self.script : script // ignore: cast_nullable_to_non_nullable
as ToolScript?,
  ));
}


}

/// @nodoc


class ChatRow_Notice extends ChatRow {
  const ChatRow_Notice({required this.id, required this.text, required this.kind, this.failedRun}): super._();
  

@override final  String id;
 final  String text;
 final  NoticeKind kind;
 final  FailedRunNotice? failedRun;

/// Create a copy of ChatRow
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$ChatRow_NoticeCopyWith<ChatRow_Notice> get copyWith => _$ChatRow_NoticeCopyWithImpl<ChatRow_Notice>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is ChatRow_Notice&&(identical(other.id, id) || other.id == id)&&(identical(other.text, text) || other.text == text)&&(identical(other.kind, kind) || other.kind == kind)&&(identical(other.failedRun, failedRun) || other.failedRun == failedRun));
}


@override
int get hashCode => Object.hash(runtimeType,id,text,kind,failedRun);

@override
String toString() {
  return 'ChatRow.notice(id: $id, text: $text, kind: $kind, failedRun: $failedRun)';
}


}

/// @nodoc
abstract mixin class $ChatRow_NoticeCopyWith<$Res> implements $ChatRowCopyWith<$Res> {
  factory $ChatRow_NoticeCopyWith(ChatRow_Notice value, $Res Function(ChatRow_Notice) _then) = _$ChatRow_NoticeCopyWithImpl;
@override @useResult
$Res call({
 String id, String text, NoticeKind kind, FailedRunNotice? failedRun
});




}
/// @nodoc
class _$ChatRow_NoticeCopyWithImpl<$Res>
    implements $ChatRow_NoticeCopyWith<$Res> {
  _$ChatRow_NoticeCopyWithImpl(this._self, this._then);

  final ChatRow_Notice _self;
  final $Res Function(ChatRow_Notice) _then;

/// Create a copy of ChatRow
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? id = null,Object? text = null,Object? kind = null,Object? failedRun = freezed,}) {
  return _then(ChatRow_Notice(
id: null == id ? _self.id : id // ignore: cast_nullable_to_non_nullable
as String,text: null == text ? _self.text : text // ignore: cast_nullable_to_non_nullable
as String,kind: null == kind ? _self.kind : kind // ignore: cast_nullable_to_non_nullable
as NoticeKind,failedRun: freezed == failedRun ? _self.failedRun : failedRun // ignore: cast_nullable_to_non_nullable
as FailedRunNotice?,
  ));
}


}

/// @nodoc


class ChatRow_UsageLimit extends ChatRow {
  const ChatRow_UsageLimit({required this.id, required this.limit}): super._();


@override final  String id;
 final  PhoneUsageLimit limit;

/// Create a copy of ChatRow
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$ChatRow_UsageLimitCopyWith<ChatRow_UsageLimit> get copyWith => _$ChatRow_UsageLimitCopyWithImpl<ChatRow_UsageLimit>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is ChatRow_UsageLimit&&(identical(other.id, id) || other.id == id)&&(identical(other.limit, limit) || other.limit == limit));
}


@override
int get hashCode => Object.hash(runtimeType,id,limit);

@override
String toString() {
  return 'ChatRow.usageLimit(id: $id, limit: $limit)';
}


}

/// @nodoc
abstract mixin class $ChatRow_UsageLimitCopyWith<$Res> implements $ChatRowCopyWith<$Res> {
  factory $ChatRow_UsageLimitCopyWith(ChatRow_UsageLimit value, $Res Function(ChatRow_UsageLimit) _then) = _$ChatRow_UsageLimitCopyWithImpl;
@override @useResult
$Res call({
 String id, PhoneUsageLimit limit
});




}
/// @nodoc
class _$ChatRow_UsageLimitCopyWithImpl<$Res>
    implements $ChatRow_UsageLimitCopyWith<$Res> {
  _$ChatRow_UsageLimitCopyWithImpl(this._self, this._then);

  final ChatRow_UsageLimit _self;
  final $Res Function(ChatRow_UsageLimit) _then;

/// Create a copy of ChatRow
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? id = null,Object? limit = null,}) {
  return _then(ChatRow_UsageLimit(
id: null == id ? _self.id : id // ignore: cast_nullable_to_non_nullable
as String,limit: null == limit ? _self.limit : limit // ignore: cast_nullable_to_non_nullable
as PhoneUsageLimit,
  ));
}


}

/// @nodoc


class ChatRow_Retry extends ChatRow {
  const ChatRow_Retry({required this.id, required this.delayMs, required this.attempt, required this.max}): super._();


@override final  String id;
 final  int delayMs;
 final  int attempt;
 final  int max;

/// Create a copy of ChatRow
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$ChatRow_RetryCopyWith<ChatRow_Retry> get copyWith => _$ChatRow_RetryCopyWithImpl<ChatRow_Retry>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is ChatRow_Retry&&(identical(other.id, id) || other.id == id)&&(identical(other.delayMs, delayMs) || other.delayMs == delayMs)&&(identical(other.attempt, attempt) || other.attempt == attempt)&&(identical(other.max, max) || other.max == max));
}


@override
int get hashCode => Object.hash(runtimeType,id,delayMs,attempt,max);

@override
String toString() {
  return 'ChatRow.retry(id: $id, delayMs: $delayMs, attempt: $attempt, max: $max)';
}


}

/// @nodoc
abstract mixin class $ChatRow_RetryCopyWith<$Res> implements $ChatRowCopyWith<$Res> {
  factory $ChatRow_RetryCopyWith(ChatRow_Retry value, $Res Function(ChatRow_Retry) _then) = _$ChatRow_RetryCopyWithImpl;
@override @useResult
$Res call({
 String id, int delayMs, int attempt, int max
});




}
/// @nodoc
class _$ChatRow_RetryCopyWithImpl<$Res>
    implements $ChatRow_RetryCopyWith<$Res> {
  _$ChatRow_RetryCopyWithImpl(this._self, this._then);

  final ChatRow_Retry _self;
  final $Res Function(ChatRow_Retry) _then;

/// Create a copy of ChatRow
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? id = null,Object? delayMs = null,Object? attempt = null,Object? max = null,}) {
  return _then(ChatRow_Retry(
id: null == id ? _self.id : id // ignore: cast_nullable_to_non_nullable
as String,delayMs: null == delayMs ? _self.delayMs : delayMs // ignore: cast_nullable_to_non_nullable
as int,attempt: null == attempt ? _self.attempt : attempt // ignore: cast_nullable_to_non_nullable
as int,max: null == max ? _self.max : max // ignore: cast_nullable_to_non_nullable
as int,
  ));
}


}

/// @nodoc


class ChatRow_Question extends ChatRow {
  const ChatRow_Question({required this.id, required this.questionId, required this.runId, required final  List<QuestionPrompt> prompts, required this.status, required final  List<String> answers}): _prompts = prompts,_answers = answers,super._();
  

@override final  String id;
 final  String questionId;
 final  String runId;
 final  List<QuestionPrompt> _prompts;
 List<QuestionPrompt> get prompts {
  if (_prompts is EqualUnmodifiableListView) return _prompts;
  // ignore: implicit_dynamic_type
  return EqualUnmodifiableListView(_prompts);
}

 final  PhoneQuestionStatus status;
 final  List<String> _answers;
 List<String> get answers {
  if (_answers is EqualUnmodifiableListView) return _answers;
  // ignore: implicit_dynamic_type
  return EqualUnmodifiableListView(_answers);
}


/// Create a copy of ChatRow
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$ChatRow_QuestionCopyWith<ChatRow_Question> get copyWith => _$ChatRow_QuestionCopyWithImpl<ChatRow_Question>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is ChatRow_Question&&(identical(other.id, id) || other.id == id)&&(identical(other.questionId, questionId) || other.questionId == questionId)&&(identical(other.runId, runId) || other.runId == runId)&&const DeepCollectionEquality().equals(other._prompts, _prompts)&&(identical(other.status, status) || other.status == status)&&const DeepCollectionEquality().equals(other._answers, _answers));
}


@override
int get hashCode => Object.hash(runtimeType,id,questionId,runId,const DeepCollectionEquality().hash(_prompts),status,const DeepCollectionEquality().hash(_answers));

@override
String toString() {
  return 'ChatRow.question(id: $id, questionId: $questionId, runId: $runId, prompts: $prompts, status: $status, answers: $answers)';
}


}

/// @nodoc
abstract mixin class $ChatRow_QuestionCopyWith<$Res> implements $ChatRowCopyWith<$Res> {
  factory $ChatRow_QuestionCopyWith(ChatRow_Question value, $Res Function(ChatRow_Question) _then) = _$ChatRow_QuestionCopyWithImpl;
@override @useResult
$Res call({
 String id, String questionId, String runId, List<QuestionPrompt> prompts, PhoneQuestionStatus status, List<String> answers
});




}
/// @nodoc
class _$ChatRow_QuestionCopyWithImpl<$Res>
    implements $ChatRow_QuestionCopyWith<$Res> {
  _$ChatRow_QuestionCopyWithImpl(this._self, this._then);

  final ChatRow_Question _self;
  final $Res Function(ChatRow_Question) _then;

/// Create a copy of ChatRow
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? id = null,Object? questionId = null,Object? runId = null,Object? prompts = null,Object? status = null,Object? answers = null,}) {
  return _then(ChatRow_Question(
id: null == id ? _self.id : id // ignore: cast_nullable_to_non_nullable
as String,questionId: null == questionId ? _self.questionId : questionId // ignore: cast_nullable_to_non_nullable
as String,runId: null == runId ? _self.runId : runId // ignore: cast_nullable_to_non_nullable
as String,prompts: null == prompts ? _self._prompts : prompts // ignore: cast_nullable_to_non_nullable
as List<QuestionPrompt>,status: null == status ? _self.status : status // ignore: cast_nullable_to_non_nullable
as PhoneQuestionStatus,answers: null == answers ? _self._answers : answers // ignore: cast_nullable_to_non_nullable
as List<String>,
  ));
}


}

/// @nodoc
mixin _$GoalIntent {





@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is GoalIntent);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'GoalIntent()';
}


}

/// @nodoc
class $GoalIntentCopyWith<$Res>  {
$GoalIntentCopyWith(GoalIntent _, $Res Function(GoalIntent) __);
}


/// Adds pattern-matching-related methods to [GoalIntent].
extension GoalIntentPatterns on GoalIntent {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( GoalIntent_Show value)?  show_,TResult Function( GoalIntent_Set value)?  set_,TResult Function( GoalIntent_Clear value)?  clear,required TResult orElse(),}){
final _that = this;
switch (_that) {
case GoalIntent_Show() when show_ != null:
return show_(_that);case GoalIntent_Set() when set_ != null:
return set_(_that);case GoalIntent_Clear() when clear != null:
return clear(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( GoalIntent_Show value)  show_,required TResult Function( GoalIntent_Set value)  set_,required TResult Function( GoalIntent_Clear value)  clear,}){
final _that = this;
switch (_that) {
case GoalIntent_Show():
return show_(_that);case GoalIntent_Set():
return set_(_that);case GoalIntent_Clear():
return clear(_that);}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( GoalIntent_Show value)?  show_,TResult? Function( GoalIntent_Set value)?  set_,TResult? Function( GoalIntent_Clear value)?  clear,}){
final _that = this;
switch (_that) {
case GoalIntent_Show() when show_ != null:
return show_(_that);case GoalIntent_Set() when set_ != null:
return set_(_that);case GoalIntent_Clear() when clear != null:
return clear(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function()?  show_,TResult Function( String value)?  set_,TResult Function()?  clear,required TResult orElse(),}) {final _that = this;
switch (_that) {
case GoalIntent_Show() when show_ != null:
return show_();case GoalIntent_Set() when set_ != null:
return set_(_that.value);case GoalIntent_Clear() when clear != null:
return clear();case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function()  show_,required TResult Function( String value)  set_,required TResult Function()  clear,}) {final _that = this;
switch (_that) {
case GoalIntent_Show():
return show_();case GoalIntent_Set():
return set_(_that.value);case GoalIntent_Clear():
return clear();}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function()?  show_,TResult? Function( String value)?  set_,TResult? Function()?  clear,}) {final _that = this;
switch (_that) {
case GoalIntent_Show() when show_ != null:
return show_();case GoalIntent_Set() when set_ != null:
return set_(_that.value);case GoalIntent_Clear() when clear != null:
return clear();case _:
  return null;

}
}

}

/// @nodoc


class GoalIntent_Show extends GoalIntent {
  const GoalIntent_Show(): super._();
  






@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is GoalIntent_Show);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'GoalIntent.show_()';
}


}




/// @nodoc


class GoalIntent_Set extends GoalIntent {
  const GoalIntent_Set({required this.value}): super._();
  

 final  String value;

/// Create a copy of GoalIntent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$GoalIntent_SetCopyWith<GoalIntent_Set> get copyWith => _$GoalIntent_SetCopyWithImpl<GoalIntent_Set>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is GoalIntent_Set&&(identical(other.value, value) || other.value == value));
}


@override
int get hashCode => Object.hash(runtimeType,value);

@override
String toString() {
  return 'GoalIntent.set_(value: $value)';
}


}

/// @nodoc
abstract mixin class $GoalIntent_SetCopyWith<$Res> implements $GoalIntentCopyWith<$Res> {
  factory $GoalIntent_SetCopyWith(GoalIntent_Set value, $Res Function(GoalIntent_Set) _then) = _$GoalIntent_SetCopyWithImpl;
@useResult
$Res call({
 String value
});




}
/// @nodoc
class _$GoalIntent_SetCopyWithImpl<$Res>
    implements $GoalIntent_SetCopyWith<$Res> {
  _$GoalIntent_SetCopyWithImpl(this._self, this._then);

  final GoalIntent_Set _self;
  final $Res Function(GoalIntent_Set) _then;

/// Create a copy of GoalIntent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? value = null,}) {
  return _then(GoalIntent_Set(
value: null == value ? _self.value : value // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class GoalIntent_Clear extends GoalIntent {
  const GoalIntent_Clear(): super._();
  






@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is GoalIntent_Clear);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'GoalIntent.clear()';
}


}




/// @nodoc
mixin _$MachineUpdate {





@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is MachineUpdate);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'MachineUpdate()';
}


}

/// @nodoc
class $MachineUpdateCopyWith<$Res>  {
$MachineUpdateCopyWith(MachineUpdate _, $Res Function(MachineUpdate) __);
}


/// Adds pattern-matching-related methods to [MachineUpdate].
extension MachineUpdatePatterns on MachineUpdate {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( MachineUpdate_AttentionChanged value)?  attentionChanged,TResult Function( MachineUpdate_RunChanged value)?  runChanged,TResult Function( MachineUpdate_RunSettled value)?  runSettled,TResult Function( MachineUpdate_WorkersChanged value)?  workersChanged,TResult Function( MachineUpdate_DataChanged value)?  dataChanged,TResult Function( MachineUpdate_Reconnecting value)?  reconnecting,TResult Function( MachineUpdate_Ended value)?  ended,required TResult orElse(),}){
final _that = this;
switch (_that) {
case MachineUpdate_AttentionChanged() when attentionChanged != null:
return attentionChanged(_that);case MachineUpdate_RunChanged() when runChanged != null:
return runChanged(_that);case MachineUpdate_RunSettled() when runSettled != null:
return runSettled(_that);case MachineUpdate_WorkersChanged() when workersChanged != null:
return workersChanged(_that);case MachineUpdate_DataChanged() when dataChanged != null:
return dataChanged(_that);case MachineUpdate_Reconnecting() when reconnecting != null:
return reconnecting(_that);case MachineUpdate_Ended() when ended != null:
return ended(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( MachineUpdate_AttentionChanged value)  attentionChanged,required TResult Function( MachineUpdate_RunChanged value)  runChanged,required TResult Function( MachineUpdate_RunSettled value)  runSettled,required TResult Function( MachineUpdate_WorkersChanged value)  workersChanged,required TResult Function( MachineUpdate_DataChanged value)  dataChanged,required TResult Function( MachineUpdate_Reconnecting value)  reconnecting,required TResult Function( MachineUpdate_Ended value)  ended,}){
final _that = this;
switch (_that) {
case MachineUpdate_AttentionChanged():
return attentionChanged(_that);case MachineUpdate_RunChanged():
return runChanged(_that);case MachineUpdate_RunSettled():
return runSettled(_that);case MachineUpdate_WorkersChanged():
return workersChanged(_that);case MachineUpdate_DataChanged():
return dataChanged(_that);case MachineUpdate_Reconnecting():
return reconnecting(_that);case MachineUpdate_Ended():
return ended(_that);}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( MachineUpdate_AttentionChanged value)?  attentionChanged,TResult? Function( MachineUpdate_RunChanged value)?  runChanged,TResult? Function( MachineUpdate_RunSettled value)?  runSettled,TResult? Function( MachineUpdate_WorkersChanged value)?  workersChanged,TResult? Function( MachineUpdate_DataChanged value)?  dataChanged,TResult? Function( MachineUpdate_Reconnecting value)?  reconnecting,TResult? Function( MachineUpdate_Ended value)?  ended,}){
final _that = this;
switch (_that) {
case MachineUpdate_AttentionChanged() when attentionChanged != null:
return attentionChanged(_that);case MachineUpdate_RunChanged() when runChanged != null:
return runChanged(_that);case MachineUpdate_RunSettled() when runSettled != null:
return runSettled(_that);case MachineUpdate_WorkersChanged() when workersChanged != null:
return workersChanged(_that);case MachineUpdate_DataChanged() when dataChanged != null:
return dataChanged(_that);case MachineUpdate_Reconnecting() when reconnecting != null:
return reconnecting(_that);case MachineUpdate_Ended() when ended != null:
return ended(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function( int count)?  attentionChanged,TResult Function( String runId,  PlatformInt64 chatId,  String status,  String? step)?  runChanged,TResult Function( String runId)?  runSettled,TResult Function( PlatformInt64 chatId)?  workersChanged,TResult Function( String machineId,  PhoneChangeDomain domain)?  dataChanged,TResult Function( String reason)?  reconnecting,TResult Function( String reason)?  ended,required TResult orElse(),}) {final _that = this;
switch (_that) {
case MachineUpdate_AttentionChanged() when attentionChanged != null:
return attentionChanged(_that.count);case MachineUpdate_RunChanged() when runChanged != null:
return runChanged(_that.runId,_that.chatId,_that.status,_that.step);case MachineUpdate_RunSettled() when runSettled != null:
return runSettled(_that.runId);case MachineUpdate_WorkersChanged() when workersChanged != null:
return workersChanged(_that.chatId);case MachineUpdate_DataChanged() when dataChanged != null:
return dataChanged(_that.machineId,_that.domain);case MachineUpdate_Reconnecting() when reconnecting != null:
return reconnecting(_that.reason);case MachineUpdate_Ended() when ended != null:
return ended(_that.reason);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function( int count)  attentionChanged,required TResult Function( String runId,  PlatformInt64 chatId,  String status,  String? step)  runChanged,required TResult Function( String runId)  runSettled,required TResult Function( PlatformInt64 chatId)  workersChanged,required TResult Function( String machineId,  PhoneChangeDomain domain)  dataChanged,required TResult Function( String reason)  reconnecting,required TResult Function( String reason)  ended,}) {final _that = this;
switch (_that) {
case MachineUpdate_AttentionChanged():
return attentionChanged(_that.count);case MachineUpdate_RunChanged():
return runChanged(_that.runId,_that.chatId,_that.status,_that.step);case MachineUpdate_RunSettled():
return runSettled(_that.runId);case MachineUpdate_WorkersChanged():
return workersChanged(_that.chatId);case MachineUpdate_DataChanged():
return dataChanged(_that.machineId,_that.domain);case MachineUpdate_Reconnecting():
return reconnecting(_that.reason);case MachineUpdate_Ended():
return ended(_that.reason);}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function( int count)?  attentionChanged,TResult? Function( String runId,  PlatformInt64 chatId,  String status,  String? step)?  runChanged,TResult? Function( String runId)?  runSettled,TResult? Function( PlatformInt64 chatId)?  workersChanged,TResult? Function( String machineId,  PhoneChangeDomain domain)?  dataChanged,TResult? Function( String reason)?  reconnecting,TResult? Function( String reason)?  ended,}) {final _that = this;
switch (_that) {
case MachineUpdate_AttentionChanged() when attentionChanged != null:
return attentionChanged(_that.count);case MachineUpdate_RunChanged() when runChanged != null:
return runChanged(_that.runId,_that.chatId,_that.status,_that.step);case MachineUpdate_RunSettled() when runSettled != null:
return runSettled(_that.runId);case MachineUpdate_WorkersChanged() when workersChanged != null:
return workersChanged(_that.chatId);case MachineUpdate_DataChanged() when dataChanged != null:
return dataChanged(_that.machineId,_that.domain);case MachineUpdate_Reconnecting() when reconnecting != null:
return reconnecting(_that.reason);case MachineUpdate_Ended() when ended != null:
return ended(_that.reason);case _:
  return null;

}
}

}

/// @nodoc


class MachineUpdate_AttentionChanged extends MachineUpdate {
  const MachineUpdate_AttentionChanged({required this.count}): super._();
  

 final  int count;

/// Create a copy of MachineUpdate
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$MachineUpdate_AttentionChangedCopyWith<MachineUpdate_AttentionChanged> get copyWith => _$MachineUpdate_AttentionChangedCopyWithImpl<MachineUpdate_AttentionChanged>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is MachineUpdate_AttentionChanged&&(identical(other.count, count) || other.count == count));
}


@override
int get hashCode => Object.hash(runtimeType,count);

@override
String toString() {
  return 'MachineUpdate.attentionChanged(count: $count)';
}


}

/// @nodoc
abstract mixin class $MachineUpdate_AttentionChangedCopyWith<$Res> implements $MachineUpdateCopyWith<$Res> {
  factory $MachineUpdate_AttentionChangedCopyWith(MachineUpdate_AttentionChanged value, $Res Function(MachineUpdate_AttentionChanged) _then) = _$MachineUpdate_AttentionChangedCopyWithImpl;
@useResult
$Res call({
 int count
});




}
/// @nodoc
class _$MachineUpdate_AttentionChangedCopyWithImpl<$Res>
    implements $MachineUpdate_AttentionChangedCopyWith<$Res> {
  _$MachineUpdate_AttentionChangedCopyWithImpl(this._self, this._then);

  final MachineUpdate_AttentionChanged _self;
  final $Res Function(MachineUpdate_AttentionChanged) _then;

/// Create a copy of MachineUpdate
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? count = null,}) {
  return _then(MachineUpdate_AttentionChanged(
count: null == count ? _self.count : count // ignore: cast_nullable_to_non_nullable
as int,
  ));
}


}

/// @nodoc


class MachineUpdate_RunChanged extends MachineUpdate {
  const MachineUpdate_RunChanged({required this.runId, required this.chatId, required this.status, this.step}): super._();
  

 final  String runId;
 final  PlatformInt64 chatId;
 final  String status;
 final  String? step;

/// Create a copy of MachineUpdate
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$MachineUpdate_RunChangedCopyWith<MachineUpdate_RunChanged> get copyWith => _$MachineUpdate_RunChangedCopyWithImpl<MachineUpdate_RunChanged>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is MachineUpdate_RunChanged&&(identical(other.runId, runId) || other.runId == runId)&&(identical(other.chatId, chatId) || other.chatId == chatId)&&(identical(other.status, status) || other.status == status)&&(identical(other.step, step) || other.step == step));
}


@override
int get hashCode => Object.hash(runtimeType,runId,chatId,status,step);

@override
String toString() {
  return 'MachineUpdate.runChanged(runId: $runId, chatId: $chatId, status: $status, step: $step)';
}


}

/// @nodoc
abstract mixin class $MachineUpdate_RunChangedCopyWith<$Res> implements $MachineUpdateCopyWith<$Res> {
  factory $MachineUpdate_RunChangedCopyWith(MachineUpdate_RunChanged value, $Res Function(MachineUpdate_RunChanged) _then) = _$MachineUpdate_RunChangedCopyWithImpl;
@useResult
$Res call({
 String runId, PlatformInt64 chatId, String status, String? step
});




}
/// @nodoc
class _$MachineUpdate_RunChangedCopyWithImpl<$Res>
    implements $MachineUpdate_RunChangedCopyWith<$Res> {
  _$MachineUpdate_RunChangedCopyWithImpl(this._self, this._then);

  final MachineUpdate_RunChanged _self;
  final $Res Function(MachineUpdate_RunChanged) _then;

/// Create a copy of MachineUpdate
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? runId = null,Object? chatId = null,Object? status = null,Object? step = freezed,}) {
  return _then(MachineUpdate_RunChanged(
runId: null == runId ? _self.runId : runId // ignore: cast_nullable_to_non_nullable
as String,chatId: null == chatId ? _self.chatId : chatId // ignore: cast_nullable_to_non_nullable
as PlatformInt64,status: null == status ? _self.status : status // ignore: cast_nullable_to_non_nullable
as String,step: freezed == step ? _self.step : step // ignore: cast_nullable_to_non_nullable
as String?,
  ));
}


}

/// @nodoc


class MachineUpdate_RunSettled extends MachineUpdate {
  const MachineUpdate_RunSettled({required this.runId}): super._();
  

 final  String runId;

/// Create a copy of MachineUpdate
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$MachineUpdate_RunSettledCopyWith<MachineUpdate_RunSettled> get copyWith => _$MachineUpdate_RunSettledCopyWithImpl<MachineUpdate_RunSettled>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is MachineUpdate_RunSettled&&(identical(other.runId, runId) || other.runId == runId));
}


@override
int get hashCode => Object.hash(runtimeType,runId);

@override
String toString() {
  return 'MachineUpdate.runSettled(runId: $runId)';
}


}

/// @nodoc
abstract mixin class $MachineUpdate_RunSettledCopyWith<$Res> implements $MachineUpdateCopyWith<$Res> {
  factory $MachineUpdate_RunSettledCopyWith(MachineUpdate_RunSettled value, $Res Function(MachineUpdate_RunSettled) _then) = _$MachineUpdate_RunSettledCopyWithImpl;
@useResult
$Res call({
 String runId
});




}
/// @nodoc
class _$MachineUpdate_RunSettledCopyWithImpl<$Res>
    implements $MachineUpdate_RunSettledCopyWith<$Res> {
  _$MachineUpdate_RunSettledCopyWithImpl(this._self, this._then);

  final MachineUpdate_RunSettled _self;
  final $Res Function(MachineUpdate_RunSettled) _then;

/// Create a copy of MachineUpdate
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? runId = null,}) {
  return _then(MachineUpdate_RunSettled(
runId: null == runId ? _self.runId : runId // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class MachineUpdate_WorkersChanged extends MachineUpdate {
  const MachineUpdate_WorkersChanged({required this.chatId}): super._();


 final  PlatformInt64 chatId;

/// Create a copy of MachineUpdate
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$MachineUpdate_WorkersChangedCopyWith<MachineUpdate_WorkersChanged> get copyWith => _$MachineUpdate_WorkersChangedCopyWithImpl<MachineUpdate_WorkersChanged>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is MachineUpdate_WorkersChanged&&(identical(other.chatId, chatId) || other.chatId == chatId));
}


@override
int get hashCode => Object.hash(runtimeType,chatId);

@override
String toString() {
  return 'MachineUpdate.workersChanged(chatId: $chatId)';
}


}

/// @nodoc
abstract mixin class $MachineUpdate_WorkersChangedCopyWith<$Res> implements $MachineUpdateCopyWith<$Res> {
  factory $MachineUpdate_WorkersChangedCopyWith(MachineUpdate_WorkersChanged value, $Res Function(MachineUpdate_WorkersChanged) _then) = _$MachineUpdate_WorkersChangedCopyWithImpl;
@useResult
$Res call({
 PlatformInt64 chatId
});




}
/// @nodoc
class _$MachineUpdate_WorkersChangedCopyWithImpl<$Res>
    implements $MachineUpdate_WorkersChangedCopyWith<$Res> {
  _$MachineUpdate_WorkersChangedCopyWithImpl(this._self, this._then);

  final MachineUpdate_WorkersChanged _self;
  final $Res Function(MachineUpdate_WorkersChanged) _then;

/// Create a copy of MachineUpdate
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? chatId = null,}) {
  return _then(MachineUpdate_WorkersChanged(
chatId: null == chatId ? _self.chatId : chatId // ignore: cast_nullable_to_non_nullable
as PlatformInt64,
  ));
}


}

/// @nodoc


class MachineUpdate_DataChanged extends MachineUpdate {
  const MachineUpdate_DataChanged({required this.machineId, required this.domain}): super._();
  

 final  String machineId;
 final  PhoneChangeDomain domain;

/// Create a copy of MachineUpdate
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$MachineUpdate_DataChangedCopyWith<MachineUpdate_DataChanged> get copyWith => _$MachineUpdate_DataChangedCopyWithImpl<MachineUpdate_DataChanged>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is MachineUpdate_DataChanged&&(identical(other.machineId, machineId) || other.machineId == machineId)&&(identical(other.domain, domain) || other.domain == domain));
}


@override
int get hashCode => Object.hash(runtimeType,machineId,domain);

@override
String toString() {
  return 'MachineUpdate.dataChanged(machineId: $machineId, domain: $domain)';
}


}

/// @nodoc
abstract mixin class $MachineUpdate_DataChangedCopyWith<$Res> implements $MachineUpdateCopyWith<$Res> {
  factory $MachineUpdate_DataChangedCopyWith(MachineUpdate_DataChanged value, $Res Function(MachineUpdate_DataChanged) _then) = _$MachineUpdate_DataChangedCopyWithImpl;
@useResult
$Res call({
 String machineId, PhoneChangeDomain domain
});




}
/// @nodoc
class _$MachineUpdate_DataChangedCopyWithImpl<$Res>
    implements $MachineUpdate_DataChangedCopyWith<$Res> {
  _$MachineUpdate_DataChangedCopyWithImpl(this._self, this._then);

  final MachineUpdate_DataChanged _self;
  final $Res Function(MachineUpdate_DataChanged) _then;

/// Create a copy of MachineUpdate
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? machineId = null,Object? domain = null,}) {
  return _then(MachineUpdate_DataChanged(
machineId: null == machineId ? _self.machineId : machineId // ignore: cast_nullable_to_non_nullable
as String,domain: null == domain ? _self.domain : domain // ignore: cast_nullable_to_non_nullable
as PhoneChangeDomain,
  ));
}


}

/// @nodoc


class MachineUpdate_Reconnecting extends MachineUpdate {
  const MachineUpdate_Reconnecting({required this.reason}): super._();
  

 final  String reason;

/// Create a copy of MachineUpdate
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$MachineUpdate_ReconnectingCopyWith<MachineUpdate_Reconnecting> get copyWith => _$MachineUpdate_ReconnectingCopyWithImpl<MachineUpdate_Reconnecting>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is MachineUpdate_Reconnecting&&(identical(other.reason, reason) || other.reason == reason));
}


@override
int get hashCode => Object.hash(runtimeType,reason);

@override
String toString() {
  return 'MachineUpdate.reconnecting(reason: $reason)';
}


}

/// @nodoc
abstract mixin class $MachineUpdate_ReconnectingCopyWith<$Res> implements $MachineUpdateCopyWith<$Res> {
  factory $MachineUpdate_ReconnectingCopyWith(MachineUpdate_Reconnecting value, $Res Function(MachineUpdate_Reconnecting) _then) = _$MachineUpdate_ReconnectingCopyWithImpl;
@useResult
$Res call({
 String reason
});




}
/// @nodoc
class _$MachineUpdate_ReconnectingCopyWithImpl<$Res>
    implements $MachineUpdate_ReconnectingCopyWith<$Res> {
  _$MachineUpdate_ReconnectingCopyWithImpl(this._self, this._then);

  final MachineUpdate_Reconnecting _self;
  final $Res Function(MachineUpdate_Reconnecting) _then;

/// Create a copy of MachineUpdate
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? reason = null,}) {
  return _then(MachineUpdate_Reconnecting(
reason: null == reason ? _self.reason : reason // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class MachineUpdate_Ended extends MachineUpdate {
  const MachineUpdate_Ended({required this.reason}): super._();
  

 final  String reason;

/// Create a copy of MachineUpdate
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$MachineUpdate_EndedCopyWith<MachineUpdate_Ended> get copyWith => _$MachineUpdate_EndedCopyWithImpl<MachineUpdate_Ended>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is MachineUpdate_Ended&&(identical(other.reason, reason) || other.reason == reason));
}


@override
int get hashCode => Object.hash(runtimeType,reason);

@override
String toString() {
  return 'MachineUpdate.ended(reason: $reason)';
}


}

/// @nodoc
abstract mixin class $MachineUpdate_EndedCopyWith<$Res> implements $MachineUpdateCopyWith<$Res> {
  factory $MachineUpdate_EndedCopyWith(MachineUpdate_Ended value, $Res Function(MachineUpdate_Ended) _then) = _$MachineUpdate_EndedCopyWithImpl;
@useResult
$Res call({
 String reason
});




}
/// @nodoc
class _$MachineUpdate_EndedCopyWithImpl<$Res>
    implements $MachineUpdate_EndedCopyWith<$Res> {
  _$MachineUpdate_EndedCopyWithImpl(this._self, this._then);

  final MachineUpdate_Ended _self;
  final $Res Function(MachineUpdate_Ended) _then;

/// Create a copy of MachineUpdate
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? reason = null,}) {
  return _then(MachineUpdate_Ended(
reason: null == reason ? _self.reason : reason // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc
mixin _$PhoneBrowserUpdate {





@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is PhoneBrowserUpdate);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'PhoneBrowserUpdate()';
}


}

/// @nodoc
class $PhoneBrowserUpdateCopyWith<$Res>  {
$PhoneBrowserUpdateCopyWith(PhoneBrowserUpdate _, $Res Function(PhoneBrowserUpdate) __);
}


/// Adds pattern-matching-related methods to [PhoneBrowserUpdate].
extension PhoneBrowserUpdatePatterns on PhoneBrowserUpdate {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( PhoneBrowserUpdate_View value)?  view,TResult Function( PhoneBrowserUpdate_Frame value)?  frame,TResult Function( PhoneBrowserUpdate_Audio value)?  audio,TResult Function( PhoneBrowserUpdate_Gap value)?  gap,TResult Function( PhoneBrowserUpdate_Error value)?  error,required TResult orElse(),}){
final _that = this;
switch (_that) {
case PhoneBrowserUpdate_View() when view != null:
return view(_that);case PhoneBrowserUpdate_Frame() when frame != null:
return frame(_that);case PhoneBrowserUpdate_Audio() when audio != null:
return audio(_that);case PhoneBrowserUpdate_Gap() when gap != null:
return gap(_that);case PhoneBrowserUpdate_Error() when error != null:
return error(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( PhoneBrowserUpdate_View value)  view,required TResult Function( PhoneBrowserUpdate_Frame value)  frame,required TResult Function( PhoneBrowserUpdate_Audio value)  audio,required TResult Function( PhoneBrowserUpdate_Gap value)  gap,required TResult Function( PhoneBrowserUpdate_Error value)  error,}){
final _that = this;
switch (_that) {
case PhoneBrowserUpdate_View():
return view(_that);case PhoneBrowserUpdate_Frame():
return frame(_that);case PhoneBrowserUpdate_Audio():
return audio(_that);case PhoneBrowserUpdate_Gap():
return gap(_that);case PhoneBrowserUpdate_Error():
return error(_that);}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( PhoneBrowserUpdate_View value)?  view,TResult? Function( PhoneBrowserUpdate_Frame value)?  frame,TResult? Function( PhoneBrowserUpdate_Audio value)?  audio,TResult? Function( PhoneBrowserUpdate_Gap value)?  gap,TResult? Function( PhoneBrowserUpdate_Error value)?  error,}){
final _that = this;
switch (_that) {
case PhoneBrowserUpdate_View() when view != null:
return view(_that);case PhoneBrowserUpdate_Frame() when frame != null:
return frame(_that);case PhoneBrowserUpdate_Audio() when audio != null:
return audio(_that);case PhoneBrowserUpdate_Gap() when gap != null:
return gap(_that);case PhoneBrowserUpdate_Error() when error != null:
return error(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function( PhoneBrowserView view)?  view,TResult Function( String data,  int width,  int height)?  frame,TResult Function( String data,  int sampleRate,  int channels)?  audio,TResult Function()?  gap,TResult Function( String message)?  error,required TResult orElse(),}) {final _that = this;
switch (_that) {
case PhoneBrowserUpdate_View() when view != null:
return view(_that.view);case PhoneBrowserUpdate_Frame() when frame != null:
return frame(_that.data,_that.width,_that.height);case PhoneBrowserUpdate_Audio() when audio != null:
return audio(_that.data,_that.sampleRate,_that.channels);case PhoneBrowserUpdate_Gap() when gap != null:
return gap();case PhoneBrowserUpdate_Error() when error != null:
return error(_that.message);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function( PhoneBrowserView view)  view,required TResult Function( String data,  int width,  int height)  frame,required TResult Function( String data,  int sampleRate,  int channels)  audio,required TResult Function()  gap,required TResult Function( String message)  error,}) {final _that = this;
switch (_that) {
case PhoneBrowserUpdate_View():
return view(_that.view);case PhoneBrowserUpdate_Frame():
return frame(_that.data,_that.width,_that.height);case PhoneBrowserUpdate_Audio():
return audio(_that.data,_that.sampleRate,_that.channels);case PhoneBrowserUpdate_Gap():
return gap();case PhoneBrowserUpdate_Error():
return error(_that.message);}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function( PhoneBrowserView view)?  view,TResult? Function( String data,  int width,  int height)?  frame,TResult? Function( String data,  int sampleRate,  int channels)?  audio,TResult? Function()?  gap,TResult? Function( String message)?  error,}) {final _that = this;
switch (_that) {
case PhoneBrowserUpdate_View() when view != null:
return view(_that.view);case PhoneBrowserUpdate_Frame() when frame != null:
return frame(_that.data,_that.width,_that.height);case PhoneBrowserUpdate_Audio() when audio != null:
return audio(_that.data,_that.sampleRate,_that.channels);case PhoneBrowserUpdate_Gap() when gap != null:
return gap();case PhoneBrowserUpdate_Error() when error != null:
return error(_that.message);case _:
  return null;

}
}

}

/// @nodoc


class PhoneBrowserUpdate_View extends PhoneBrowserUpdate {
  const PhoneBrowserUpdate_View({required this.view}): super._();
  

 final  PhoneBrowserView view;

/// Create a copy of PhoneBrowserUpdate
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$PhoneBrowserUpdate_ViewCopyWith<PhoneBrowserUpdate_View> get copyWith => _$PhoneBrowserUpdate_ViewCopyWithImpl<PhoneBrowserUpdate_View>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is PhoneBrowserUpdate_View&&(identical(other.view, view) || other.view == view));
}


@override
int get hashCode => Object.hash(runtimeType,view);

@override
String toString() {
  return 'PhoneBrowserUpdate.view(view: $view)';
}


}

/// @nodoc
abstract mixin class $PhoneBrowserUpdate_ViewCopyWith<$Res> implements $PhoneBrowserUpdateCopyWith<$Res> {
  factory $PhoneBrowserUpdate_ViewCopyWith(PhoneBrowserUpdate_View value, $Res Function(PhoneBrowserUpdate_View) _then) = _$PhoneBrowserUpdate_ViewCopyWithImpl;
@useResult
$Res call({
 PhoneBrowserView view
});




}
/// @nodoc
class _$PhoneBrowserUpdate_ViewCopyWithImpl<$Res>
    implements $PhoneBrowserUpdate_ViewCopyWith<$Res> {
  _$PhoneBrowserUpdate_ViewCopyWithImpl(this._self, this._then);

  final PhoneBrowserUpdate_View _self;
  final $Res Function(PhoneBrowserUpdate_View) _then;

/// Create a copy of PhoneBrowserUpdate
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? view = null,}) {
  return _then(PhoneBrowserUpdate_View(
view: null == view ? _self.view : view // ignore: cast_nullable_to_non_nullable
as PhoneBrowserView,
  ));
}


}

/// @nodoc


class PhoneBrowserUpdate_Frame extends PhoneBrowserUpdate {
  const PhoneBrowserUpdate_Frame({required this.data, required this.width, required this.height}): super._();
  

 final  String data;
 final  int width;
 final  int height;

/// Create a copy of PhoneBrowserUpdate
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$PhoneBrowserUpdate_FrameCopyWith<PhoneBrowserUpdate_Frame> get copyWith => _$PhoneBrowserUpdate_FrameCopyWithImpl<PhoneBrowserUpdate_Frame>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is PhoneBrowserUpdate_Frame&&(identical(other.data, data) || other.data == data)&&(identical(other.width, width) || other.width == width)&&(identical(other.height, height) || other.height == height));
}


@override
int get hashCode => Object.hash(runtimeType,data,width,height);

@override
String toString() {
  return 'PhoneBrowserUpdate.frame(data: $data, width: $width, height: $height)';
}


}

/// @nodoc
abstract mixin class $PhoneBrowserUpdate_FrameCopyWith<$Res> implements $PhoneBrowserUpdateCopyWith<$Res> {
  factory $PhoneBrowserUpdate_FrameCopyWith(PhoneBrowserUpdate_Frame value, $Res Function(PhoneBrowserUpdate_Frame) _then) = _$PhoneBrowserUpdate_FrameCopyWithImpl;
@useResult
$Res call({
 String data, int width, int height
});




}
/// @nodoc
class _$PhoneBrowserUpdate_FrameCopyWithImpl<$Res>
    implements $PhoneBrowserUpdate_FrameCopyWith<$Res> {
  _$PhoneBrowserUpdate_FrameCopyWithImpl(this._self, this._then);

  final PhoneBrowserUpdate_Frame _self;
  final $Res Function(PhoneBrowserUpdate_Frame) _then;

/// Create a copy of PhoneBrowserUpdate
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? data = null,Object? width = null,Object? height = null,}) {
  return _then(PhoneBrowserUpdate_Frame(
data: null == data ? _self.data : data // ignore: cast_nullable_to_non_nullable
as String,width: null == width ? _self.width : width // ignore: cast_nullable_to_non_nullable
as int,height: null == height ? _self.height : height // ignore: cast_nullable_to_non_nullable
as int,
  ));
}


}

/// @nodoc


class PhoneBrowserUpdate_Audio extends PhoneBrowserUpdate {
  const PhoneBrowserUpdate_Audio({required this.data, required this.sampleRate, required this.channels}): super._();
  

 final  String data;
 final  int sampleRate;
 final  int channels;

/// Create a copy of PhoneBrowserUpdate
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$PhoneBrowserUpdate_AudioCopyWith<PhoneBrowserUpdate_Audio> get copyWith => _$PhoneBrowserUpdate_AudioCopyWithImpl<PhoneBrowserUpdate_Audio>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is PhoneBrowserUpdate_Audio&&(identical(other.data, data) || other.data == data)&&(identical(other.sampleRate, sampleRate) || other.sampleRate == sampleRate)&&(identical(other.channels, channels) || other.channels == channels));
}


@override
int get hashCode => Object.hash(runtimeType,data,sampleRate,channels);

@override
String toString() {
  return 'PhoneBrowserUpdate.audio(data: $data, sampleRate: $sampleRate, channels: $channels)';
}


}

/// @nodoc
abstract mixin class $PhoneBrowserUpdate_AudioCopyWith<$Res> implements $PhoneBrowserUpdateCopyWith<$Res> {
  factory $PhoneBrowserUpdate_AudioCopyWith(PhoneBrowserUpdate_Audio value, $Res Function(PhoneBrowserUpdate_Audio) _then) = _$PhoneBrowserUpdate_AudioCopyWithImpl;
@useResult
$Res call({
 String data, int sampleRate, int channels
});




}
/// @nodoc
class _$PhoneBrowserUpdate_AudioCopyWithImpl<$Res>
    implements $PhoneBrowserUpdate_AudioCopyWith<$Res> {
  _$PhoneBrowserUpdate_AudioCopyWithImpl(this._self, this._then);

  final PhoneBrowserUpdate_Audio _self;
  final $Res Function(PhoneBrowserUpdate_Audio) _then;

/// Create a copy of PhoneBrowserUpdate
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? data = null,Object? sampleRate = null,Object? channels = null,}) {
  return _then(PhoneBrowserUpdate_Audio(
data: null == data ? _self.data : data // ignore: cast_nullable_to_non_nullable
as String,sampleRate: null == sampleRate ? _self.sampleRate : sampleRate // ignore: cast_nullable_to_non_nullable
as int,channels: null == channels ? _self.channels : channels // ignore: cast_nullable_to_non_nullable
as int,
  ));
}


}

/// @nodoc


class PhoneBrowserUpdate_Gap extends PhoneBrowserUpdate {
  const PhoneBrowserUpdate_Gap(): super._();
  






@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is PhoneBrowserUpdate_Gap);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'PhoneBrowserUpdate.gap()';
}


}




/// @nodoc


class PhoneBrowserUpdate_Error extends PhoneBrowserUpdate {
  const PhoneBrowserUpdate_Error({required this.message}): super._();
  

 final  String message;

/// Create a copy of PhoneBrowserUpdate
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$PhoneBrowserUpdate_ErrorCopyWith<PhoneBrowserUpdate_Error> get copyWith => _$PhoneBrowserUpdate_ErrorCopyWithImpl<PhoneBrowserUpdate_Error>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is PhoneBrowserUpdate_Error&&(identical(other.message, message) || other.message == message));
}


@override
int get hashCode => Object.hash(runtimeType,message);

@override
String toString() {
  return 'PhoneBrowserUpdate.error(message: $message)';
}


}

/// @nodoc
abstract mixin class $PhoneBrowserUpdate_ErrorCopyWith<$Res> implements $PhoneBrowserUpdateCopyWith<$Res> {
  factory $PhoneBrowserUpdate_ErrorCopyWith(PhoneBrowserUpdate_Error value, $Res Function(PhoneBrowserUpdate_Error) _then) = _$PhoneBrowserUpdate_ErrorCopyWithImpl;
@useResult
$Res call({
 String message
});




}
/// @nodoc
class _$PhoneBrowserUpdate_ErrorCopyWithImpl<$Res>
    implements $PhoneBrowserUpdate_ErrorCopyWith<$Res> {
  _$PhoneBrowserUpdate_ErrorCopyWithImpl(this._self, this._then);

  final PhoneBrowserUpdate_Error _self;
  final $Res Function(PhoneBrowserUpdate_Error) _then;

/// Create a copy of PhoneBrowserUpdate
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? message = null,}) {
  return _then(PhoneBrowserUpdate_Error(
message: null == message ? _self.message : message // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc
mixin _$PhoneModelSelection {





@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is PhoneModelSelection);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'PhoneModelSelection()';
}


}

/// @nodoc
class $PhoneModelSelectionCopyWith<$Res>  {
$PhoneModelSelectionCopyWith(PhoneModelSelection _, $Res Function(PhoneModelSelection) __);
}


/// Adds pattern-matching-related methods to [PhoneModelSelection].
extension PhoneModelSelectionPatterns on PhoneModelSelection {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( PhoneModelSelection_Direct value)?  direct,TResult Function( PhoneModelSelection_PoolAlias value)?  poolAlias,required TResult orElse(),}){
final _that = this;
switch (_that) {
case PhoneModelSelection_Direct() when direct != null:
return direct(_that);case PhoneModelSelection_PoolAlias() when poolAlias != null:
return poolAlias(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( PhoneModelSelection_Direct value)  direct,required TResult Function( PhoneModelSelection_PoolAlias value)  poolAlias,}){
final _that = this;
switch (_that) {
case PhoneModelSelection_Direct():
return direct(_that);case PhoneModelSelection_PoolAlias():
return poolAlias(_that);}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( PhoneModelSelection_Direct value)?  direct,TResult? Function( PhoneModelSelection_PoolAlias value)?  poolAlias,}){
final _that = this;
switch (_that) {
case PhoneModelSelection_Direct() when direct != null:
return direct(_that);case PhoneModelSelection_PoolAlias() when poolAlias != null:
return poolAlias(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function( String providerId,  String accountId,  String modelId,  PhoneModelProtocol protocol)?  direct,TResult Function( String poolId,  String aliasId,  PlatformInt64 revision)?  poolAlias,required TResult orElse(),}) {final _that = this;
switch (_that) {
case PhoneModelSelection_Direct() when direct != null:
return direct(_that.providerId,_that.accountId,_that.modelId,_that.protocol);case PhoneModelSelection_PoolAlias() when poolAlias != null:
return poolAlias(_that.poolId,_that.aliasId,_that.revision);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function( String providerId,  String accountId,  String modelId,  PhoneModelProtocol protocol)  direct,required TResult Function( String poolId,  String aliasId,  PlatformInt64 revision)  poolAlias,}) {final _that = this;
switch (_that) {
case PhoneModelSelection_Direct():
return direct(_that.providerId,_that.accountId,_that.modelId,_that.protocol);case PhoneModelSelection_PoolAlias():
return poolAlias(_that.poolId,_that.aliasId,_that.revision);}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function( String providerId,  String accountId,  String modelId,  PhoneModelProtocol protocol)?  direct,TResult? Function( String poolId,  String aliasId,  PlatformInt64 revision)?  poolAlias,}) {final _that = this;
switch (_that) {
case PhoneModelSelection_Direct() when direct != null:
return direct(_that.providerId,_that.accountId,_that.modelId,_that.protocol);case PhoneModelSelection_PoolAlias() when poolAlias != null:
return poolAlias(_that.poolId,_that.aliasId,_that.revision);case _:
  return null;

}
}

}

/// @nodoc


class PhoneModelSelection_Direct extends PhoneModelSelection {
  const PhoneModelSelection_Direct({required this.providerId, required this.accountId, required this.modelId, required this.protocol}): super._();
  

 final  String providerId;
 final  String accountId;
 final  String modelId;
 final  PhoneModelProtocol protocol;

/// Create a copy of PhoneModelSelection
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$PhoneModelSelection_DirectCopyWith<PhoneModelSelection_Direct> get copyWith => _$PhoneModelSelection_DirectCopyWithImpl<PhoneModelSelection_Direct>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is PhoneModelSelection_Direct&&(identical(other.providerId, providerId) || other.providerId == providerId)&&(identical(other.accountId, accountId) || other.accountId == accountId)&&(identical(other.modelId, modelId) || other.modelId == modelId)&&(identical(other.protocol, protocol) || other.protocol == protocol));
}


@override
int get hashCode => Object.hash(runtimeType,providerId,accountId,modelId,protocol);

@override
String toString() {
  return 'PhoneModelSelection.direct(providerId: $providerId, accountId: $accountId, modelId: $modelId, protocol: $protocol)';
}


}

/// @nodoc
abstract mixin class $PhoneModelSelection_DirectCopyWith<$Res> implements $PhoneModelSelectionCopyWith<$Res> {
  factory $PhoneModelSelection_DirectCopyWith(PhoneModelSelection_Direct value, $Res Function(PhoneModelSelection_Direct) _then) = _$PhoneModelSelection_DirectCopyWithImpl;
@useResult
$Res call({
 String providerId, String accountId, String modelId, PhoneModelProtocol protocol
});




}
/// @nodoc
class _$PhoneModelSelection_DirectCopyWithImpl<$Res>
    implements $PhoneModelSelection_DirectCopyWith<$Res> {
  _$PhoneModelSelection_DirectCopyWithImpl(this._self, this._then);

  final PhoneModelSelection_Direct _self;
  final $Res Function(PhoneModelSelection_Direct) _then;

/// Create a copy of PhoneModelSelection
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? providerId = null,Object? accountId = null,Object? modelId = null,Object? protocol = null,}) {
  return _then(PhoneModelSelection_Direct(
providerId: null == providerId ? _self.providerId : providerId // ignore: cast_nullable_to_non_nullable
as String,accountId: null == accountId ? _self.accountId : accountId // ignore: cast_nullable_to_non_nullable
as String,modelId: null == modelId ? _self.modelId : modelId // ignore: cast_nullable_to_non_nullable
as String,protocol: null == protocol ? _self.protocol : protocol // ignore: cast_nullable_to_non_nullable
as PhoneModelProtocol,
  ));
}


}

/// @nodoc


class PhoneModelSelection_PoolAlias extends PhoneModelSelection {
  const PhoneModelSelection_PoolAlias({required this.poolId, required this.aliasId, required this.revision}): super._();
  

 final  String poolId;
 final  String aliasId;
 final  PlatformInt64 revision;

/// Create a copy of PhoneModelSelection
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$PhoneModelSelection_PoolAliasCopyWith<PhoneModelSelection_PoolAlias> get copyWith => _$PhoneModelSelection_PoolAliasCopyWithImpl<PhoneModelSelection_PoolAlias>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is PhoneModelSelection_PoolAlias&&(identical(other.poolId, poolId) || other.poolId == poolId)&&(identical(other.aliasId, aliasId) || other.aliasId == aliasId)&&(identical(other.revision, revision) || other.revision == revision));
}


@override
int get hashCode => Object.hash(runtimeType,poolId,aliasId,revision);

@override
String toString() {
  return 'PhoneModelSelection.poolAlias(poolId: $poolId, aliasId: $aliasId, revision: $revision)';
}


}

/// @nodoc
abstract mixin class $PhoneModelSelection_PoolAliasCopyWith<$Res> implements $PhoneModelSelectionCopyWith<$Res> {
  factory $PhoneModelSelection_PoolAliasCopyWith(PhoneModelSelection_PoolAlias value, $Res Function(PhoneModelSelection_PoolAlias) _then) = _$PhoneModelSelection_PoolAliasCopyWithImpl;
@useResult
$Res call({
 String poolId, String aliasId, PlatformInt64 revision
});




}
/// @nodoc
class _$PhoneModelSelection_PoolAliasCopyWithImpl<$Res>
    implements $PhoneModelSelection_PoolAliasCopyWith<$Res> {
  _$PhoneModelSelection_PoolAliasCopyWithImpl(this._self, this._then);

  final PhoneModelSelection_PoolAlias _self;
  final $Res Function(PhoneModelSelection_PoolAlias) _then;

/// Create a copy of PhoneModelSelection
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? poolId = null,Object? aliasId = null,Object? revision = null,}) {
  return _then(PhoneModelSelection_PoolAlias(
poolId: null == poolId ? _self.poolId : poolId // ignore: cast_nullable_to_non_nullable
as String,aliasId: null == aliasId ? _self.aliasId : aliasId // ignore: cast_nullable_to_non_nullable
as String,revision: null == revision ? _self.revision : revision // ignore: cast_nullable_to_non_nullable
as PlatformInt64,
  ));
}


}

/// @nodoc
mixin _$PhoneSkillListingScope {





@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is PhoneSkillListingScope);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'PhoneSkillListingScope()';
}


}

/// @nodoc
class $PhoneSkillListingScopeCopyWith<$Res>  {
$PhoneSkillListingScopeCopyWith(PhoneSkillListingScope _, $Res Function(PhoneSkillListingScope) __);
}


/// Adds pattern-matching-related methods to [PhoneSkillListingScope].
extension PhoneSkillListingScopePatterns on PhoneSkillListingScope {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( PhoneSkillListingScope_Personal value)?  personal,TResult Function( PhoneSkillListingScope_Project value)?  project,TResult Function( PhoneSkillListingScope_AllProjects value)?  allProjects,required TResult orElse(),}){
final _that = this;
switch (_that) {
case PhoneSkillListingScope_Personal() when personal != null:
return personal(_that);case PhoneSkillListingScope_Project() when project != null:
return project(_that);case PhoneSkillListingScope_AllProjects() when allProjects != null:
return allProjects(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( PhoneSkillListingScope_Personal value)  personal,required TResult Function( PhoneSkillListingScope_Project value)  project,required TResult Function( PhoneSkillListingScope_AllProjects value)  allProjects,}){
final _that = this;
switch (_that) {
case PhoneSkillListingScope_Personal():
return personal(_that);case PhoneSkillListingScope_Project():
return project(_that);case PhoneSkillListingScope_AllProjects():
return allProjects(_that);}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( PhoneSkillListingScope_Personal value)?  personal,TResult? Function( PhoneSkillListingScope_Project value)?  project,TResult? Function( PhoneSkillListingScope_AllProjects value)?  allProjects,}){
final _that = this;
switch (_that) {
case PhoneSkillListingScope_Personal() when personal != null:
return personal(_that);case PhoneSkillListingScope_Project() when project != null:
return project(_that);case PhoneSkillListingScope_AllProjects() when allProjects != null:
return allProjects(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function()?  personal,TResult Function( String directoryId)?  project,TResult Function()?  allProjects,required TResult orElse(),}) {final _that = this;
switch (_that) {
case PhoneSkillListingScope_Personal() when personal != null:
return personal();case PhoneSkillListingScope_Project() when project != null:
return project(_that.directoryId);case PhoneSkillListingScope_AllProjects() when allProjects != null:
return allProjects();case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function()  personal,required TResult Function( String directoryId)  project,required TResult Function()  allProjects,}) {final _that = this;
switch (_that) {
case PhoneSkillListingScope_Personal():
return personal();case PhoneSkillListingScope_Project():
return project(_that.directoryId);case PhoneSkillListingScope_AllProjects():
return allProjects();}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function()?  personal,TResult? Function( String directoryId)?  project,TResult? Function()?  allProjects,}) {final _that = this;
switch (_that) {
case PhoneSkillListingScope_Personal() when personal != null:
return personal();case PhoneSkillListingScope_Project() when project != null:
return project(_that.directoryId);case PhoneSkillListingScope_AllProjects() when allProjects != null:
return allProjects();case _:
  return null;

}
}

}

/// @nodoc


class PhoneSkillListingScope_Personal extends PhoneSkillListingScope {
  const PhoneSkillListingScope_Personal(): super._();
  






@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is PhoneSkillListingScope_Personal);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'PhoneSkillListingScope.personal()';
}


}




/// @nodoc


class PhoneSkillListingScope_Project extends PhoneSkillListingScope {
  const PhoneSkillListingScope_Project({required this.directoryId}): super._();
  

 final  String directoryId;

/// Create a copy of PhoneSkillListingScope
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$PhoneSkillListingScope_ProjectCopyWith<PhoneSkillListingScope_Project> get copyWith => _$PhoneSkillListingScope_ProjectCopyWithImpl<PhoneSkillListingScope_Project>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is PhoneSkillListingScope_Project&&(identical(other.directoryId, directoryId) || other.directoryId == directoryId));
}


@override
int get hashCode => Object.hash(runtimeType,directoryId);

@override
String toString() {
  return 'PhoneSkillListingScope.project(directoryId: $directoryId)';
}


}

/// @nodoc
abstract mixin class $PhoneSkillListingScope_ProjectCopyWith<$Res> implements $PhoneSkillListingScopeCopyWith<$Res> {
  factory $PhoneSkillListingScope_ProjectCopyWith(PhoneSkillListingScope_Project value, $Res Function(PhoneSkillListingScope_Project) _then) = _$PhoneSkillListingScope_ProjectCopyWithImpl;
@useResult
$Res call({
 String directoryId
});




}
/// @nodoc
class _$PhoneSkillListingScope_ProjectCopyWithImpl<$Res>
    implements $PhoneSkillListingScope_ProjectCopyWith<$Res> {
  _$PhoneSkillListingScope_ProjectCopyWithImpl(this._self, this._then);

  final PhoneSkillListingScope_Project _self;
  final $Res Function(PhoneSkillListingScope_Project) _then;

/// Create a copy of PhoneSkillListingScope
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? directoryId = null,}) {
  return _then(PhoneSkillListingScope_Project(
directoryId: null == directoryId ? _self.directoryId : directoryId // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class PhoneSkillListingScope_AllProjects extends PhoneSkillListingScope {
  const PhoneSkillListingScope_AllProjects(): super._();
  






@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is PhoneSkillListingScope_AllProjects);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'PhoneSkillListingScope.allProjects()';
}


}




/// @nodoc
mixin _$RunHistoryOrigin {





@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is RunHistoryOrigin);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'RunHistoryOrigin()';
}


}

/// @nodoc
class $RunHistoryOriginCopyWith<$Res>  {
$RunHistoryOriginCopyWith(RunHistoryOrigin _, $Res Function(RunHistoryOrigin) __);
}


/// Adds pattern-matching-related methods to [RunHistoryOrigin].
extension RunHistoryOriginPatterns on RunHistoryOrigin {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( RunHistoryOrigin_Session value)?  session,TResult Function( RunHistoryOrigin_Schedule value)?  schedule,TResult Function( RunHistoryOrigin_Connector value)?  connector,required TResult orElse(),}){
final _that = this;
switch (_that) {
case RunHistoryOrigin_Session() when session != null:
return session(_that);case RunHistoryOrigin_Schedule() when schedule != null:
return schedule(_that);case RunHistoryOrigin_Connector() when connector != null:
return connector(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( RunHistoryOrigin_Session value)  session,required TResult Function( RunHistoryOrigin_Schedule value)  schedule,required TResult Function( RunHistoryOrigin_Connector value)  connector,}){
final _that = this;
switch (_that) {
case RunHistoryOrigin_Session():
return session(_that);case RunHistoryOrigin_Schedule():
return schedule(_that);case RunHistoryOrigin_Connector():
return connector(_that);}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( RunHistoryOrigin_Session value)?  session,TResult? Function( RunHistoryOrigin_Schedule value)?  schedule,TResult? Function( RunHistoryOrigin_Connector value)?  connector,}){
final _that = this;
switch (_that) {
case RunHistoryOrigin_Session() when session != null:
return session(_that);case RunHistoryOrigin_Schedule() when schedule != null:
return schedule(_that);case RunHistoryOrigin_Connector() when connector != null:
return connector(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function()?  session,TResult Function( String occurrenceId)?  schedule,TResult Function( String connectionId)?  connector,required TResult orElse(),}) {final _that = this;
switch (_that) {
case RunHistoryOrigin_Session() when session != null:
return session();case RunHistoryOrigin_Schedule() when schedule != null:
return schedule(_that.occurrenceId);case RunHistoryOrigin_Connector() when connector != null:
return connector(_that.connectionId);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function()  session,required TResult Function( String occurrenceId)  schedule,required TResult Function( String connectionId)  connector,}) {final _that = this;
switch (_that) {
case RunHistoryOrigin_Session():
return session();case RunHistoryOrigin_Schedule():
return schedule(_that.occurrenceId);case RunHistoryOrigin_Connector():
return connector(_that.connectionId);}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function()?  session,TResult? Function( String occurrenceId)?  schedule,TResult? Function( String connectionId)?  connector,}) {final _that = this;
switch (_that) {
case RunHistoryOrigin_Session() when session != null:
return session();case RunHistoryOrigin_Schedule() when schedule != null:
return schedule(_that.occurrenceId);case RunHistoryOrigin_Connector() when connector != null:
return connector(_that.connectionId);case _:
  return null;

}
}

}

/// @nodoc


class RunHistoryOrigin_Session extends RunHistoryOrigin {
  const RunHistoryOrigin_Session(): super._();
  






@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is RunHistoryOrigin_Session);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'RunHistoryOrigin.session()';
}


}




/// @nodoc


class RunHistoryOrigin_Schedule extends RunHistoryOrigin {
  const RunHistoryOrigin_Schedule({required this.occurrenceId}): super._();
  

 final  String occurrenceId;

/// Create a copy of RunHistoryOrigin
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$RunHistoryOrigin_ScheduleCopyWith<RunHistoryOrigin_Schedule> get copyWith => _$RunHistoryOrigin_ScheduleCopyWithImpl<RunHistoryOrigin_Schedule>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is RunHistoryOrigin_Schedule&&(identical(other.occurrenceId, occurrenceId) || other.occurrenceId == occurrenceId));
}


@override
int get hashCode => Object.hash(runtimeType,occurrenceId);

@override
String toString() {
  return 'RunHistoryOrigin.schedule(occurrenceId: $occurrenceId)';
}


}

/// @nodoc
abstract mixin class $RunHistoryOrigin_ScheduleCopyWith<$Res> implements $RunHistoryOriginCopyWith<$Res> {
  factory $RunHistoryOrigin_ScheduleCopyWith(RunHistoryOrigin_Schedule value, $Res Function(RunHistoryOrigin_Schedule) _then) = _$RunHistoryOrigin_ScheduleCopyWithImpl;
@useResult
$Res call({
 String occurrenceId
});




}
/// @nodoc
class _$RunHistoryOrigin_ScheduleCopyWithImpl<$Res>
    implements $RunHistoryOrigin_ScheduleCopyWith<$Res> {
  _$RunHistoryOrigin_ScheduleCopyWithImpl(this._self, this._then);

  final RunHistoryOrigin_Schedule _self;
  final $Res Function(RunHistoryOrigin_Schedule) _then;

/// Create a copy of RunHistoryOrigin
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? occurrenceId = null,}) {
  return _then(RunHistoryOrigin_Schedule(
occurrenceId: null == occurrenceId ? _self.occurrenceId : occurrenceId // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class RunHistoryOrigin_Connector extends RunHistoryOrigin {
  const RunHistoryOrigin_Connector({required this.connectionId}): super._();
  

 final  String connectionId;

/// Create a copy of RunHistoryOrigin
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$RunHistoryOrigin_ConnectorCopyWith<RunHistoryOrigin_Connector> get copyWith => _$RunHistoryOrigin_ConnectorCopyWithImpl<RunHistoryOrigin_Connector>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is RunHistoryOrigin_Connector&&(identical(other.connectionId, connectionId) || other.connectionId == connectionId));
}


@override
int get hashCode => Object.hash(runtimeType,connectionId);

@override
String toString() {
  return 'RunHistoryOrigin.connector(connectionId: $connectionId)';
}


}

/// @nodoc
abstract mixin class $RunHistoryOrigin_ConnectorCopyWith<$Res> implements $RunHistoryOriginCopyWith<$Res> {
  factory $RunHistoryOrigin_ConnectorCopyWith(RunHistoryOrigin_Connector value, $Res Function(RunHistoryOrigin_Connector) _then) = _$RunHistoryOrigin_ConnectorCopyWithImpl;
@useResult
$Res call({
 String connectionId
});




}
/// @nodoc
class _$RunHistoryOrigin_ConnectorCopyWithImpl<$Res>
    implements $RunHistoryOrigin_ConnectorCopyWith<$Res> {
  _$RunHistoryOrigin_ConnectorCopyWithImpl(this._self, this._then);

  final RunHistoryOrigin_Connector _self;
  final $Res Function(RunHistoryOrigin_Connector) _then;

/// Create a copy of RunHistoryOrigin
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? connectionId = null,}) {
  return _then(RunHistoryOrigin_Connector(
connectionId: null == connectionId ? _self.connectionId : connectionId // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc
mixin _$RunStatus {





@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is RunStatus);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'RunStatus()';
}


}

/// @nodoc
class $RunStatusCopyWith<$Res>  {
$RunStatusCopyWith(RunStatus _, $Res Function(RunStatus) __);
}


/// Adds pattern-matching-related methods to [RunStatus].
extension RunStatusPatterns on RunStatus {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( RunStatus_Running value)?  running,TResult Function( RunStatus_Reconnecting value)?  reconnecting,TResult Function( RunStatus_Lost value)?  lost,TResult Function( RunStatus_Ended value)?  ended,required TResult orElse(),}){
final _that = this;
switch (_that) {
case RunStatus_Running() when running != null:
return running(_that);case RunStatus_Reconnecting() when reconnecting != null:
return reconnecting(_that);case RunStatus_Lost() when lost != null:
return lost(_that);case RunStatus_Ended() when ended != null:
return ended(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( RunStatus_Running value)  running,required TResult Function( RunStatus_Reconnecting value)  reconnecting,required TResult Function( RunStatus_Lost value)  lost,required TResult Function( RunStatus_Ended value)  ended,}){
final _that = this;
switch (_that) {
case RunStatus_Running():
return running(_that);case RunStatus_Reconnecting():
return reconnecting(_that);case RunStatus_Lost():
return lost(_that);case RunStatus_Ended():
return ended(_that);}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( RunStatus_Running value)?  running,TResult? Function( RunStatus_Reconnecting value)?  reconnecting,TResult? Function( RunStatus_Lost value)?  lost,TResult? Function( RunStatus_Ended value)?  ended,}){
final _that = this;
switch (_that) {
case RunStatus_Running() when running != null:
return running(_that);case RunStatus_Reconnecting() when reconnecting != null:
return reconnecting(_that);case RunStatus_Lost() when lost != null:
return lost(_that);case RunStatus_Ended() when ended != null:
return ended(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function()?  running,TResult Function( String reason)?  reconnecting,TResult Function( String reason)?  lost,TResult Function( RunOutcome outcome)?  ended,required TResult orElse(),}) {final _that = this;
switch (_that) {
case RunStatus_Running() when running != null:
return running();case RunStatus_Reconnecting() when reconnecting != null:
return reconnecting(_that.reason);case RunStatus_Lost() when lost != null:
return lost(_that.reason);case RunStatus_Ended() when ended != null:
return ended(_that.outcome);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function()  running,required TResult Function( String reason)  reconnecting,required TResult Function( String reason)  lost,required TResult Function( RunOutcome outcome)  ended,}) {final _that = this;
switch (_that) {
case RunStatus_Running():
return running();case RunStatus_Reconnecting():
return reconnecting(_that.reason);case RunStatus_Lost():
return lost(_that.reason);case RunStatus_Ended():
return ended(_that.outcome);}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function()?  running,TResult? Function( String reason)?  reconnecting,TResult? Function( String reason)?  lost,TResult? Function( RunOutcome outcome)?  ended,}) {final _that = this;
switch (_that) {
case RunStatus_Running() when running != null:
return running();case RunStatus_Reconnecting() when reconnecting != null:
return reconnecting(_that.reason);case RunStatus_Lost() when lost != null:
return lost(_that.reason);case RunStatus_Ended() when ended != null:
return ended(_that.outcome);case _:
  return null;

}
}

}

/// @nodoc


class RunStatus_Running extends RunStatus {
  const RunStatus_Running(): super._();
  






@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is RunStatus_Running);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'RunStatus.running()';
}


}




/// @nodoc


class RunStatus_Reconnecting extends RunStatus {
  const RunStatus_Reconnecting({required this.reason}): super._();
  

 final  String reason;

/// Create a copy of RunStatus
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$RunStatus_ReconnectingCopyWith<RunStatus_Reconnecting> get copyWith => _$RunStatus_ReconnectingCopyWithImpl<RunStatus_Reconnecting>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is RunStatus_Reconnecting&&(identical(other.reason, reason) || other.reason == reason));
}


@override
int get hashCode => Object.hash(runtimeType,reason);

@override
String toString() {
  return 'RunStatus.reconnecting(reason: $reason)';
}


}

/// @nodoc
abstract mixin class $RunStatus_ReconnectingCopyWith<$Res> implements $RunStatusCopyWith<$Res> {
  factory $RunStatus_ReconnectingCopyWith(RunStatus_Reconnecting value, $Res Function(RunStatus_Reconnecting) _then) = _$RunStatus_ReconnectingCopyWithImpl;
@useResult
$Res call({
 String reason
});




}
/// @nodoc
class _$RunStatus_ReconnectingCopyWithImpl<$Res>
    implements $RunStatus_ReconnectingCopyWith<$Res> {
  _$RunStatus_ReconnectingCopyWithImpl(this._self, this._then);

  final RunStatus_Reconnecting _self;
  final $Res Function(RunStatus_Reconnecting) _then;

/// Create a copy of RunStatus
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? reason = null,}) {
  return _then(RunStatus_Reconnecting(
reason: null == reason ? _self.reason : reason // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class RunStatus_Lost extends RunStatus {
  const RunStatus_Lost({required this.reason}): super._();
  

 final  String reason;

/// Create a copy of RunStatus
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$RunStatus_LostCopyWith<RunStatus_Lost> get copyWith => _$RunStatus_LostCopyWithImpl<RunStatus_Lost>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is RunStatus_Lost&&(identical(other.reason, reason) || other.reason == reason));
}


@override
int get hashCode => Object.hash(runtimeType,reason);

@override
String toString() {
  return 'RunStatus.lost(reason: $reason)';
}


}

/// @nodoc
abstract mixin class $RunStatus_LostCopyWith<$Res> implements $RunStatusCopyWith<$Res> {
  factory $RunStatus_LostCopyWith(RunStatus_Lost value, $Res Function(RunStatus_Lost) _then) = _$RunStatus_LostCopyWithImpl;
@useResult
$Res call({
 String reason
});




}
/// @nodoc
class _$RunStatus_LostCopyWithImpl<$Res>
    implements $RunStatus_LostCopyWith<$Res> {
  _$RunStatus_LostCopyWithImpl(this._self, this._then);

  final RunStatus_Lost _self;
  final $Res Function(RunStatus_Lost) _then;

/// Create a copy of RunStatus
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? reason = null,}) {
  return _then(RunStatus_Lost(
reason: null == reason ? _self.reason : reason // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class RunStatus_Ended extends RunStatus {
  const RunStatus_Ended({required this.outcome}): super._();
  

 final  RunOutcome outcome;

/// Create a copy of RunStatus
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$RunStatus_EndedCopyWith<RunStatus_Ended> get copyWith => _$RunStatus_EndedCopyWithImpl<RunStatus_Ended>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is RunStatus_Ended&&(identical(other.outcome, outcome) || other.outcome == outcome));
}


@override
int get hashCode => Object.hash(runtimeType,outcome);

@override
String toString() {
  return 'RunStatus.ended(outcome: $outcome)';
}


}

/// @nodoc
abstract mixin class $RunStatus_EndedCopyWith<$Res> implements $RunStatusCopyWith<$Res> {
  factory $RunStatus_EndedCopyWith(RunStatus_Ended value, $Res Function(RunStatus_Ended) _then) = _$RunStatus_EndedCopyWithImpl;
@useResult
$Res call({
 RunOutcome outcome
});




}
/// @nodoc
class _$RunStatus_EndedCopyWithImpl<$Res>
    implements $RunStatus_EndedCopyWith<$Res> {
  _$RunStatus_EndedCopyWithImpl(this._self, this._then);

  final RunStatus_Ended _self;
  final $Res Function(RunStatus_Ended) _then;

/// Create a copy of RunStatus
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? outcome = null,}) {
  return _then(RunStatus_Ended(
outcome: null == outcome ? _self.outcome : outcome // ignore: cast_nullable_to_non_nullable
as RunOutcome,
  ));
}


}

// dart format on
