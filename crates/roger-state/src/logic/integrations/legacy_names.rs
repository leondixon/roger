use std::collections::BTreeMap;

const OLD_PREFIX: &str = "clankers.";

/// Moves preferences saved under the app's old name, keeping any value already saved under the new one.
pub fn adopt_legacy_keys(preferences: &mut BTreeMap<String, String>) {
    let old: Vec<String> = preferences
        .keys()
        .filter(|key| key.starts_with(OLD_PREFIX))
        .cloned()
        .collect();
    for old_key in old {
        if let Some(value) = preferences.remove(&old_key) {
            preferences
                .entry(format!("roger.{}", &old_key[OLD_PREFIX.len()..]))
                .or_insert(value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn moves_every_preference_and_leaves_unrelated_keys() {
        let mut preferences = map(&[
            ("clankers.linearPane", "a"),
            ("clankers.orchestrator.replyCards.v1", "b"),
            ("roger.setup.seen", "1"),
            ("theme", "dark"),
            ("clankersish", "c"),
        ]);
        adopt_legacy_keys(&mut preferences);
        assert_eq!(
            preferences,
            map(&[
                ("roger.linearPane", "a"),
                ("roger.orchestrator.replyCards.v1", "b"),
                ("roger.setup.seen", "1"),
                ("theme", "dark"),
                ("clankersish", "c"),
            ])
        );
    }

    #[test]
    fn keeps_a_value_already_saved_under_the_new_key() {
        let mut preferences = map(&[("clankers.orbitStyle", "old"), ("roger.orbitStyle", "new")]);
        adopt_legacy_keys(&mut preferences);
        assert_eq!(preferences, map(&[("roger.orbitStyle", "new")]));
    }
}
