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

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GateRules {
    #[serde(default = "default_timeout_minutes")]
    pub timeout_minutes: u64,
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
    #[serde(default)]
    rename: Option<String>,
    path: Option<PathBuf>,
    #[serde(default)]
    kind: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CrateGraph {
    crates: BTreeMap<String, Member>,
}

#[derive(Debug, Clone, Default)]
struct Member {
    dir: Option<String>,
    normal_dependents: BTreeSet<String>,
    dev_dependents: BTreeSet<String>,
    dep_names: BTreeSet<String>,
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
                let mut dep_names = BTreeSet::new();
                for dependency in &package.dependencies {
                    dep_names.insert(dependency.name.clone());
                    if let Some(rename) = &dependency.rename {
                        dep_names.insert(rename.clone());
                    }
                }
                let member = Member {
                    dir: relative_dir(package, &metadata.workspace_root),
                    normal_dependents: BTreeSet::new(),
                    dev_dependents: BTreeSet::new(),
                    dep_names,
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
                    if dependency.kind.as_deref() == Some("dev") {
                        member.dev_dependents.insert(package.name.clone());
                    } else {
                        member.normal_dependents.insert(package.name.clone());
                    }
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
        self.affected_with_root_manifest(changed_files, rules, None, None)
    }

    pub fn affected_with_root_manifest(
        &self,
        changed_files: &[String],
        rules: &GateRules,
        old_root_toml: Option<&str>,
        new_root_toml: Option<&str>,
    ) -> Result<Vec<String>, String> {
        let mut propagating = BTreeSet::new();
        let mut direct_only = BTreeSet::new();
        for file in changed_files {
            if file == "Cargo.toml" {
                if let (Some(old), Some(new)) = (old_root_toml, new_root_toml) {
                    propagating.extend(self.affected_by_root_manifest(old, new));
                    continue;
                }
            }
            match self.directly_affected(file, rules)? {
                DirectImpact::Propagate(names) => propagating.extend(names),
                DirectImpact::DirectOnly(name) => {
                    direct_only.insert(name);
                }
            }
        }
        let mut normal_affected = propagating;
        let mut pending: Vec<String> = normal_affected.iter().cloned().collect();
        while let Some(name) = pending.pop() {
            for dependent in self
                .crates
                .get(&name)
                .into_iter()
                .flat_map(|m| &m.normal_dependents)
            {
                if normal_affected.insert(dependent.clone()) {
                    pending.push(dependent.clone());
                }
            }
        }
        let mut affected = direct_only;
        for name in &normal_affected {
            affected.insert(name.clone());
            if let Some(member) = self.crates.get(name) {
                affected.extend(member.dev_dependents.iter().cloned());
            }
        }
        Ok(affected.into_iter().collect())
    }

    pub fn all(&self) -> Vec<String> {
        self.crates.keys().cloned().collect()
    }

    fn affected_by_root_manifest(&self, old_toml: &str, new_toml: &str) -> Vec<String> {
        let (Ok(toml::Value::Table(old_table)), Ok(toml::Value::Table(new_table))) =
            (old_toml.parse::<toml::Value>(), new_toml.parse::<toml::Value>())
        else {
            return self.all();
        };
        let top_diff = differing_keys(&old_table, &new_table);
        if top_diff.is_empty() {
            return Vec::new();
        }
        if !top_diff.iter().all(|k| *k == "profile" || *k == "workspace") {
            return self.all();
        }
        if !top_diff.contains(&"workspace") {
            return Vec::new();
        }
        let (Some(toml::Value::Table(old_ws)), Some(toml::Value::Table(new_ws))) =
            (old_table.get("workspace"), new_table.get("workspace"))
        else {
            return self.all();
        };
        let ws_diff = differing_keys(old_ws, new_ws);
        if ws_diff.iter().all(|k| *k == "lints") {
            return Vec::new();
        }
        if !ws_diff.iter().all(|k| *k == "lints" || *k == "dependencies") {
            return self.all();
        }
        let empty = toml::map::Map::new();
        let old_deps = match old_ws.get("dependencies") {
            None => &empty,
            Some(toml::Value::Table(table)) => table,
            Some(_) => return self.all(),
        };
        let new_deps = match new_ws.get("dependencies") {
            None => &empty,
            Some(toml::Value::Table(table)) => table,
            Some(_) => return self.all(),
        };
        let changed_deps = differing_keys(old_deps, new_deps);
        self.crates
            .iter()
            .filter(|(_, member)| changed_deps.iter().any(|dep| member.dep_names.contains(*dep)))
            .map(|(name, _)| name.clone())
            .collect()
    }

    fn directly_affected(&self, file: &str, rules: &GateRules) -> Result<DirectImpact, String> {
        if WORKSPACE_WIDE_FILES.contains(&file) || file.starts_with(WORKSPACE_WIDE_DIR) {
            return Ok(DirectImpact::Propagate(self.all()));
        }
        if let Some((owner, rel)) = self.owner_of(file) {
            if is_direct_only(rel) {
                return Ok(DirectImpact::DirectOnly(owner));
            }
            return Ok(DirectImpact::Propagate(vec![owner]));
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
            return Ok(DirectImpact::Propagate(rule.crates.clone()));
        }
        let root = self
            .crates
            .iter()
            .find(|(_, member)| member.dir.as_deref() == Some(""));
        Ok(DirectImpact::Propagate(
            root.map_or_else(|| self.all(), |(name, _)| vec![name.clone()]),
        ))
    }

    fn owner_of<'a>(&self, file: &'a str) -> Option<(String, &'a str)> {
        self.crates
            .iter()
            .filter_map(|(name, member)| {
                let dir = member.dir.as_deref().filter(|dir| !dir.is_empty())?;
                let rel = file.strip_prefix(dir)?.strip_prefix('/')?;
                Some((dir.len(), name, rel))
            })
            .max_by_key(|(length, _, _)| *length)
            .map(|(_, name, rel)| (name.clone(), rel))
    }
}

enum DirectImpact {
    Propagate(Vec<String>),
    DirectOnly(String),
}

fn is_direct_only(rel: &str) -> bool {
    rel.starts_with("tests/")
        || rel.starts_with("benches/")
        || rel.starts_with("examples/")
        || rel.ends_with(".md")
}

fn differing_keys<'a>(
    old: &'a toml::map::Map<String, toml::Value>,
    new: &'a toml::map::Map<String, toml::Value>,
) -> Vec<&'a str> {
    let keys: BTreeSet<&str> = old
        .keys()
        .chain(new.keys())
        .map(String::as_str)
        .collect();
    keys.into_iter()
        .filter(|key| old.get(*key) != new.get(*key))
        .collect()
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
    }

    #[test]
    fn root_manifest_diff_narrows_lints_and_dependencies_and_falls_back_for_members() {
        let metadata = serde_json::json!({
            "workspace_root": "/repo",
            "packages": [
                {
                    "name": "core",
                    "manifest_path": "/repo/crates/core/Cargo.toml",
                    "dependencies": [{ "name": "serde", "path": null, "kind": null }]
                },
                {
                    "name": "app",
                    "manifest_path": "/repo/crates/app/Cargo.toml",
                    "dependencies": [{ "name": "core", "path": "/repo/crates/core", "kind": null }]
                },
                {
                    "name": "other",
                    "manifest_path": "/repo/crates/other/Cargo.toml",
                    "dependencies": [{ "name": "tokio", "path": null, "kind": null }]
                }
            ]
        });
        let graph = CrateGraph::from_metadata(&metadata.to_string()).expect("graph");
        let rules = parse_rules("selector = \"cargo\"").expect("rules");
        let base_toml = r#"
[workspace]
members = ["crates/core", "crates/app", "crates/other"]

[workspace.dependencies]
serde = "1.0"
tokio = "1.40"

[workspace.lints.clippy]
all = "warn"
"#;
        let lint_only_toml = r#"
[workspace]
members = ["crates/core", "crates/app", "crates/other"]

[workspace.dependencies]
serde = "1.0"
tokio = "1.40"

[workspace.lints.clippy]
all = "deny"
"#;
        assert_eq!(
            graph
                .affected_with_root_manifest(
                    &files(&["Cargo.toml"]),
                    &rules,
                    Some(base_toml),
                    Some(lint_only_toml),
                )
                .expect("lint only"),
            Vec::<String>::new()
        );

        let dep_changed_toml = r#"
[workspace]
members = ["crates/core", "crates/app", "crates/other"]

[workspace.dependencies]
serde = "1.0.219"
tokio = "1.40"

[workspace.lints.clippy]
all = "warn"
"#;
        assert_eq!(
            graph
                .affected_with_root_manifest(
                    &files(&["Cargo.toml"]),
                    &rules,
                    Some(base_toml),
                    Some(dep_changed_toml),
                )
                .expect("dep changed"),
            ["app", "core"]
        );

        let unused_dep_toml = r#"
[workspace]
members = ["crates/core", "crates/app", "crates/other"]

[workspace.dependencies]
serde = "1.0"
tokio = "1.40"
unused = "0.1"

[workspace.lints.clippy]
all = "warn"
"#;
        assert_eq!(
            graph
                .affected_with_root_manifest(
                    &files(&["Cargo.toml"]),
                    &rules,
                    Some(base_toml),
                    Some(unused_dep_toml),
                )
                .expect("unused dep"),
            Vec::<String>::new()
        );

        let members_changed_toml = r#"
[workspace]
members = ["crates/core", "crates/app", "crates/other", "crates/extra"]

[workspace.dependencies]
serde = "1.0"
tokio = "1.40"

[workspace.lints.clippy]
all = "warn"
"#;
        assert_eq!(
            graph
                .affected_with_root_manifest(
                    &files(&["Cargo.toml"]),
                    &rules,
                    Some(base_toml),
                    Some(members_changed_toml),
                )
                .expect("members changed"),
            ["app", "core", "other"]
        );
    }

    #[test]
    fn test_only_files_stay_local_and_dev_dependencies_are_not_transitive() {
        let metadata = serde_json::json!({
            "workspace_root": "/repo",
            "packages": [
                {
                    "name": "a",
                    "manifest_path": "/repo/crates/a/Cargo.toml",
                    "dependencies": []
                },
                {
                    "name": "b",
                    "manifest_path": "/repo/crates/b/Cargo.toml",
                    "dependencies": [
                        { "name": "a", "path": "/repo/crates/a", "kind": "dev" }
                    ]
                },
                {
                    "name": "c",
                    "manifest_path": "/repo/crates/c/Cargo.toml",
                    "dependencies": [
                        { "name": "b", "path": "/repo/crates/b", "kind": null }
                    ]
                },
                {
                    "name": "d",
                    "manifest_path": "/repo/crates/d/Cargo.toml",
                    "dependencies": [
                        { "name": "a", "path": "/repo/crates/a", "kind": null }
                    ]
                }
            ]
        });
        let graph = CrateGraph::from_metadata(&metadata.to_string()).expect("graph");
        let rules = parse_rules("selector = \"cargo\"").expect("rules");

        assert_eq!(
            graph
                .affected(&files(&["crates/a/tests/integration.rs"]), &rules)
                .expect("test file"),
            ["a"]
        );
        assert_eq!(
            graph
                .affected(&files(&["crates/a/benches/perf.rs"]), &rules)
                .expect("bench file"),
            ["a"]
        );
        assert_eq!(
            graph
                .affected(&files(&["crates/a/examples/demo.rs"]), &rules)
                .expect("example file"),
            ["a"]
        );
        assert_eq!(
            graph
                .affected(&files(&["crates/a/README.md"]), &rules)
                .expect("readme file"),
            ["a"]
        );
        assert_eq!(
            graph
                .affected(&files(&["crates/a/src/lib.rs"]), &rules)
                .expect("lib file"),
            ["a", "b", "d"]
        );
    }
}
