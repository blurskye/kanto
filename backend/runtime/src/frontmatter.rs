//! The `---` header of a markdown file, as used by `SKILL.md` and agent files.
//! Only the shapes those files use are understood: `key: value`, quoted values,
//! folded or literal blocks (`>` and `|`) and `- item` lists.

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Document {
    fields: Vec<(String, Vec<String>)>,
    pub body: String,
}

impl Document {
    /// The value of a key, with list items joined by commas.
    pub fn text(&self, key: &str) -> Option<String> {
        self.fields
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, values)| values.join(", "))
            .filter(|value| !value.is_empty())
    }

    /// The items of a key written as `a, b`, `[a, b]` or as a `- a` list.
    pub fn list(&self, key: &str) -> Option<Vec<String>> {
        let (_, values) = self.fields.iter().find(|(name, _)| name == key)?;
        Some(
            values
                .iter()
                .map(|value| value.trim().trim_start_matches('[').trim_end_matches(']'))
                .flat_map(|value| value.split(','))
                .map(|item| unquote(item.trim()))
                .filter(|item| !item.is_empty())
                .collect(),
        )
    }
}

/// None when the text does not start with a `---` header.
pub fn parse(text: &str) -> Option<Document> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.split_inclusive('\n');
    let first = lines.next()?;
    if first.trim_end() != "---" {
        return None;
    }
    let mut header = Vec::new();
    let mut body = None;
    let mut consumed = first.len();
    for line in lines {
        consumed += line.len();
        if line.trim_end() == "---" {
            body = Some(text.get(consumed..).unwrap_or("").to_owned());
            break;
        }
        header.push(line.trim_end_matches(['\r', '\n']));
    }
    let body = body?;
    let mut fields: Vec<(String, Vec<String>)> = Vec::new();
    let mut block: Option<(bool, Vec<String>)> = None;
    for line in header {
        if line.trim().is_empty() {
            if let Some((_, lines)) = block.as_mut() {
                lines.push(String::new());
            }
            continue;
        }
        let indented = line.starts_with([' ', '\t']);
        if indented || line.trim_start().starts_with("- ") {
            let item = line.trim();
            let Some((_, values)) = fields.last_mut() else {
                continue;
            };
            if let Some((_, lines)) = block.as_mut() {
                lines.push(item.to_owned());
            } else if let Some(item) = item.strip_prefix("- ") {
                values.push(unquote(item.trim()));
            }
            continue;
        }
        if let Some((folded, lines)) = block.take() {
            if let Some((_, values)) = fields.last_mut() {
                *values = vec![lines.join(if folded { " " } else { "\n" })];
            }
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if matches!(value, ">" | ">-" | ">+" | "|" | "|-" | "|+") {
            block = Some((value.starts_with('>'), Vec::new()));
            fields.push((key.trim().to_owned(), Vec::new()));
        } else if value.is_empty() {
            fields.push((key.trim().to_owned(), Vec::new()));
        } else {
            fields.push((key.trim().to_owned(), vec![unquote(value)]));
        }
    }
    if let Some((folded, lines)) = block {
        if let Some((_, values)) = fields.last_mut() {
            *values = vec![lines.join(if folded { " " } else { "\n" })];
        }
    }
    Some(Document { fields, body })
}

fn unquote(value: &str) -> String {
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            return inner.to_owned();
        }
    }
    value.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_plain_quoted_folded_and_list_fields() {
        let doc = parse(
            "---\nname: reviewer\ndescription: \"Reviews code: carefully\"\ntools: Read, Grep, Bash\nnotes: >\n  one\n  two\nmodel: sonnet\n---\nBody text\n",
        )
        .unwrap();
        assert_eq!(doc.text("name").as_deref(), Some("reviewer"));
        assert_eq!(
            doc.text("description").as_deref(),
            Some("Reviews code: carefully")
        );
        assert_eq!(doc.list("tools").unwrap(), ["Read", "Grep", "Bash"]);
        assert_eq!(doc.text("notes").as_deref(), Some("one two"));
        assert_eq!(doc.text("model").as_deref(), Some("sonnet"));
        assert_eq!(doc.body, "Body text\n");
    }

    #[test]
    fn block_paragraphs_survive_unindented_blank_lines() {
        for (marker, expected) in [
            ("|", "First paragraph\n\nSecond paragraph"),
            (">", "First paragraph  Second paragraph"),
        ] {
            let doc = parse(&format!(
                "---\ndescription: {marker}\n  First paragraph\n\n  Second paragraph\nname: example\n---\n"
            ))
            .unwrap();
            assert_eq!(doc.text("description").as_deref(), Some(expected));
            assert_eq!(doc.text("name").as_deref(), Some("example"));
        }
    }

    #[test]
    fn reads_inline_lists() {
        let doc = parse("---\ntools: [Read, \"Grep\"]\n---\n").unwrap();
        assert_eq!(doc.list("tools").unwrap(), ["Read", "Grep"]);
    }

    #[test]
    fn reads_dash_lists_and_crlf_files() {
        let doc = parse("---\r\nname: a\r\ntools:\r\n  - Read\r\n  - \"Edit\"\r\n---\r\nBody\r\n")
            .unwrap();
        assert_eq!(doc.list("tools").unwrap(), ["Read", "Edit"]);
        assert_eq!(doc.body, "Body\r\n");
    }

    #[test]
    fn text_without_a_header_or_closing_line_is_not_a_document() {
        assert!(parse("# Just markdown\n").is_none());
        assert!(parse("---\nname: a\nno end").is_none());
    }
}
