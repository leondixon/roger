#[cfg(test)]
mod reply_paragraph_checks {
    use super::*;

    /// `Some` streams a chunk of text, `None` is a tool call; returns what reaches the chat.
    fn reply(steps: &[Option<&str>]) -> String {
        let mut router = ClankNarrationRouter::default();
        let mut chat = String::new();
        let now = Instant::now();
        for step in steps {
            match step {
                Some(text) => {
                    if let Some(out) = router.on_delta(text, None, now, &chat) {
                        chat.push_str(&out);
                    }
                }
                None => router.on_tool_call(None),
            }
        }
        if let Some(out) = router.finish(&chat) {
            chat.push_str(&out);
        }
        chat
    }

    fn assert_two_paragraphs(chat: &str) {
        let between = chat
            .trim()
            .strip_prefix("Checking servers.")
            .and_then(|rest| rest.strip_suffix("Building the check."));
        assert!(
            between.is_some_and(|gap| gap.chars().all(char::is_whitespace)
                && gap.matches('\n').count() == 2),
            "expected two paragraphs, got {chat:?}"
        );
    }

    #[test]
    fn text_before_and_after_a_tool_call_is_two_paragraphs() {
        assert_two_paragraphs(&reply(&[
            Some("Checking "),
            Some("servers."),
            None,
            Some("Building "),
            Some("the check."),
        ]));
    }

    #[test]
    fn several_tool_calls_in_a_row_still_give_one_blank_line() {
        assert_two_paragraphs(&reply(&[
            Some("Checking servers."),
            None,
            None,
            Some("Building the check."),
        ]));
    }

    #[test]
    fn text_without_a_tool_call_is_not_split() {
        assert_eq!(
            reply(&[Some("Checking "), Some("serv"), Some("ers.")]),
            "Checking servers."
        );
    }

    #[test]
    fn a_reply_starting_with_a_tool_call_has_no_leading_blank_line() {
        let chat = reply(&[None, Some("Building the check.")]);
        assert_eq!(chat.trim(), "Building the check.");
        assert!(!chat.starts_with('\n'), "got {chat:?}");
    }
}
