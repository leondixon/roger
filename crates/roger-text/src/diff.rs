use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DiffLineKind {
    FileHeader,
    Hunk,
    Added,
    Removed,
    Context,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub text: String,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
}

pub fn parse_unified_diff(input: &str) -> Vec<DiffLine> {
    let lines: Vec<&str> = input
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let mut out = Vec::with_capacity(lines.len());
    let mut in_hunk = false;
    let mut old_cursor: Option<u32> = None;
    let mut new_cursor: Option<u32> = None;

    for (idx, &line) in lines.iter().enumerate() {
        if line.is_empty() && idx + 1 == lines.len() {
            break;
        }

        if is_explicit_file_header(line) {
            in_hunk = false;
            old_cursor = None;
            new_cursor = None;
            out.push(DiffLine {
                kind: DiffLineKind::FileHeader,
                text: line.to_string(),
                old_line: None,
                new_line: None,
            });
            continue;
        }

        let next_is_plus_header = lines
            .get(idx + 1)
            .is_some_and(|next| next.starts_with("+++ "));
        if (line.starts_with("--- ") && (!in_hunk || next_is_plus_header))
            || (line.starts_with("+++ ") && !in_hunk)
        {
            in_hunk = false;
            old_cursor = None;
            new_cursor = None;
            out.push(DiffLine {
                kind: DiffLineKind::FileHeader,
                text: line.to_string(),
                old_line: None,
                new_line: None,
            });
            continue;
        }

        if let Some((old_start, new_start)) = parse_hunk_header(line) {
            in_hunk = true;
            old_cursor = Some(old_start);
            new_cursor = Some(new_start);
            out.push(DiffLine {
                kind: DiffLineKind::Hunk,
                text: line.to_string(),
                old_line: None,
                new_line: None,
            });
            continue;
        }

        if line.starts_with('\\') {
            out.push(DiffLine {
                kind: DiffLineKind::Context,
                text: line.to_string(),
                old_line: None,
                new_line: None,
            });
            continue;
        }

        if line.starts_with('+') {
            let new_num = new_cursor;
            if let Some(n) = new_cursor.as_mut() {
                *n += 1;
            }
            out.push(DiffLine {
                kind: DiffLineKind::Added,
                text: line.to_string(),
                old_line: None,
                new_line: new_num,
            });
            continue;
        }

        if line.starts_with('-') {
            let old_num = old_cursor;
            if let Some(o) = old_cursor.as_mut() {
                *o += 1;
            }
            out.push(DiffLine {
                kind: DiffLineKind::Removed,
                text: line.to_string(),
                old_line: old_num,
                new_line: None,
            });
            continue;
        }

        let old_num = old_cursor;
        let new_num = new_cursor;
        if let Some(o) = old_cursor.as_mut() {
            *o += 1;
        }
        if let Some(n) = new_cursor.as_mut() {
            *n += 1;
        }
        out.push(DiffLine {
            kind: DiffLineKind::Context,
            text: line.to_string(),
            old_line: old_num,
            new_line: new_num,
        });
    }

    out
}

fn is_explicit_file_header(line: &str) -> bool {
    line.starts_with("diff --git ")
        || line.starts_with("index ")
        || line.starts_with("new file mode ")
        || line.starts_with("deleted file mode ")
        || line.starts_with("old mode ")
        || line.starts_with("new mode ")
        || line.starts_with("similarity index ")
        || line.starts_with("dissimilarity index ")
        || line.starts_with("rename from ")
        || line.starts_with("rename to ")
        || line.starts_with("copy from ")
        || line.starts_with("copy to ")
        || line.starts_with("Binary files ")
}

fn parse_hunk_header(line: &str) -> Option<(u32, u32)> {
    let rest = line.strip_prefix("@@ ")?;
    let end = rest.find(" @@")?;
    let ranges = &rest[..end];
    let mut parts = ranges.split_whitespace();
    let old_part = parts.next()?.strip_prefix('-')?;
    let new_part = parts.next()?.strip_prefix('+')?;
    let old_start = old_part.split(',').next()?.parse::<u32>().ok()?;
    let new_start = new_part.split(',').next()?.parse::<u32>().ok()?;
    Some((old_start, new_start))
}
