use kanto_contracts::bots::{BotProjects, BotScope};

pub struct BotScopeRow {
    pub scope: BotScope,
    pub title: String,
    pub meta: &'static str,
}

/// Show the things the bot can do, in the order used by the bot editor.
pub fn scope_rows(
    projects: &BotProjects,
    secrets: &[String],
    project_name: impl Fn(&str) -> String,
) -> Vec<BotScopeRow> {
    let row = |scope, title, meta| BotScopeRow { scope, title, meta };
    let mut rows = match projects {
        BotProjects::All { .. } => {
            vec![row(
                BotScope::AllProjects,
                "All projects".into(),
                "Changes files",
            )]
        }
        BotProjects::Some(grants) => grants
            .iter()
            .map(|grant| {
                row(
                    BotScope::Project(grant.project_id.clone()),
                    project_name(&grant.project_id),
                    "Changes files and pushes",
                )
            })
            .collect(),
    };
    rows.push(row(
        BotScope::Commands,
        "Run commands".into(),
        "Anything it runs",
    ));
    rows.extend(secrets.iter().map(|name| {
        row(
            BotScope::Secret(name.clone()),
            name.clone(),
            "Reads this secret",
        )
    }));
    rows.push(row(
        BotScope::Messages,
        "Post on its own".into(),
        "Messages its chats without being asked",
    ));
    rows
}
