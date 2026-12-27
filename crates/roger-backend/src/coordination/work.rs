//! Issue-key parsing, and the tables of the retired work board, whose saved items are kept.

use std::collections::HashSet;

/// Extract Linear-style issue keys (`ENG-123`, `PRD-42`) from free text, branches, or titles.
pub fn extract_linear_keys(text: &str) -> Vec<String> {
    const IGNORED_PREFIXES: &[&str] = &[
        "UTF", "SHA", "MD", "HTTP", "HTTPS", "TLS", "SSL", "AES", "RSA", "ECDSA", "ISO", "RFC",
        "CVE", "CWE", "BASE", "INT", "UINT", "FLOAT", "ARM", "X86", "AMD", "WIN", "MAC", "IOS",
        "API", "SQL", "TCP", "UDP", "DNS", "SSH", "JWT", "OAuth", "AC",
    ];
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut keys = Vec::new();
    let mut seen = HashSet::new();
    let mut i = 0;

    while i < len {
        if bytes[i].is_ascii_alphabetic() {
            // Require word boundary before prefix (not preceded by ASCII alphanumeric)
            let boundary_before = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            if boundary_before {
                let start = i;
                while i < len && bytes[i].is_ascii_alphanumeric() {
                    i += 1;
                }
                let prefix_end = i;
                let prefix_len = prefix_end - start;
                if (2..=8).contains(&prefix_len)
                    && bytes[start].is_ascii_alphabetic()
                    && i < len
                    && bytes[i] == b'-'
                {
                    let dash_idx = i;
                    let num_start = dash_idx + 1;
                    let mut num_end = num_start;
                    while num_end < len && bytes[num_end].is_ascii_digit() {
                        num_end += 1;
                    }
                    let num_len = num_end - num_start;
                    let boundary_after =
                        num_end == len || !bytes[num_end].is_ascii_alphanumeric();
                    if (1..=6).contains(&num_len) && boundary_after {
                        let prefix_raw = &text[start..prefix_end];
                        let digits = &text[num_start..num_end];
                        // Require either uppercase prefix in text OR branch-like lowercase prefix
                        // followed by >= 2 digits (or uppercase prefix with >= 1 digit).
                        let is_upper = prefix_raw
                            .bytes()
                            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
                        let is_lower_branch = prefix_raw
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                            && (2..=5).contains(&prefix_len)
                            && num_len >= 2;
                        let prefix_upper = prefix_raw.to_ascii_uppercase();
                        let ignored = IGNORED_PREFIXES
                            .iter()
                            .any(|p| p.eq_ignore_ascii_case(&prefix_upper));
                        let nonzero_digits = digits.bytes().any(|b| b != b'0');
                        if (is_upper || is_lower_branch) && !ignored && nonzero_digits {
                            let key = format!("{prefix_upper}-{digits}");
                            if seen.insert(key.clone()) {
                                keys.push(key);
                            }
                        }
                        i = num_end;
                        continue;
                    }
                }
                continue;
            }
        }
        i += 1;
    }

    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_linear_keys_and_ignores_noise() {
        let keys = extract_linear_keys(
            "Fix ENG-123 and prd-456 with UTF-8 and SHA-256 on branch feat/eng-789-login",
        );
        assert_eq!(keys, vec!["ENG-123", "PRD-456", "ENG-789"]);
    }
}
