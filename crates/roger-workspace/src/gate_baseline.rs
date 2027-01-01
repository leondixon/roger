use crate::git_diff::run_git;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

const BASELINE_DIR: &str = "roger/gate/baseline";
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Baseline {
    pub base_sha: String,
    pub failing: BTreeSet<String>,
    pub passing: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derived_from: Option<String>,
    pub checked_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Classification {
    pub regressions: Vec<String>,
    pub pre_existing: Vec<String>,
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

impl Baseline {
    pub fn empty(base_sha: &str) -> Self {
        Self {
            base_sha: base_sha.to_string(),
            failing: BTreeSet::new(),
            passing: BTreeSet::new(),
            derived_from: None,
            checked_at: now_rfc3339(),
        }
    }

    pub fn unknown_tests(&self, failed: &[String]) -> Vec<String> {
        let mut seen = BTreeSet::new();
        let mut unknown = Vec::new();
        for test in failed {
            if !self.failing.contains(test)
                && !self.passing.contains(test)
                && seen.insert(test.as_str())
            {
                unknown.push(test.clone());
            }
        }
        unknown
    }

    pub fn fold_results(&mut self, checked: &[String], still_failing: &[String]) {
        let still_failing_set: BTreeSet<&str> = still_failing.iter().map(String::as_str).collect();
        for test in checked {
            if still_failing_set.contains(test.as_str()) {
                self.failing.insert(test.clone());
                self.passing.remove(test);
            } else {
                self.passing.insert(test.clone());
                self.failing.remove(test);
            }
        }
        self.checked_at = now_rfc3339();
    }

    pub fn classify(&self, failed: &[String]) -> Classification {
        let mut classification = Classification::default();
        for test in failed {
            if self.failing.contains(test) {
                classification.pre_existing.push(test.clone());
            } else {
                classification.regressions.push(test.clone());
            }
        }
        classification
    }
}

pub fn test_crate_name(test_name: &str) -> Option<&str> {
    test_name
        .split_whitespace()
        .next()?
        .split("::")
        .next()
        .filter(|name| !name.is_empty())
}

pub fn carry_forward(
    prev: &Baseline,
    new_base_sha: &str,
    touched_crates: &BTreeSet<String>,
) -> Option<Baseline> {
    if prev.failing.is_empty() {
        return None;
    }
    let failing_touched = prev.failing.iter().any(|test| {
        test_crate_name(test).is_none_or(|crate_name| touched_crates.contains(crate_name))
    });
    if failing_touched {
        return None;
    }
    let passing = prev
        .passing
        .iter()
        .filter(|test| {
            !test_crate_name(test).is_some_and(|crate_name| touched_crates.contains(crate_name))
        })
        .cloned()
        .collect();
    Some(Baseline {
        base_sha: new_base_sha.to_string(),
        failing: prev.failing.clone(),
        passing,
        derived_from: Some(prev.base_sha.clone()),
        checked_at: now_rfc3339(),
    })
}

async fn baseline_dir(repo: &Path) -> Result<PathBuf, String> {
    let common = run_git(
        repo,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await?;
    Ok(PathBuf::from(common.trim()).join(BASELINE_DIR))
}

pub async fn read(repo: &Path, base_sha: &str) -> Option<Baseline> {
    let dir = baseline_dir(repo).await.ok()?;
    let text = std::fs::read_to_string(dir.join(format!("{base_sha}.json"))).ok()?;
    match serde_json::from_str::<Baseline>(&text) {
        Ok(baseline) => (baseline.base_sha == base_sha).then_some(baseline),
        Err(e) => {
            eprintln!("[gate] ignoring the unreadable baseline of {base_sha}: {e}");
            None
        }
    }
}

pub async fn read_or_carry_forward(
    repo: &Path,
    base_sha: &str,
    prev_base_sha: Option<&str>,
    touched_crates: &BTreeSet<String>,
) -> Baseline {
    if let Some(existing) = read(repo, base_sha).await {
        return existing;
    }
    if let Some(prev_sha) = prev_base_sha {
        if let Some(prev) = read(repo, prev_sha).await {
            if let Some(carried) = carry_forward(&prev, base_sha, touched_crates) {
                return carried;
            }
        }
    }
    Baseline::empty(base_sha)
}

pub async fn write(repo: &Path, baseline: &Baseline) -> Result<(), String> {
    let dir = baseline_dir(repo).await?;
    let json = serde_json::to_string_pretty(baseline).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{}.json", baseline.base_sha));
    let temp = dir.join(format!(
        "{}.{}.{}.tmp",
        baseline.base_sha,
        std::process::id(),
        Uuid::new_v4()
    ));
    std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(&temp, json))
        .and_then(|()| std::fs::rename(&temp, &path))
        .map_err(|e| format!("could not write {}: {e}", path.display()))?;
    remove_old(&dir);
    Ok(())
}

fn remove_old(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let is_old = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > MAX_AGE));
        if is_old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(ToString::to_string).collect()
    }

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn unknown_fold_and_classify() {
        let mut baseline = Baseline::empty("abc123");
        let failed = strings(&[
            "crate-a::unit test_one",
            "crate-b test_two",
            "crate-a::unit test_one",
        ]);
        assert_eq!(
            baseline.unknown_tests(&failed),
            strings(&["crate-a::unit test_one", "crate-b test_two"])
        );

        baseline.fold_results(
            &strings(&["crate-a::unit test_one", "crate-b test_two"]),
            &strings(&["crate-a::unit test_one"]),
        );
        assert!(baseline.failing.contains("crate-a::unit test_one"));
        assert!(baseline.passing.contains("crate-b test_two"));
        assert!(baseline.unknown_tests(&failed).is_empty());

        let classification = baseline.classify(&strings(&[
            "crate-a::unit test_one",
            "crate-b test_two",
            "crate-c test_three",
        ]));
        assert_eq!(
            classification,
            Classification {
                regressions: strings(&["crate-b test_two", "crate-c test_three"]),
                pre_existing: strings(&["crate-a::unit test_one"]),
            }
        );

        baseline.fold_results(&strings(&["crate-a::unit test_one"]), &[]);
        assert!(!baseline.failing.contains("crate-a::unit test_one"));
        assert!(baseline.passing.contains("crate-a::unit test_one"));
    }

    #[test]
    fn carry_forward_keeps_unrelated_and_drops_touched() {
        let mut prev = Baseline::empty("base1");
        prev.failing = set(&["crate-a::bin test_broken"]);
        prev.passing = set(&["crate-b test_ok", "crate-c::it test_also_ok"]);

        let carried = carry_forward(&prev, "base2", &set(&["crate-b"])).expect("carried");
        assert_eq!(carried.base_sha, "base2");
        assert_eq!(carried.derived_from.as_deref(), Some("base1"));
        assert_eq!(carried.failing, set(&["crate-a::bin test_broken"]));
        assert_eq!(carried.passing, set(&["crate-c::it test_also_ok"]));

        assert!(carry_forward(&prev, "base2", &set(&["crate-a"])).is_none());
        assert!(carry_forward(&Baseline::empty("base1"), "base2", &set(&["crate-b"])).is_none());
    }

    #[tokio::test]
    async fn write_and_read_round_trip() {
        let dir = std::env::temp_dir().join(format!("roger-baseline-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        run_git(&dir, &["init"]).await.expect("git init");

        let mut baseline = Baseline::empty("sha111");
        baseline.failing = set(&["crate-a::unit test_broken"]);
        baseline.passing = set(&["crate-b test_ok"]);
        write(&dir, &baseline).await.expect("write baseline");

        let loaded = read(&dir, "sha111").await.expect("read baseline");
        assert_eq!(loaded, baseline);
        assert!(read(&dir, "missing").await.is_none());

        let carried = read_or_carry_forward(&dir, "sha222", Some("sha111"), &set(&["crate-b"]))
            .await;
        assert_eq!(carried.base_sha, "sha222");
        assert_eq!(carried.derived_from.as_deref(), Some("sha111"));
        assert_eq!(carried.failing, set(&["crate-a::unit test_broken"]));
        assert!(carried.passing.is_empty());

        let dropped = read_or_carry_forward(&dir, "sha333", Some("sha111"), &set(&["crate-a"]))
            .await;
        assert_eq!(dropped.base_sha, "sha333");
        assert!(dropped.derived_from.is_none());
        assert!(dropped.failing.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
