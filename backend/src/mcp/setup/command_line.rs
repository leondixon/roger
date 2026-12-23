//! Splits a typed command the way a shell would quote it, without ever running a shell.

use super::guard::is_hidden_char;

pub fn split(input: &str) -> Result<Vec<String>, String> {
    const NO_SHELL: &str = "Roger runs one program directly, so pipes, redirects, `;`, `&` and `$(…)` don't work. Enter just the command that starts the server.";
    let input = input.trim();
    if input.chars().any(is_hidden_char) {
        return Err("Put the whole command on one line, without line breaks or tabs.".into());
    }
    if input.contains("${") {
        return Err(
            "Roger doesn't fill in ${…} placeholders. Replace it with the real value.".into(),
        );
    }
    if input.contains('`') || input.contains("$(") {
        return Err(NO_SHELL.into());
    }

    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut assignment = false;
    // Whether the current word had any quoting, which stops it reading as `NAME=value`.
    let mut quoted = false;
    let mut chars = input.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                    quoted = false;
                }
                continue;
            }
            '\'' => {
                quoted = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(c) => word.push(c),
                        None => return Err("A quote is left open. Close it and try again.".into()),
                    }
                }
            }
            '"' => {
                quoted = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(c @ ('"' | '\\' | '$')) => word.push(c),
                            Some(c) => word.extend(['\\', c]),
                            None => {
                                return Err("A quote is left open. Close it and try again.".into())
                            }
                        },
                        Some(c) => word.push(c),
                        None => return Err("A quote is left open. Close it and try again.".into()),
                    }
                }
            }
            '\\' => {
                quoted = true;
                match chars.next() {
                    Some(c) => word.push(c),
                    None => {
                        return Err("The command ends with a `\\`. Remove it and try again.".into())
                    }
                }
            }
            '|' | '<' | '>' | ';' | '&' => return Err(NO_SHELL.into()),
            '=' => {
                if words.is_empty() && !quoted && is_variable_name(&word) {
                    assignment = true;
                }
                word.push(c);
            }
            c => word.push(c),
        }
        in_word = true;
    }
    if in_word {
        words.push(word);
    }
    if assignment {
        return Err("Take the NAME=value part off the front of the command. Keys and settings aren't typed into the command.".into());
    }
    if words.first().is_none_or(|w| w.is_empty()) {
        return Err("Enter the command that starts the server.".into());
    }
    Ok(words)
}

fn is_variable_name(word: &str) -> bool {
    !word.is_empty()
        && !word.starts_with(|c: char| c.is_ascii_digit())
        && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The one unambiguous spelling of a command, so what is shown is exactly what runs.
pub fn quote(words: &[String]) -> String {
    words
        .iter()
        .enumerate()
        .map(|(i, word)| {
            let plain = !word.is_empty()
                && word
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c))
                && !(i == 0 && word.contains('='));
            if plain {
                word.clone()
            } else {
                format!("'{}'", word.replace('\'', r"'\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn splits_quotes_and_backslashes() {
        assert_eq!(
            split(r#"npx -y "@scope/pkg@1.0.0" 'a b' c\ d "e\"f" """#).unwrap(),
            words(&["npx", "-y", "@scope/pkg@1.0.0", "a b", "c d", "e\"f", ""])
        );
        assert_eq!(
            split("run 'a|b;c' --x=1").unwrap(),
            words(&["run", "a|b;c", "--x=1"])
        );
    }

    #[test]
    fn quoting_round_trips() {
        for original in [
            words(&["npx", "-y", "@playwright/mcp@0.0.86"]),
            words(&[
                "a=b",
                "with space",
                "it's",
                "",
                "a|b",
                "$HOME",
                "back\\slash",
                "\"q\"",
            ]),
        ] {
            assert_eq!(
                split(&quote(&original)).unwrap(),
                original,
                "{}",
                quote(&original)
            );
        }
    }

    #[test]
    fn refuses_shell_syntax() {
        for bad in [
            "a | b",
            "a > out",
            "a < in",
            "a; b",
            "a & b",
            "a `b`",
            "a $(b)",
            "a '${B}'",
            "a\nb",
            "TOKEN=abc npx server",
            "a 'open",
            "a \\",
            "   ",
            "npx \u{202E}server",
        ] {
            assert!(split(bad).is_err(), "{bad:?} should be refused");
        }
        assert!(split("TOKEN=abc npx server")
            .unwrap_err()
            .contains("NAME=value"));
    }
}
