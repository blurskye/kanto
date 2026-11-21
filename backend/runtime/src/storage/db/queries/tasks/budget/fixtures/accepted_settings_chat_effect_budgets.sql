-- Additive accepted ordinary-chat limits; no defaults or prior run rewrites.
create table if not exists accepted_settings_chat_effect_budgets (
    run_id text primary key references agent_runs(id) on delete cascade,
    principal_id text not null references users(id) on delete restrict,
    model_limit integer not null check(model_limit > 0),
    tool_limit integer not null check(tool_limit >= 0),
    deadline integer not null,
    model_used integer not null default 0 check(model_used >= 0),
    tool_used integer not null default 0 check(tool_used >= 0)
);
create trigger if not exists accepted_settings_chat_effect_budgets_immutable
before update of run_id,principal_id,model_limit,tool_limit,deadline on accepted_settings_chat_effect_budgets
begin select raise(abort, 'Accepted work limits are immutable'); end;
