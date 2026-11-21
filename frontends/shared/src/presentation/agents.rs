//! The role an agent profile plays, as the graphical agent settings word it, and the rules that
//! keep the roster usable.

/// The words for an agent's role in chat or in delegation.
pub fn agent_role_label(is_main_agent: bool) -> &'static str {
    if is_main_agent {
        "Available in chat"
    } else {
        "Available for delegation"
    }
}

/// Index into the mock's seven agent hues (blue, green, orange, purple, pink, cyan, yellow).
pub fn agent_hue_index(name: &str) -> usize {
    name.chars()
        .fold(7i32, |hash, letter| {
            let first = letter.encode_utf16(&mut [0; 2])[0];
            hash.wrapping_mul(31).wrapping_add(i32::from(first))
        })
        .rem_euclid(7) as usize
}

/// The id of a new agent profile, made from an id the daemon allocates.
pub fn new_agent_id(allocated: &str) -> String {
    format!("agent-{allocated}")
}

/// Whether `agent_id` is the only agent available for delegation, so it cannot be removed.
/// `agents` lists each agent's id and whether it is available for delegation.
pub fn is_last_subagent<'a>(
    agents: impl IntoIterator<Item = (&'a str, bool)>,
    agent_id: &str,
) -> bool {
    let mut subagents = agents
        .into_iter()
        .filter(|(_, is_subagent)| *is_subagent)
        .map(|(id, _)| id);
    subagents.next() == Some(agent_id) && subagents.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_sole_delegation_agent_is_last() {
        let roster = [("reviewer", true), ("chat", false)];
        assert!(is_last_subagent(roster, "reviewer"));
        assert!(!is_last_subagent(roster, "chat"));
        assert!(!is_last_subagent([("a", true), ("b", true)], "a"));
    }

    #[test]
    fn new_agents_take_their_id_from_the_allocated_one() {
        assert_eq!(new_agent_id("42"), "agent-42");
    }
}
