use super::file_viewer::CsvTable;

const NUMERIC_SAMPLE_ROWS: usize = 200;

pub fn csv_delimiter_for_path(path: &str) -> Option<char> {
    let lower = path.trim().to_ascii_lowercase();
    if lower.ends_with(".csv") {
        Some(',')
    } else if lower.ends_with(".tsv") {
        Some('\t')
    } else {
        None
    }
}

pub fn parse_numeric_cell(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let stripped = trimmed
        .strip_prefix('$')
        .or_else(|| trimmed.strip_prefix('€'))
        .or_else(|| trimmed.strip_prefix('£'))
        .unwrap_or(trimmed);
    let stripped = stripped
        .strip_suffix('%')
        .or_else(|| stripped.strip_suffix("ms"))
        .or_else(|| stripped.strip_suffix("KB"))
        .or_else(|| stripped.strip_suffix("MB"))
        .or_else(|| stripped.strip_suffix("GB"))
        .or_else(|| stripped.strip_suffix("kb"))
        .or_else(|| stripped.strip_suffix("mb"))
        .or_else(|| stripped.strip_suffix("gb"))
        .or_else(|| stripped.strip_suffix('s'))
        .unwrap_or(stripped)
        .trim();
    if stripped.is_empty() {
        return None;
    }
    let normalized = if stripped.contains(',') {
        let valid_grouped = is_grouped_number(stripped);
        if !valid_grouped {
            return None;
        }
        stripped.replace(',', "")
    } else {
        stripped.to_string()
    };
    normalized.parse::<f64>().ok().filter(|n| n.is_finite())
}

fn is_grouped_number(text: &str) -> bool {
    let unsigned = text
        .strip_prefix('+')
        .or_else(|| text.strip_prefix('-'))
        .unwrap_or(text);
    let int_part = unsigned.split('.').next().unwrap_or(unsigned);
    let mut parts = int_part.split(',');
    let Some(first) = parts.next() else {
        return false;
    };
    if first.is_empty() || first.len() > 3 || !first.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let mut saw_group = false;
    for part in parts {
        saw_group = true;
        if part.len() != 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
    }
    saw_group
}

pub fn detect_numeric_columns(table: &CsvTable) -> Vec<bool> {
    (0..table.headers.len())
        .map(|column| {
            let mut non_empty = 0usize;
            let mut numeric = 0usize;
            for row in table.rows.iter().take(NUMERIC_SAMPLE_ROWS) {
                let value = row.get(column).map_or("", String::as_str).trim();
                if value.is_empty() || matches!(value, "-" | "—" | "N/A" | "n/a" | "null") {
                    continue;
                }
                non_empty += 1;
                if parse_numeric_cell(value).is_some() {
                    numeric += 1;
                }
            }
            non_empty > 0 && numeric * 5 >= non_empty * 4
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::integrations::file_viewer::{parse_csv_table, MAX_TABLE_ROWS};

    #[test]
    fn detects_csv_and_tsv_extensions_case_insensitively() {
        assert_eq!(csv_delimiter_for_path("data/bench.csv"), Some(','));
        assert_eq!(csv_delimiter_for_path("METRICS.TSV"), Some('\t'));
        assert_eq!(csv_delimiter_for_path("notes.md"), None);
        assert_eq!(csv_delimiter_for_path("csv_notes.txt"), None);
    }

    #[test]
    fn detects_numeric_columns_and_rejects_text_and_dates() {
        let raw = "name,requests,latency,delta,date,version\n\
                   api,1200,12.4ms,-8.2%,2026-12-26,1.2.3\n\
                   worker,\"2,450\",18.0ms,+4.1%,2026-12-27,1.2.4\n\
                   cache,—,1.2ms,-15.0%,2026-12-27,1.2.5\n";
        let table = parse_csv_table(raw, ',', MAX_TABLE_ROWS);
        let numeric = detect_numeric_columns(&table);
        assert_eq!(numeric, vec![false, true, true, true, false, false]);
    }

    #[test]
    fn parses_formatted_numbers() {
        assert_eq!(parse_numeric_cell("42"), Some(42.0));
        assert_eq!(parse_numeric_cell("-3.5%"), Some(-3.5));
        assert_eq!(parse_numeric_cell("$1,234.50"), Some(1234.5));
        assert_eq!(parse_numeric_cell("14.2ms"), Some(14.2));
        assert_eq!(parse_numeric_cell("2026-12-26"), None);
        assert_eq!(parse_numeric_cell("1,2,3"), None);
    }
}
