#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextDirection {
    Ltr,
    Rtl,
    #[default]
    Auto,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentSettings {
    pub tab_width: u8,
    pub language: Option<String>,
    pub direction: TextDirection,
}

impl Default for DocumentSettings {
    fn default() -> Self {
        Self {
            tab_width: 4,
            language: None,
            direction: TextDirection::Auto,
        }
    }
}

pub fn parse_modeline(text: &str) -> DocumentSettings {
    let lines: Vec<&str> = text.lines().collect();
    let mut settings = DocumentSettings::default();
    let mut candidates = lines.iter().take(5).copied().collect::<Vec<_>>();
    candidates.extend(lines.iter().rev().take(5).copied());
    for line in candidates {
        let Some(values) = line
            .trim()
            .strip_prefix("//")
            .map(str::trim)
            .and_then(|line| line.strip_prefix("typheme:"))
        else {
            continue;
        };
        for assignment in values.split([',', ';']) {
            let Some((key, value)) = assignment.trim().split_once('=') else {
                continue;
            };
            match key.trim() {
                "tab-size" | "tab-width" => {
                    if let Ok(width) = value.trim().parse::<u8>()
                        && (1..=16).contains(&width)
                    {
                        settings.tab_width = width;
                    }
                }
                "lang" | "language" => {
                    let value = value.trim();
                    if !value.is_empty()
                        && value
                            .chars()
                            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
                    {
                        settings.language = Some(value.to_owned());
                    }
                }
                "dir" | "direction" => {
                    settings.direction = match value.trim() {
                        "ltr" => TextDirection::Ltr,
                        "rtl" => TextDirection::Rtl,
                        _ => TextDirection::Auto,
                    };
                }
                _ => {}
            }
        }
    }
    settings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_top_and_bottom_modelines() {
        let text = "// typheme: language=he, direction=rtl\nhello\n// typheme: tab-size=2";
        assert_eq!(
            parse_modeline(text),
            DocumentSettings {
                tab_width: 2,
                language: Some("he".into()),
                direction: TextDirection::Rtl,
            }
        );
    }

    #[test]
    fn ignores_out_of_range_and_middle_modelines() {
        let text = [
            "// typheme: tab-size=40",
            "1",
            "2",
            "3",
            "4",
            "5",
            "// typheme: language=he",
            "6",
            "7",
            "8",
            "9",
            "10",
        ]
        .join("\n");
        assert_eq!(parse_modeline(&text), DocumentSettings::default());
    }
}
