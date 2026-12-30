use crate::affected_tests::{CrateGraph, GateRules};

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
