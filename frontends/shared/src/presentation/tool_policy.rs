//! The settings words for tool rules: the approval a rule asks for, the restrictions a rule can
//! hold, and the built-in tools a rule can name. The graphical and native settings both use these.

use kanto_contracts::tools::policy::{RuleChoice, ToolRule};

/// The tools Kanto itself offers, in the order the settings list them.
pub const BUILTIN_TOOLS: &[&str] = &[
    "list_projects",
    "tool_search",
    "glob",
    "grep",
    "file_read",
    "read_attachment",
    "file_patch",
    "command_run",
    "todo_write",
    "set_chat_project",
    "propose_plan",
    "create_project",
    "create_task",
    "subagent_start",
    "subagent_list",
    "subagent_stop",
    "subagent_message",
    "memory",
    "web_fetch",
    "command_output",
    "command_stop",
    "ask_user",
    "show",
];

/// The label for a saved tool rule choice.
pub fn rule_label(choice: RuleChoice) -> &'static str {
    match choice {
        RuleChoice::Allow => "Allow",
        RuleChoice::Block => "Block",
    }
}

/// The four kinds of restriction a tool rule can hold, in the order the settings list them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restriction {
    Projects,
    Paths,
    Programs,
    Hosts,
}

impl Restriction {
    pub const ALL: [Restriction; 4] = [
        Restriction::Projects,
        Restriction::Paths,
        Restriction::Programs,
        Restriction::Hosts,
    ];

    /// The words a restriction shows.
    pub fn label(self) -> &'static str {
        match self {
            Restriction::Projects => "Project directory IDs",
            Restriction::Paths => "Project-relative path prefixes",
            Restriction::Programs => "Exact executor program identities",
            Restriction::Hosts => "Exact network hosts",
        }
    }
}

/// The list a rule restricts this way. `None` means the rule adds no restriction of this kind.
pub fn restriction_list(rule: &ToolRule, restriction: Restriction) -> Option<&Vec<String>> {
    match restriction {
        Restriction::Projects => rule.projects.as_ref(),
        Restriction::Paths => rule.paths.as_ref(),
        Restriction::Programs => rule.programs.as_ref(),
        Restriction::Hosts => rule.hosts.as_ref(),
    }
}

/// Sets the list a rule restricts this way. `None` removes the restriction; an empty list permits
/// nothing.
pub fn set_restriction(rule: &mut ToolRule, restriction: Restriction, values: Option<Vec<String>>) {
    match restriction {
        Restriction::Projects => rule.projects = values,
        Restriction::Paths => rule.paths = values,
        Restriction::Programs => rule.programs = values,
        Restriction::Hosts => rule.hosts = values,
    }
}

/// The most entries one restriction can hold, as the daemon checks it.
pub const MAX_RESTRICTION_ENTRIES: usize = 128;

/// The entries a restriction keeps when saved: surrounding space and blank lines go, and a path
/// prefix loses any trailing slash, so `src/` saves as `src`.
pub fn clean_entries(
    restriction: Restriction,
    typed: impl IntoIterator<Item = String>,
) -> Vec<String> {
    typed
        .into_iter()
        .map(|entry| {
            let entry = entry.trim();
            match restriction {
                Restriction::Paths => entry.trim_end_matches('/').to_owned(),
                _ => entry.to_owned(),
            }
        })
        .filter(|entry| !entry.is_empty())
        .collect()
}

/// Why the entries of a restriction cannot be saved, in words the form can show. `None` when they
/// can. The daemon checks the same rules, but its refusal does not say which entry failed.
pub fn entries_problem(restriction: Restriction, entries: &[String]) -> Option<String> {
    if entries.len() > MAX_RESTRICTION_ENTRIES {
        return Some(format!(
            "A restriction holds at most {MAX_RESTRICTION_ENTRIES} entries."
        ));
    }
    if entries
        .iter()
        .any(|entry| entry.len() > 4096 || entry.contains('\0'))
    {
        return Some(
            "An entry is too long or contains a character that is not allowed.".to_owned(),
        );
    }
    match restriction {
        Restriction::Paths => entries
            .iter()
            .find(|entry| !is_relative_path(entry))
            .map(|entry| {
                format!(
                    "\"{entry}\" is not a path inside the project. Use a relative path such as src/lib, with no leading /, no backslash, and no . or .. parts."
                )
            }),
        Restriction::Hosts => entries
            .iter()
            .find(|host| !is_exact_host(host))
            .map(|host| format!("\"{host}\" is not an exact lower-case host name, such as api.example.com.")),
        Restriction::Projects | Restriction::Programs => None,
    }
}

fn is_relative_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn is_exact_host(host: &str) -> bool {
    !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule() -> ToolRule {
        ToolRule {
            tool: "file_read".into(),
            enabled: true,
            granted: false,
            rule: RuleChoice::Allow,
            projects: None,
            paths: None,
            programs: None,
            hosts: None,
        }
    }

    #[test]
    fn an_empty_restriction_permits_nothing_and_none_removes_it() {
        let mut rule = rule();
        set_restriction(&mut rule, Restriction::Paths, Some(Vec::new()));
        assert_eq!(
            restriction_list(&rule, Restriction::Paths),
            Some(&Vec::new())
        );
        set_restriction(&mut rule, Restriction::Paths, None);
        assert_eq!(restriction_list(&rule, Restriction::Paths), None);
    }

    #[test]
    fn a_trailing_slash_and_blank_lines_are_not_saved() {
        let cleaned = clean_entries(
            Restriction::Paths,
            ["  src/  ".to_owned(), String::new(), "lib".to_owned()],
        );
        assert_eq!(cleaned, vec!["src".to_owned(), "lib".to_owned()]);
        assert_eq!(entries_problem(Restriction::Paths, &cleaned), None);
    }

    #[test]
    fn paths_must_stay_inside_the_project() {
        assert!(entries_problem(Restriction::Paths, &["/etc".to_owned()]).is_some());
        assert!(entries_problem(Restriction::Paths, &["src/../x".to_owned()]).is_some());
        assert!(entries_problem(Restriction::Paths, &["src//x".to_owned()]).is_some());
        assert_eq!(
            entries_problem(Restriction::Paths, &["src/lib".to_owned()]),
            None
        );
    }

    #[test]
    fn hosts_are_exact_lower_case_names() {
        assert!(entries_problem(Restriction::Hosts, &["API.example.com".to_owned()]).is_some());
        assert_eq!(
            entries_problem(Restriction::Hosts, &["api.example.com".to_owned()]),
            None
        );
    }

    #[test]
    fn built_in_tool_names_are_unique() {
        let mut names = BUILTIN_TOOLS.to_vec();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), BUILTIN_TOOLS.len());
    }
}
