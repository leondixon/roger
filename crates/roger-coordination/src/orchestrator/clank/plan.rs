use super::{ClankSliceSpec, SplitRefusal};
use roger_protocol::RoutingSlot;
use std::collections::{HashMap, HashSet};

const MIN_SLICES: usize = 2;
const MAX_SLICES: usize = 12;

const LEAD_OWNED_NAMES: &[&str] = &[
    "Cargo.toml",
    "Cargo.lock",
    "package.json",
    "bun.lockb",
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "mod.rs",
    "lib.rs",
];

pub fn validate(
    specs: &[ClankSliceSpec],
    slot_of: &dyn Fn(&str) -> Result<RoutingSlot, String>,
) -> Result<(), SplitRefusal> {
    if specs.len() < MIN_SLICES {
        return Err(SplitRefusal::TooFewSlices);
    }
    if specs.len() > MAX_SLICES {
        return Err(SplitRefusal::TooManySlices { max: MAX_SLICES });
    }
    check_keys(specs)?;
    check_ownership(specs)?;
    check_dependencies(specs)?;
    check_slots(specs, slot_of)
}

fn check_keys(specs: &[ClankSliceSpec]) -> Result<(), SplitRefusal> {
    let mut seen = HashSet::new();
    for spec in specs {
        if !seen.insert(spec.key.as_str()) {
            return Err(SplitRefusal::DuplicateKey { key: spec.key.clone() });
        }
    }
    Ok(())
}

fn check_ownership(specs: &[ClankSliceSpec]) -> Result<(), SplitRefusal> {
    for spec in specs {
        if spec.owns.is_empty() {
            return Err(SplitRefusal::EmptyOwnership { slice: spec.key.clone() });
        }
    }
    for spec in specs {
        for pattern in &spec.owns {
            if is_lead_owned(pattern) {
                return Err(SplitRefusal::LeadOwnedFile {
                    slice: spec.key.clone(),
                    path: pattern.clone(),
                });
            }
        }
    }
    for (i, left) in specs.iter().enumerate() {
        for right in &specs[i + 1..] {
            for a in &left.owns {
                let a_dir = normalise(a);
                for b in &right.owns {
                    let b_dir = normalise(b);
                    if covers(&a_dir, &b_dir) || covers(&b_dir, &a_dir) {
                        let narrower = if a_dir.len() >= b_dir.len() { a } else { b };
                        return Err(SplitRefusal::OverlappingOwnership {
                            a: left.key.clone(),
                            b: right.key.clone(),
                            path: narrower.clone(),
                        });
                    }
                }
            }
        }
    }
    Ok(())
}

fn is_lead_owned(pattern: &str) -> bool {
    let dir = normalise(pattern);
    let trimmed = pattern.trim();
    let file_name = trimmed.rsplit('/').next().unwrap_or(trimmed);
    LEAD_OWNED_NAMES.contains(&file_name)
        || format!("/{dir}/").contains("/migrations/")
        || trimmed.ends_with("sandbox-client/client.js")
}

fn normalise(pattern: &str) -> String {
    let mut path = pattern.trim();
    while let Some(rest) = path.strip_prefix("./") {
        path = rest;
    }
    let path = path.trim_end_matches('/');
    let path = path
        .strip_suffix("/**")
        .or_else(|| path.strip_suffix("/*"))
        .unwrap_or(path);
    match path.find(['*', '?', '[']) {
        None => path.to_string(),
        Some(wildcard) => match path[..wildcard].rfind('/') {
            Some(slash) => path[..slash].to_string(),
            None => String::new(),
        },
    }
}

fn covers(prefix: &str, path: &str) -> bool {
    prefix.is_empty()
        || prefix == path
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn check_dependencies(specs: &[ClankSliceSpec]) -> Result<(), SplitRefusal> {
    let graph: HashMap<&str, &[String]> = specs
        .iter()
        .map(|spec| (spec.key.as_str(), spec.depends_on.as_slice()))
        .collect();
    for spec in specs {
        for dep in &spec.depends_on {
            if !graph.contains_key(dep.as_str()) {
                return Err(SplitRefusal::UnknownDependency {
                    slice: spec.key.clone(),
                    depends_on: dep.clone(),
                });
            }
        }
    }
    let mut done = HashSet::new();
    for spec in specs {
        let mut path = Vec::new();
        if let Some(keys) = find_cycle(spec.key.as_str(), &graph, &mut path, &mut done) {
            return Err(SplitRefusal::DependencyCycle { keys });
        }
    }
    let roots = specs.iter().filter(|spec| spec.depends_on.is_empty()).count();
    if roots < MIN_SLICES {
        return Err(SplitRefusal::NothingStartsInParallel);
    }
    Ok(())
}

fn find_cycle<'a>(
    key: &'a str,
    graph: &HashMap<&'a str, &'a [String]>,
    path: &mut Vec<&'a str>,
    done: &mut HashSet<&'a str>,
) -> Option<Vec<String>> {
    if let Some(start) = path.iter().position(|visited| *visited == key) {
        let mut keys: Vec<String> = path[start..].iter().map(|k| k.to_string()).collect();
        keys.push(key.to_string());
        return Some(keys);
    }
    if done.contains(key) {
        return None;
    }
    path.push(key);
    for dep in graph[key] {
        if let Some(keys) = find_cycle(dep.as_str(), graph, path, done) {
            return Some(keys);
        }
    }
    path.pop();
    done.insert(key);
    None
}

fn check_slots(
    specs: &[ClankSliceSpec],
    slot_of: &dyn Fn(&str) -> Result<RoutingSlot, String>,
) -> Result<(), SplitRefusal> {
    for spec in specs {
        let slot = slot_of(&spec.work_type).map_err(|_| SplitRefusal::UnknownWorkType {
            slice: spec.key.clone(),
            work_type: spec.work_type.clone(),
        })?;
        if !matches!(slot, RoutingSlot::Easy | RoutingSlot::Medium) {
            return Err(SplitRefusal::SlotTooHigh {
                slice: spec.key.clone(),
                work_type: spec.work_type.clone(),
                slot,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(key: &str, owns: &[&str], depends_on: &[&str]) -> ClankSliceSpec {
        ClankSliceSpec {
            key: key.into(),
            title: key.into(),
            prompt: String::new(),
            work_type: "code".into(),
            owns: owns.iter().map(|s| s.to_string()).collect(),
            depends_on: depends_on.iter().map(|s| s.to_string()).collect(),
            checks: Vec::new(),
        }
    }

    fn medium(_: &str) -> Result<RoutingSlot, String> {
        Ok(RoutingSlot::Medium)
    }

    #[test]
    fn sibling_prefixes_do_not_overlap() {
        let specs = [spec("a", &["crates/x/src/a/**"], &[]), spec("b", &["crates/x/src/ab.rs"], &[])];
        assert_eq!(validate(&specs, &medium), Ok(()));
    }

    #[test]
    fn directory_covering_file_overlaps() {
        let specs = [spec("a", &["crates/x/**"], &[]), spec("b", &["./crates/x/src/b.rs"], &[])];
        assert_eq!(
            validate(&specs, &medium),
            Err(SplitRefusal::OverlappingOwnership {
                a: "a".into(),
                b: "b".into(),
                path: "./crates/x/src/b.rs".into(),
            })
        );
    }

    #[test]
    fn mid_path_wildcard_is_treated_as_its_literal_directory() {
        let specs = [spec("a", &["crates/x/src/*_test.rs"], &[]), spec("b", &["crates/x/src/lib_util.rs"], &[])];
        assert!(matches!(
            validate(&specs, &medium),
            Err(SplitRefusal::OverlappingOwnership { .. })
        ));
    }

    #[test]
    fn lead_owned_files_are_refused_but_globs_are_fine() {
        let specs = [spec("a", &["crates/x/**"], &[]), spec("b", &["crates/y/Cargo.toml"], &[])];
        assert_eq!(
            validate(&specs, &medium),
            Err(SplitRefusal::LeadOwnedFile { slice: "b".into(), path: "crates/y/Cargo.toml".into() })
        );
    }

    #[test]
    fn cycle_reports_its_path() {
        let specs = [
            spec("a", &["a/"], &[]),
            spec("b", &["b/"], &["c"]),
            spec("c", &["c/"], &["d"]),
            spec("d", &["d/"], &["b"]),
        ];
        assert_eq!(
            validate(&specs, &medium),
            Err(SplitRefusal::DependencyCycle { keys: vec!["b".into(), "c".into(), "d".into(), "b".into()] })
        );
    }

    #[test]
    fn self_dependency_is_a_cycle() {
        let specs = [spec("a", &["a/"], &["a"]), spec("b", &["b/"], &[])];
        assert_eq!(
            validate(&specs, &medium),
            Err(SplitRefusal::DependencyCycle { keys: vec!["a".into(), "a".into()] })
        );
    }

    #[test]
    fn needs_two_parallel_starts() {
        let specs = [spec("a", &["a/"], &[]), spec("b", &["b/"], &["a"])];
        assert_eq!(validate(&specs, &medium), Err(SplitRefusal::NothingStartsInParallel));
    }

    #[test]
    fn slot_above_medium_is_refused() {
        let specs = [spec("a", &["a/"], &[]), spec("b", &["b/"], &[])];
        let hard = |_: &str| Ok(RoutingSlot::Hard);
        assert!(matches!(validate(&specs, &hard), Err(SplitRefusal::SlotTooHigh { .. })));
    }
}
