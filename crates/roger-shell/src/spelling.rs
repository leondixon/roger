use std::collections::HashSet;
use std::ops::Range;
use std::sync::{Mutex, OnceLock};

fn ignored_words() -> &'static Mutex<HashSet<String>> {
    static IGNORED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    IGNORED.get_or_init(|| Mutex::new(HashSet::new()))
}

/// why: AppKit counts in UTF-16 units and the fields count in bytes.
#[cfg(target_os = "macos")]
fn byte_range(text: &str, location: usize, length: usize) -> Option<Range<usize>> {
    let mut units = 0;
    let mut start = None;
    for (at, c) in text.char_indices().chain([(text.len(), ' ')]) {
        if units == location {
            start = Some(at);
        }
        if units == location + length {
            return start.map(|start| start..at);
        }
        units += c.len_utf16();
    }
    None
}

#[cfg(target_os = "macos")]
pub fn misspelled(text: &str) -> Vec<(usize, usize)> {
    use objc2_app_kit::NSSpellChecker;
    use objc2_foundation::NSString;

    let checker = NSSpellChecker::sharedSpellChecker();
    let string = NSString::from_str(text);
    let ignored = ignored_words()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut found = Vec::new();
    let mut from = 0;
    loop {
        let range = checker.checkSpellingOfString_startingAt(&string, from as isize);
        // why: after the last mistake the search starts again from the top.
        if range.length == 0 || range.location < from {
            return found;
        }
        from = range.location + range.length;
        if let Some(r) = byte_range(text, range.location, range.length) {
            if !text.get(r.clone()).is_some_and(|word| ignored.contains(word)) {
                found.push((r.start, r.end));
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub fn guesses(text: &str, word: Range<usize>) -> Vec<String> {
    use objc2_app_kit::NSSpellChecker;
    use objc2_foundation::{NSRange, NSString};

    let (Some(before), Some(word)) = (text.get(..word.start), text.get(word)) else {
        return Vec::new();
    };
    let range = NSRange::new(before.encode_utf16().count(), word.encode_utf16().count());
    let guesses = NSSpellChecker::sharedSpellChecker()
        .guessesForWordRange_inString_language_inSpellDocumentWithTag(
            range,
            &NSString::from_str(text),
            None,
            0,
        );
    let guesses = guesses.map(|found| found.iter().map(|guess| guess.to_string()).collect());
    guesses.unwrap_or_default()
}

pub fn ignore(word: &str) {
    if !word.is_empty() {
        ignored_words()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(word.to_string());
    }
}

#[cfg(target_os = "macos")]
pub fn learn(word: &str) {
    use objc2_app_kit::NSSpellChecker;
    use objc2_foundation::NSString;

    NSSpellChecker::sharedSpellChecker().learnWord(&NSString::from_str(word));
}

#[cfg(not(target_os = "macos"))]
pub fn misspelled(_text: &str) -> Vec<(usize, usize)> {
    Vec::new()
}

#[cfg(not(target_os = "macos"))]
pub fn guesses(_text: &str, _word: Range<usize>) -> Vec<String> {
    Vec::new()
}

#[cfg(not(target_os = "macos"))]
pub fn learn(_word: &str) {}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn finds_misspellings_with_utf16_prefixes_returns_guesses_and_ignores_words() {
        let checker = objc2_app_kit::NSSpellChecker::sharedSpellChecker();
        let lang = checker.language();
        checker.setAutomaticallyIdentifiesLanguages(false);
        let _ = checker.setLanguage(&lang);
        let text = "🚀 This sentence has a speling mistake in it.";
        let found = misspelled(text);
        let word_start = text.find("speling").unwrap();
        let word_end = word_start + "speling".len();
        assert!(
            found.contains(&(word_start, word_end)),
            "expected speling in {found:?}"
        );

        let suggestions = guesses(text, word_start..word_end);
        assert!(
            suggestions.iter().any(|guess| guess == "spelling"),
            "expected 'spelling' in {suggestions:?}"
        );

        let nonce = "rogerignoredwordxyzq";
        let sentence = format!("This sentence keeps {nonce} inside it.");
        let before = misspelled(&sentence);
        assert!(
            before
                .iter()
                .any(|&(a, b)| sentence.get(a..b) == Some(nonce)),
            "expected {nonce} to be flagged before ignore: {before:?}"
        );
        ignore(nonce);
        let after = misspelled(&sentence);
        assert!(
            after
                .iter()
                .all(|&(a, b)| sentence.get(a..b) != Some(nonce)),
            "expected {nonce} to be ignored after ignore(): {after:?}"
        );
    }
}
