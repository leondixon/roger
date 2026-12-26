pub const PLAIN_VIEW_STORAGE_KEY: &str = "roger.plainView";

pub fn parse_plain_view(stored: Option<&str>) -> bool {
    stored == Some("true")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_stored_true_turns_it_on() {
        assert!(parse_plain_view(Some(&true.to_string())));
        for stored in [None, Some("false"), Some("1"), Some("")] {
            assert!(!parse_plain_view(stored));
        }
    }
}
