use super::text::{basename, normalize_posix};

fn matches_normalized(target: &str, turn: &str) -> bool {
    if target.is_empty() || turn.is_empty() {
        return false;
    }
    let ends_with_path = |path: &str, tail: &str| {
        path.strip_suffix(tail)
            .is_some_and(|head| head.ends_with('/'))
    };
    turn == target
        || ends_with_path(turn, target)
        || ends_with_path(target, turn)
        || (!turn.contains('/') && basename(target) == turn)
}

/// why: turn paths may be absolute or relative; only bare names match by basename, not `index.ts`.
pub fn matches_turn_file<S: AsRef<str>>(diff_path: &str, turn_files: &[S]) -> bool {
    let target = normalize_posix(diff_path);
    turn_files
        .iter()
        .any(|raw| matches_normalized(&target, &normalize_posix(raw.as_ref())))
}

pub fn filter_by_turn_files<'a, T, S: AsRef<str>>(
    items: &'a [T],
    turn_files: &[S],
    paths_of: impl Fn(&T) -> Vec<&str>,
) -> Vec<&'a T> {
    let turns: Vec<String> = turn_files
        .iter()
        .map(|raw| normalize_posix(raw.as_ref()))
        .collect();
    items
        .iter()
        .filter(|item| {
            paths_of(item).into_iter().any(|path| {
                let target = normalize_posix(path);
                turns.iter().any(|turn| matches_normalized(&target, turn))
            })
        })
        .collect()
}
