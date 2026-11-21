//! Skills and agent files found on disk, shown in Settings.
mod desktop;
mod file_agents;
mod settings;

pub(crate) use desktop::DesktopSkills;
pub(crate) use file_agents::FileAgentsSection;
pub(crate) use settings::SkillsSettingsPanel;

fn scope_label(scope: kanto_contracts::skills::SkillScope) -> &'static str {
    use kanto_contracts::skills::SkillScope;
    match scope {
        SkillScope::Personal => "Personal",
        SkillScope::Project => "This project",
    }
}
