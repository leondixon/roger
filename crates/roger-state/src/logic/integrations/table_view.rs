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
