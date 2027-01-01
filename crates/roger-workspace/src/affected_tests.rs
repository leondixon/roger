use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const MERGE_GATE_PATH: &str = ".agents/roger/merge-gate.toml";

const SELECTOR: &str = "cargo";
const DEFAULT_TIMEOUT_MINUTES: u64 = 45;
const MAX_TIMEOUT_MINUTES: u64 = 240;
const WORKSPACE_WIDE_FILES: [&str; 4] = [
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain",
    "rust-toolchain.toml",
];
const WORKSPACE_WIDE_DIR: &str = ".cargo/";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DependentsPolicy {
    #[default]
    All,
    Direct,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AffectedCrates {
    pub test: Vec<String>,
    pub compile: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GateRules {
    #[serde(default = "default_timeout_minutes")]
    pub timeout_minutes: u64,
    #[serde(default)]
    pub dependents: DependentsPolicy,
    #[serde(default)]
    pub prepare: Vec<PrepareStep>,
    #[serde(default)]
    pub paths: Vec<PathRule>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrepareStep {
    pub run: String,
    pub when_crate: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathRule {
    #[serde(rename = "match")]
    pub matches: Vec<String>,
    pub crates: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleFile {
    selector: String,
    #[serde(default = "default_timeout_minutes")]
    timeout_minutes: u64,
    #[serde(default)]
    dependents: DependentsPolicy,
    #[serde(default)]
    prepare: Vec<PrepareStep>,
    #[serde(default)]
    paths: Vec<PathRule>,
}

fn default_timeout_minutes() -> u64 {
    DEFAULT_TIMEOUT_MINUTES
}

pub fn parse_rules(text: &str) -> Result<GateRules, String> {
    let file: RuleFile =
        toml::from_str(text).map_err(|error| format!("{MERGE_GATE_PATH}: {error}"))?;
    if file.selector != SELECTOR {
        return Err(format!(
            "{MERGE_GATE_PATH}: unknown selector \"{}\"; the only supported selector is \"{SELECTOR}\"",
            file.selector
        ));
    }
    if !(1..=MAX_TIMEOUT_MINUTES).contains(&file.timeout_minutes) {
        return Err(format!(
            "{MERGE_GATE_PATH}: timeout_minutes must be between 1 and {MAX_TIMEOUT_MINUTES}, not {}",
            file.timeout_minutes
        ));
    }
    Ok(GateRules {
        timeout_minutes: file.timeout_minutes,
        dependents: file.dependents,
        prepare: file.prepare,
        paths: file.paths,
    })
}

#[derive(Deserialize)]
struct Metadata {
    workspace_root: PathBuf,
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    manifest_path: PathBuf,
    dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
struct Dependency {
    name: String,
    path: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct CrateGraph {
    crates: BTreeMap<String, Member>,
}

#[derive(Debug, Clone, Default)]
struct Member {
    dir: Option<String>,
    dependents: BTreeSet<String>,
}

fn relative_dir(package: &Package, workspace_root: &Path) -> Option<String> {
    let dir = package
        .manifest_path
        .parent()?
        .strip_prefix(workspace_root)
        .ok()?;
    let parts: Vec<_> = dir.iter().map(|part| part.to_string_lossy()).collect();
    Some(parts.join("/"))
}

impl CrateGraph {
    /// why: takes the stdout of `cargo metadata --no-deps --format-version 1`.
    pub fn from_metadata(json: &str) -> Result<CrateGraph, String> {
        let metadata: Metadata = serde_json::from_str(json)
            .map_err(|error| format!("could not read the output of cargo metadata: {error}"))?;
        let by_dir: BTreeMap<&Path, &str> = metadata
            .packages
            .iter()
            .filter_map(|package| Some((package.manifest_path.parent()?, package.name.as_str())))
            .collect();
        let mut crates: BTreeMap<String, Member> = metadata
            .packages
            .iter()
            .map(|package| {
                let member = Member {
                    dir: relative_dir(package, &metadata.workspace_root),
                    dependents: BTreeSet::new(),
                };
                (package.name.clone(), member)
            })
            .collect();
        for package in &metadata.packages {
            for dependency in &package.dependencies {
                let target = match &dependency.path {
                    Some(path) => by_dir.get(path.as_path()).copied(),
                    None => Some(dependency.name.as_str()),
                };
                if let Some(member) = target.and_then(|name| crates.get_mut(name)) {
                    member.dependents.insert(package.name.clone());
                }
            }
        }
        Ok(CrateGraph { crates })
    }

    pub fn affected(
        &self,
        changed_files: &[String],
        rules: &GateRules,
    ) -> Result<Vec<String>, String> {
        let mut affected = BTreeSet::new();
        for file in changed_files {
            affected.extend(self.directly_affected(file, rules)?);
        }
        Ok(self.transitive_dependents(affected).into_iter().collect())
    }

    pub fn affected_split(
        &self,
        changed_files: &[String],
        rules: &GateRules,
    ) -> Result<AffectedCrates, String> {
        let mut direct_owners = BTreeSet::new();
        for file in changed_files {
            direct_owners.extend(self.directly_affected(file, rules)?);
        }
        match rules.dependents {
            DependentsPolicy::All => Ok(AffectedCrates {
                test: self
                    .transitive_dependents(direct_owners)
                    .into_iter()
                    .collect(),
                compile: Vec::new(),
            }),
            DependentsPolicy::Direct => {
                let mut test = direct_owners.clone();
                for name in &direct_owners {
                    if let Some(member) = self.crates.get(name) {
                        test.extend(member.dependents.iter().cloned());
                    }
                }
                let all = self.transitive_dependents(test.clone());
                let compile = all.difference(&test).cloned().collect();
                Ok(AffectedCrates {
                    test: test.into_iter().collect(),
                    compile,
                })
            }
        }
    }

    fn transitive_dependents(&self, mut affected: BTreeSet<String>) -> BTreeSet<String> {
        let mut pending: Vec<String> = affected.iter().cloned().collect();
        while let Some(name) = pending.pop() {
            for dependent in self
                .crates
                .get(&name)
                .into_iter()
                .flat_map(|m| &m.dependents)
            {
                if affected.insert(dependent.clone()) {
                    pending.push(dependent.clone());
                }
            }
        }
        affected
    }

    pub fn all(&self) -> Vec<String> {
        self.crates.keys().cloned().collect()
    }

    fn directly_affected(&self, file: &str, rules: &GateRules) -> Result<Vec<String>, String> {
        if WORKSPACE_WIDE_FILES.contains(&file) || file.starts_with(WORKSPACE_WIDE_DIR) {
            return Ok(self.all());
        }
        if let Some(owner) = self.owner_of(file) {
            return Ok(vec![owner]);
        }
        let rule = rules.paths.iter().find(|rule| {
            rule.matches
                .iter()
                .any(|pattern| glob_matches(pattern, file))
        });
        if let Some(rule) = rule {
            if let Some(unknown) = rule
                .crates
                .iter()
                .find(|name| !self.crates.contains_key(*name))
            {
                return Err(format!(
                    "{MERGE_GATE_PATH}: the [[paths]] rule for {file} names \"{unknown}\", which is not a crate in this workspace"
                ));
            }
            return Ok(rule.crates.clone());
        }
        let root = self
            .crates
            .iter()
            .find(|(_, member)| member.dir.as_deref() == Some(""));
        Ok(root.map_or_else(|| self.all(), |(name, _)| vec![name.clone()]))
    }

    fn owner_of(&self, file: &str) -> Option<String> {
        self.crates
            .iter()
            .filter_map(|(name, member)| {
                let dir = member.dir.as_deref().filter(|dir| !dir.is_empty())?;
                file.strip_prefix(dir)?
                    .starts_with('/')
                    .then_some((dir.len(), name))
            })
            .max_by_key(|(length, _)| *length)
            .map(|(_, name)| name.clone())
    }
}

fn glob_matches(pattern: &str, path: &str) -> bool {
    let pattern: Vec<&str> = pattern.split('/').collect();
    let path: Vec<&str> = path.split('/').collect();
    segments_match(&pattern, &path)
}

fn segments_match(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((&"**", [])) => !path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|skip| segments_match(rest, &path[skip..])),
        Some((segment, rest)) => path.split_first().is_some_and(|(name, path)| {
            segment_matches(segment, name) && segments_match(rest, path)
        }),
    }
}

fn segment_matches(pattern: &str, name: &str) -> bool {
    let mut pattern = pattern.chars();
    match pattern.next() {
        None => name.is_empty(),
        Some('*') => name
            .char_indices()
            .map(|(at, _)| at)
            .chain([name.len()])
            .any(|at| segment_matches(pattern.as_str(), &name[at..])),
        Some(expected) => {
            let mut name = name.chars();
            name.next()
                .is_some_and(|found| expected == '?' || found == expected)
                && segment_matches(pattern.as_str(), name.as_str())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn this_workspace() -> (CrateGraph, GateRules) {
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let output = std::process::Command::new(env!("CARGO"))
            .args([
                "metadata",
                "--no-deps",
                "--format-version",
                "1",
                "--offline",
            ])
            .current_dir(manifest_dir)
            .output()
            .expect("run cargo metadata");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let graph = CrateGraph::from_metadata(&String::from_utf8(output.stdout).expect("utf8"))
            .expect("graph");
        let text = std::fs::read_to_string(manifest_dir.join("../..").join(MERGE_GATE_PATH))
            .expect("read the committed rule file");
        (graph, parse_rules(&text).expect("committed rules parse"))
    }

    fn files(paths: &[&str]) -> Vec<String> {
        paths.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn committed_rules_select_crates_in_this_workspace() {
        let (graph, rules) = this_workspace();
        let affected = |paths: &[&str]| graph.affected(&files(paths), &rules).expect("affected");

        let known = graph.all();
        let named = rules.paths.iter().flat_map(|rule| &rule.crates);
        for name in named.chain(
            rules
                .prepare
                .iter()
                .filter_map(|step| step.when_crate.as_ref()),
        ) {
            assert!(known.contains(name), "{name} is not a crate");
        }

        let no_tests = affected(&[
            "docs/domains/runtime/domain.md",
            "README.md",
            ".github/workflows/ci.yml",
            "scripts/lint-comments.py",
        ]);
        assert_eq!(no_tests, Vec::<String>::new());
        assert_eq!(
            affected(&["crates/roger-views/src/lib.rs", "docs/domain.md"]),
            ["roger-app", "roger-backend", "roger-phone", "roger-test", "roger-views", "roger-web"]
        );
        assert!(affected(&["tokens/default.toml"]).contains(&"roger-tokens".to_string()));
        assert_eq!(affected(&["scripts/build-linux-backend.sh"]), ["roger-app"]);
        assert!(affected(&[MERGE_GATE_PATH]).contains(&"roger-workspace".to_string()));
        assert_eq!(affected(&["Cargo.lock"]), known);
        assert_eq!(affected(&["flake.nix"]), known);
        assert_eq!(affected(&["notes/plan.md"]), known);
    }

    #[test]
    fn a_root_crate_claims_unmatched_files_and_renamed_dependencies_propagate() {
        let metadata = serde_json::json!({
            "workspace_root": "/repo",
            "packages": [
                { "name": "site", "manifest_path": "/repo/Cargo.toml", "dependencies": [] },
                { "name": "base", "manifest_path": "/repo/libs/base/Cargo.toml", "dependencies": [] },
                {
                    "name": "tool",
                    "manifest_path": "/repo/libs/base/tool/Cargo.toml",
                    "dependencies": [{ "name": "alias", "path": "/repo/libs/base" }]
                },
            ]
        });
        let graph = CrateGraph::from_metadata(&metadata.to_string()).expect("graph");
        let rules = parse_rules(
            "selector = \"cargo\"\n[[paths]]\nmatch = [\"**/*.sn?p\"]\ncrates = [\"gone\"]\n",
        )
        .expect("rules");
        let affected = |path: &str| graph.affected(&files(&[path]), &rules);

        assert_eq!(
            affected("libs/base/src/lib.rs").expect("base"),
            ["base", "tool"]
        );
        assert_eq!(
            affected("libs/base/tool/src/lib.rs").expect("tool"),
            ["tool"]
        );
        assert_eq!(affected("src/main.rs").expect("root"), ["site"]);
        let error = affected("ui/home.snap").expect_err("unknown crate");
        assert!(
            error.contains("gone") && error.contains(MERGE_GATE_PATH),
            "{error}"
        );
    }

    #[test]
    fn a_bad_rule_file_says_what_is_wrong() {
        for (text, expected) in [
            ("", "selector"),
            ("selector = \"bazel\"", "bazel"),
            (
                "selector = \"cargo\"\ntimeout_minutes = 0",
                "timeout_minutes",
            ),
            (
                "selector = \"cargo\"\ntimeout_minutes = 241",
                "timeout_minutes",
            ),
            ("selector = \"cargo\"\nretries = 2", "retries"),
            ("selector = \"cargo\"\n[[paths]]\nmatch = [\"a\"]", "crates"),
        ] {
            let error = parse_rules(text).expect_err(text);
            assert!(
                error.contains(expected) && error.contains(MERGE_GATE_PATH),
                "{error}"
            );
        }
        let rules = parse_rules("selector = \"cargo\"").expect("minimal rules");
        assert_eq!(rules.timeout_minutes, DEFAULT_TIMEOUT_MINUTES);
        assert_eq!(rules.dependents, DependentsPolicy::All);
    }

    #[test]
    fn affected_split_respects_dependents_policy() {
        let metadata = serde_json::json!({
            "workspace_root": "/repo",
            "packages": [
                { "name": "base", "manifest_path": "/repo/crates/base/Cargo.toml", "dependencies": [] },
                {
                    "name": "mid",
                    "manifest_path": "/repo/crates/mid/Cargo.toml",
                    "dependencies": [{ "name": "base", "path": "/repo/crates/base" }]
                },
                {
                    "name": "top",
                    "manifest_path": "/repo/crates/top/Cargo.toml",
                    "dependencies": [{ "name": "mid", "path": "/repo/crates/mid" }]
                },
            ]
        });
        let graph = CrateGraph::from_metadata(&metadata.to_string()).expect("graph");
        let changed = files(&["crates/base/src/lib.rs"]);

        let all_rules = parse_rules("selector = \"cargo\"\ndependents = \"all\"\n").expect("all");
        assert_eq!(
            graph.affected_split(&changed, &all_rules).expect("split all"),
            AffectedCrates {
                test: files(&["base", "mid", "top"]),
                compile: Vec::new(),
            }
        );

        let direct_rules =
            parse_rules("selector = \"cargo\"\ndependents = \"direct\"\n").expect("direct");
        assert_eq!(
            graph
                .affected_split(&changed, &direct_rules)
                .expect("split direct"),
            AffectedCrates {
                test: files(&["base", "mid"]),
                compile: files(&["top"]),
            }
        );
    }
}
