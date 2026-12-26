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

/// Whether a repo-relative diff path is one of the files a turn touched. Turn paths come from tool
/// calls and may be absolute or relative to a sub-directory, so suffix matches count. Bare
/// filenames fall back to basename; paths with directories never do, to avoid matching every
/// `index.ts`.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_identical_relative_paths_after_normalizing() {
        assert!(matches_turn_file("src/app.ts", &["./src/app.ts"]));
        assert!(matches_turn_file("src/app.ts", &["src\\app.ts"]));
    }

    #[test]
    fn matches_absolute_turn_paths_by_suffix() {
        assert!(matches_turn_file(
            "src/app.ts",
            &["/Users/me/repo/src/app.ts"]
        ));
    }

    #[test]
    fn does_not_match_a_different_file_sharing_a_suffix_fragment() {
        assert!(!matches_turn_file("src/app.ts", &["/repo/src/myapp.ts"]));
    }

    #[test]
    fn bare_filenames_fall_back_to_basename() {
        assert!(matches_turn_file("src/lib/app.ts", &["app.ts"]));
    }

    #[test]
    fn paths_with_directories_never_fall_back_to_basename() {
        assert!(!matches_turn_file("src/lib/index.ts", &["other/index.ts"]));
    }

    #[test]
    fn ignores_empty_entries() {
        assert!(!matches_turn_file("src/app.ts", &["", "  "]));
    }

    #[test]
    fn keeps_items_when_any_of_their_paths_match() {
        let files = [("a/old.ts", "a/new.ts"), ("b.ts", "b.ts")];
        let kept = filter_by_turn_files(&files, &["/repo/a/old.ts"], |f| vec![f.1, f.0]);
        assert_eq!(kept, [&files[0]]);
    }
}
