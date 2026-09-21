#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    pub level: u8,
    pub title: String,
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub name: String,
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub name: String,
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StructureIndex {
    pub headings: Vec<Heading>,
    pub labels: Vec<Label>,
    pub references: Vec<Reference>,
}

impl StructureIndex {
    pub fn parse(text: &str) -> Self {
        let mut index = Self::default();
        let mut line_start = 0usize;
        let mut in_raw_fence = false;
        for line in text.split_inclusive('\n') {
            let body = line.trim_end_matches(['\r', '\n']);
            let trimmed = body.trim_start();
            if trimmed.starts_with("```") {
                in_raw_fence = !in_raw_fence;
                line_start += line.chars().count();
                continue;
            }
            if !in_raw_fence && !trimmed.starts_with("//") {
                let indent = body.chars().take_while(|ch| ch.is_whitespace()).count();
                let content = body.chars().skip(indent).collect::<String>();
                let level = content.chars().take_while(|ch| *ch == '=').count();
                if level > 0 && content.chars().nth(level).is_some_and(char::is_whitespace) {
                    index.headings.push(Heading {
                        level: level.min(u8::MAX as usize) as u8,
                        title: content
                            .chars()
                            .skip(level)
                            .collect::<String>()
                            .trim()
                            .to_owned(),
                        offset: line_start + indent,
                    });
                }
                scan_inline(&content, line_start + indent, &mut index);
            }
            line_start += line.chars().count();
        }
        index
    }
}

fn scan_inline(line: &str, start: usize, index: &mut StructureIndex) {
    let chars: Vec<char> = line.chars().collect();
    let mut cursor = 0;
    while cursor < chars.len() {
        if chars[cursor] == '<'
            && let Some(end) = chars[cursor + 1..].iter().position(|ch| *ch == '>')
        {
            let end = cursor + 1 + end;
            let name: String = chars[cursor + 1..end].iter().collect();
            if valid_name(&name) {
                index.labels.push(Label {
                    name,
                    offset: start + cursor,
                });
            }
            cursor = end + 1;
            continue;
        }
        if chars[cursor] == '@' {
            let end = chars[cursor + 1..]
                .iter()
                .position(|ch| !is_name_char(*ch))
                .map_or(chars.len(), |end| cursor + 1 + end);
            let name: String = chars[cursor + 1..end].iter().collect();
            if valid_name(&name) {
                index.references.push(Reference {
                    name,
                    offset: start + cursor,
                });
            }
            cursor = end;
            continue;
        }
        cursor += 1;
    }
}

fn valid_name(value: &str) -> bool {
    !value.is_empty() && value.chars().all(is_name_char)
}

fn is_name_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '-' | '_' | ':')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexes_typst_structure_with_character_offsets() {
        let text = "= שלום\nSee @intro.\n== Intro <intro>\n";
        let index = StructureIndex::parse(text);
        assert_eq!(index.headings.len(), 2);
        assert_eq!(index.headings[0].title, "שלום");
        assert_eq!(index.labels[0].name, "intro");
        assert_eq!(index.references[0].name, "intro");
        assert_eq!(
            text.chars().nth(index.labels[0].offset),
            Some('<'),
            "offsets must be rope character offsets"
        );
    }

    #[test]
    fn skips_comments_and_fenced_raw_blocks() {
        let text = "// = hidden <no>\n```\n= raw <raw>\n```\n= visible <yes>";
        let index = StructureIndex::parse(text);
        assert_eq!(index.headings.len(), 1);
        assert_eq!(index.labels[0].name, "yes");
    }
}
