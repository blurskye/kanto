//! Which bots a message in a group chat is for. A name after `@` addresses that bot;
//! the bots answer in the order they are first named.
use kanto_contracts::bots::Bot;

/// The ids of the member bots `text` mentions by name, in order of first mention.
/// Names are matched without regard to case and may contain spaces; the longest
/// matching name wins. An `@` inside a word, such as an address, mentions nobody.
pub(crate) fn mentioned(text: &str, members: &[Bot]) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for (at, _) in text.match_indices('@') {
        let starts_word = text[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric() && c != '_');
        if !starts_word {
            continue;
        }
        let rest = &text[at + 1..];
        let best = members
            .iter()
            .filter(|bot| !found.contains(&bot.id))
            .filter(|bot| names(rest, bot.name.trim()))
            .max_by_key(|bot| bot.name.trim().len());
        if let Some(bot) = best {
            found.push(bot.id.clone());
        }
    }
    found
}

/// Whether `rest` begins with `name`, and the name ends there rather than inside a word.
fn names(rest: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let Some(head) = rest.get(..name.len()) else {
        return false;
    };
    (head == name || head.eq_ignore_ascii_case(name))
        && rest[name.len()..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric() && c != '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bot(id: &str, name: &str) -> Bot {
        Bot {
            id: id.into(),
            name: name.into(),
            icon: String::new(),
            avatar_seed: String::new(),
            instructions: String::new(),
            agent_id: "coding".into(),
            model_selection: None,
            provider: String::new(),
            model: String::new(),
            thinking_variant: String::new(),
            engine: Default::default(),
            ask_first: vec![kanto_contracts::bots::BotScope::Commands],
            secrets: Vec::new(),
            projects: Default::default(),
            revision: 1,
            created_at: 0,
        }
    }

    fn members() -> Vec<Bot> {
        vec![bot("a", "Ada"), bot("b", "Grace Hopper"), bot("c", "Grace")]
    }

    #[test]
    fn mentions_come_back_in_the_order_they_were_written() {
        assert_eq!(
            mentioned("@Grace Hopper then @ada please", &members()),
            ["b", "a"]
        );
    }

    #[test]
    fn the_longest_name_wins_and_a_bot_answers_once() {
        assert_eq!(
            mentioned("@grace hopper and @Grace", &members()),
            ["b", "c"]
        );
        assert_eq!(mentioned("@Ada @Ada @ada", &members()), ["a"]);
    }

    #[test]
    fn no_mention_addresses_nobody() {
        assert!(mentioned("hello team", &members()).is_empty());
        assert!(mentioned("mail ada@Ada.dev", &members()).is_empty());
        assert!(mentioned("@Adam is not Ada", &members()).is_empty());
        assert!(mentioned("@", &members()).is_empty());
        assert!(mentioned("@Nobody", &members()).is_empty());
    }

    #[test]
    fn punctuation_ends_a_name() {
        assert_eq!(mentioned("(@Ada), @Grace.", &members()), ["a", "c"]);
    }
}
