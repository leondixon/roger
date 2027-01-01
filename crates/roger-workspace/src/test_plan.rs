use crate::affected_tests::{CrateGraph, GateRules};
use std::collections::BTreeSet;
use std::path::Path;

pub const METADATA_COMMAND: &str = "cargo metadata --no-deps --format-version 1";
pub const NEXTEST_VERSION_COMMAND: &str = "cargo nextest --version";
pub const NEXTEST_TESTS_FAILED: i32 = 100;
pub const NEXTEST_BUILD_FAILED: i32 = 101;
pub const SLOT_NOTICE: &str = "[roger] Waiting for a build slot";

pub fn parse_crates(stdout: &str) -> Result<CrateGraph, String> {
    // why: a login shell may print its own lines first.
    let json = stdout
        .lines()
        .find(|line| line.starts_with('{'))
        .ok_or("cargo metadata printed nothing")?;
    CrateGraph::from_metadata(json)
}

pub fn prepare_steps<'a>(rules: &'a GateRules, crates: &[String]) -> Vec<&'a str> {
    rules
        .prepare
        .iter()
        .filter(|step| {
            step.when_crate
                .as_ref()
                .is_none_or(|name| crates.contains(name))
        })
        .map(|step| step.run.as_str())
        .collect()
}

pub fn nextest_command(crates: &[String]) -> String {
    let packages: String = crates
        .iter()
        .map(|name| format!(" -p {}", sh_quote(name)))
        .collect();
    format!("cargo nextest run --retries 1 --no-tests=pass --no-fail-fast{packages}")
}

pub fn nextest_filtered_command(
    crates: &[String],
    test_names: &[String],
    config_path: &Path,
) -> String {
    let mut cmd = format!(
        "{} --tool-config-file {}",
        nextest_command(crates),
        sh_quote(&format!("roger:{}", config_path.display()))
    );
    if !test_names.is_empty() {
        let mut seen = BTreeSet::new();
        let clauses: Vec<String> = test_names
            .iter()
            .map(|entry| entry.rsplit_once(' ').map_or(entry.as_str(), |(_, name)| name))
            .filter(|name| seen.insert(*name))
            .map(|name| format!("test(={})", escape_filterset_literal(name)))
            .collect();
        let filterset = clauses.join(" | ");
        cmd.push_str(&format!(" -E {}", sh_quote(&filterset)));
    }
    cmd
}

pub fn build_check_command(crates: &[String]) -> String {
    let packages: String = crates
        .iter()
        .map(|name| format!(" -p {}", sh_quote(name)))
        .collect();
    format!("cargo test --no-run{packages}")
}

pub fn partition_failures(
    branch_failed: &[String],
    base_failed: &[String],
) -> (Vec<String>, Vec<String>) {
    let base: BTreeSet<&str> = base_failed.iter().map(String::as_str).collect();
    let mut regressions = Vec::new();
    let mut preexisting = Vec::new();
    for test in branch_failed {
        if base.contains(test.as_str()) {
            preexisting.push(test.clone());
        } else {
            regressions.push(test.clone());
        }
    }
    (regressions, preexisting)
}

fn escape_filterset_literal(name: &str) -> String {
    let mut escaped = String::with_capacity(name.len());
    for ch in name.chars() {
        if matches!(ch, '\\' | '(' | ')') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

pub fn junit_config(report: &str) -> String {
    let path = serde_json::Value::from(report);
    format!("[profile.default.junit]\npath = {path}\n")
}

pub fn is_waiting_for_slot(output: &str) -> bool {
    output
        .lines()
        .rfind(|line| !line.trim().is_empty())
        .is_some_and(|line| line.contains(SLOT_NOTICE))
}

pub fn sh_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

fn xml_attribute(tag: &str, name: &str) -> Option<String> {
    let (_, rest) = tag.split_once(&format!(" {name}=\""))?;
    let (value, _) = rest.split_once('"')?;
    Some(
        value
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&"),
    )
}

pub fn failed_tests(junit: &str) -> Vec<String> {
    junit
        .split("<testcase")
        .skip(1)
        .filter(|case| case.contains("<failure") || case.contains("<error"))
        .filter_map(|case| {
            let tag = case.split_once('>')?.0;
            let name = xml_attribute(tag, "name")?;
            Some(match xml_attribute(tag, "classname") {
                Some(suite) => format!("{suite} {name}"),
                None => name,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partition_failures_preserves_order_and_splits_regressions_from_preexisting() {
        let branch = vec![
            "crate::a test_one".to_string(),
            "crate::a test_two".to_string(),
            "crate::b test_three".to_string(),
            "crate::b test_four".to_string(),
        ];
        let base = vec![
            "crate::b test_four".to_string(),
            "crate::a test_two".to_string(),
            "crate::c unrelated".to_string(),
        ];
        let (regressions, preexisting) = partition_failures(&branch, &base);
        assert_eq!(
            regressions,
            vec!["crate::a test_one", "crate::b test_three"]
        );
        assert_eq!(
            preexisting,
            vec!["crate::a test_two", "crate::b test_four"]
        );
    }

    #[test]
    fn nextest_filtered_command_handles_empty_and_named_tests() {
        let crates = vec!["roger-workspace".to_string(), "roger-app".to_string()];
        let config = Path::new("/tmp/nextest.toml");

        let unfiltered = nextest_filtered_command(&crates, &[], config);
        assert_eq!(
            unfiltered,
            "cargo nextest run --retries 1 --no-tests=pass --no-fail-fast -p 'roger-workspace' -p 'roger-app' --tool-config-file 'roger:/tmp/nextest.toml'"
        );

        let filtered = nextest_filtered_command(
            &crates,
            &[
                "roger-workspace::affected_tests tests::alpha".to_string(),
                "beta".to_string(),
                "roger-workspace::other tests::alpha".to_string(),
            ],
            config,
        );
        assert_eq!(
            filtered,
            "cargo nextest run --retries 1 --no-tests=pass --no-fail-fast -p 'roger-workspace' -p 'roger-app' --tool-config-file 'roger:/tmp/nextest.toml' -E 'test(=tests::alpha) | test(=beta)'"
        );

        assert_eq!(
            build_check_command(&crates),
            "cargo test --no-run -p 'roger-workspace' -p 'roger-app'"
        );
    }
}
