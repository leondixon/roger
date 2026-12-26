use std::ops::Range;

/// why: AppKit counts in UTF-16 units and the fields count in bytes.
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
    let mut found = Vec::new();
    let mut from = 0;
    loop {
        let range = checker.checkSpellingOfString_startingAt(&string, from as isize);
        // why: after the last mistake the search starts again from the top.
        if range.length == 0 || range.location < from {
            return found;
        }
        from = range.location + range.length;
        found.extend(byte_range(text, range.location, range.length).map(|r| (r.start, r.end)));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_utf16_ranges_into_byte_ranges() {
        let text = "é 😀 helo";
        assert_eq!(byte_range(text, 0, 1), Some(0..2));
        assert_eq!(byte_range(text, 5, 4), Some(8..12));
        assert_eq!(&text[8..12], "helo");
        assert_eq!(byte_range(text, 5, 9), None);
    }
}
