use crate::db::Database;
use crate::workspace::repo_index::{ProjectRepoIndex, RepoDomainNode};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DomainContextDetail {
    Full,
    Compact,
}

pub const DISPATCHER_DOMAIN_GUIDANCE: &str =
    "- **Domain-first answers & teaching:** In direct answers and Reply Cards, communicate at the level of **domain boundaries, subdomains, data contracts, and capabilities** (using the repository's indexed domain names when present) instead of file-by-file or line-by-line narration. Lead with the direct answer/capability, name the owning domain(s) and any relevant data contract (schema, event, API, or persisted state), and end with a compact 1–2 line **Why / Mental model** takeaway. Expand deeply only when the user asks why or how.";

pub const DISPATCHER_DELEGATION_DOMAIN_GUIDANCE: &str =
    "- **Domain-first delegation:** When delegating plans or implementation to workers, frame the goal around domains, boundaries, data contracts, and user-visible capabilities, and remind workers to close with a domain-first `task_complete` summary (Capabilities Added, Data Contracts when changed, and a compact 1–2 line `> [!TIP]` Why / Mental model note — attach structured `test_results` artifacts for verification pills instead of writing a Verification bullet list or file-by-file edit lists).";

pub const WORKER_PLAN_SPEC_DOMAIN_GUIDANCE: &str =
    "Structure Plan `spec` artifacts to teach and align at the level of domain boundaries, subdomains, data contracts, and capabilities rather than file-by-file edit lists: inside `## Overview`, state user-visible capabilities and a compact 1–2 line **Why / Mental model** note (skip any separate Domains & Subdomains bullet list); inside `## Design`, define **Domain Boundaries**, **Data Contracts** (tables, payloads, events, APIs, state transitions), and behavioral flow with crisp fenced code blocks (`sql`, `ts`, `rust`, `json`, `text`, etc.) instead of dense prose or bullets packed with inline code pills; inside `## Implementation`, group work slices by domain/boundary with owned paths kept compactly in the slice plan.";

pub const WORKER_COMPLETE_SUMMARY_DOMAIN_GUIDANCE: &str =
    "Mark finished work complete with a scannable, domain-first `summary` for the Review Card (omit empty sections, skip file-by-file edit lists, redundant `Domains & Subdomains` lists already shown by the domain pills, verbose `Verification` bullet lists already shown by the test/check pills, and low-level code minutiae already shown in Diff/Logs): include `### Capabilities Added` (user-visible outcomes), `### Data Contracts` (only when schemas, APIs, events, or persisted state changed — short fenced snippets <=10 lines or compact inline shapes are welcome), and a compact 1–2 line `> [!TIP]` **Why / Mental model** takeaway; attach structured `test_results` artifacts for test suites and verification checks so Roger renders compact test/check pills (mention verification in `summary` only for failures, skips, or manual caveats not captured by the pills).";

pub const SIDE_CHAT_DOMAIN_GUIDANCE: &str =
    "- Communicate and teach at the level of **domain boundaries, subdomains, data contracts, and capabilities** (referencing the repo's indexed domain map when present) rather than reciting file-by-file edits. Keep answers crisp, explain trade-offs via domain ownership and invariants, and include a compact 1–2 line **Why / Mental model** takeaway when clarifying an architectural choice.";

pub const ACTIVITY_SUMMARY_DOMAIN_GUIDANCE: &str =
    "Describe each step by the domain, subdomain, data contract, or user-visible capability being investigated, designed, or built rather than generic verbs or file-path lists.";

pub const MCP_TEST_RESULTS_HELP: &str = "Use `test_results` after running test suites or verification checks (lints, typechecks, tests) so the Review Card renders compact test/check pills instead of a prose Verification list. Its content (or the file at `path`) is the runner's own JUnit XML or `cargo test` output, or JSON `{\"command\", \"duration_ms\", \"cases\": [{\"name\", \"suite\", \"status\": \"passed|failed|skipped\", \"duration_ms\", \"file\", \"line\", \"message\", \"output\"}]}`. Report only checks and tests you ran in this task, including any that failed or were skipped.";

pub const MCP_SPEC_FORMAT_HELP: &str =
    "For `spec`/plan content, structure around domain boundaries, subdomains, data contracts, and capabilities (using indexed repo domain names when present), with a compact 1–2 line Why / Mental model note in Overview. Visualize proposed data contracts and additions (schemas, payloads, events, signatures, UI layouts, formats, and examples) with crisp fenced code blocks instead of dense prose packed with inline code pills.";

pub const MCP_TASK_COMPLETE_SUMMARY_HELP: &str =
    "Domain-first outcome note shown on the Review Card: concise sections for Capabilities Added, Data Contracts (only when schemas/APIs/events changed; short fenced snippets <=10 lines allowed), and a compact 1–2 line `> [!TIP]` Why / Mental model takeaway. Omit empty sections, skip redundant Domains & Subdomains lists (already shown as pills), skip verbose Verification bullet lists (pass structured `test_results` artifacts for the test/check pills instead; mention verification in prose only for failures, skips, or manual caveats), and skip file-by-file edit lists already shown in Diff and Logs. Link the words that mention an attached artifact as `[the events board](artifact:<ref>)`.";

fn compact_text(raw: &str, max_chars: usize) -> String {
    let single = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if single.chars().count() <= max_chars {
        return single;
    }
    let cut: String = single.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

pub fn format_project_domain_context(
    db: &Database,
    project_id: Option<&str>,
    detail: DomainContextDetail,
) -> Option<String> {
    let pid = project_id.map(str::trim).filter(|s| !s.is_empty())?;
    let index = db.get_repo_index(pid).ok().flatten()?;
    if index.domains.is_empty() && index.apps.is_empty() {
        return None;
    }
    Some(format_repo_domain_context(&index, detail))
}

pub fn format_repo_domain_context(
    index: &ProjectRepoIndex,
    detail: DomainContextDetail,
) -> String {
    let (max_domains, max_submodules, max_contracts, max_edges, summary_chars) = match detail {
        DomainContextDetail::Full => (15, 6, 5, 12, 130),
        DomainContextDetail::Compact => (10, 4, 3, 8, 96),
    };

    let mut lines = vec![format!("### Repository Domain Map: {}", index.repo_name)];
    if !index.architecture_summary.trim().is_empty() {
        lines.push(format!(
            "Summary: {}",
            compact_text(&index.architecture_summary, 200)
        ));
    }

    let app_labels: HashMap<&str, &str> = index
        .apps
        .iter()
        .map(|a| (a.id.as_str(), a.label.as_str()))
        .collect();

    if index.is_monorepo && !index.apps.is_empty() {
        lines.push(String::new());
        lines.push("Apps:".to_string());
        for app in index.apps.iter().take(8) {
            let sum = if app.summary.trim().is_empty() {
                String::new()
            } else {
                format!(" — {}", compact_text(&app.summary, summary_chars))
            };
            lines.push(format!("- **{}** [{}]{}", app.label, app.kind, sum));
        }
    }

    if !index.domains.is_empty() {
        let mut sorted: Vec<&RepoDomainNode> = index.domains.iter().collect();
        sorted.sort_by(|a, b| {
            b.total_commits_30d
                .cmp(&a.total_commits_30d)
                .then_with(|| b.file_count.cmp(&a.file_count))
                .then_with(|| a.label.cmp(&b.label))
        });

        lines.push(String::new());
        lines.push("Domains & Subdomains:".to_string());
        for dom in sorted.iter().take(max_domains) {
            let app_prefix = dom
                .app_id
                .as_deref()
                .and_then(|aid| app_labels.get(aid))
                .map(|lbl| format!("{lbl} / "))
                .unwrap_or_default();
            let desc = if dom.summary.trim().is_empty() {
                String::new()
            } else {
                format!(" — {}", compact_text(&dom.summary, summary_chars))
            };
            lines.push(format!(
                "- **{}{}** [{}]{}",
                app_prefix, dom.label, dom.layer, desc
            ));

            if !dom.submodules.is_empty() {
                let subs: Vec<&str> = dom
                    .submodules
                    .iter()
                    .take(max_submodules)
                    .map(|s| s.label.as_str())
                    .collect();
                let extra = dom.submodules.len().saturating_sub(subs.len());
                let suffix = if extra > 0 {
                    format!(" (+{extra})")
                } else {
                    String::new()
                };
                lines.push(format!("  Subdomains: {}{}", subs.join(" · "), suffix));
            }

            if !dom.contracts.is_empty() {
                let contracts: Vec<String> = dom
                    .contracts
                    .iter()
                    .take(max_contracts)
                    .map(|c| compact_text(c, 72))
                    .collect();
                lines.push(format!("  Contracts: {}", contracts.join(" · ")));
            }
        }
        let omitted = sorted.len().saturating_sub(max_domains);
        if omitted > 0 {
            lines.push(format!("- (+{omitted} additional domains indexed)"));
        }
    }

    if !index.edges.is_empty() {
        let dom_labels: HashMap<&str, &str> = index
            .domains
            .iter()
            .map(|d| (d.id.as_str(), d.label.as_str()))
            .collect();
        let mut prioritized_edges = index.edges.iter().collect::<Vec<_>>();
        prioritized_edges.sort_by_key(|e| match e.kind.as_str() {
            "data_flow" => 0,
            "dependency" => 1,
            _ => 2,
        });

        let mut edge_lines = Vec::new();
        for edge in prioritized_edges.into_iter().take(max_edges) {
            let from = dom_labels
                .get(edge.from.as_str())
                .copied()
                .unwrap_or(edge.from.as_str());
            let to = dom_labels
                .get(edge.to.as_str())
                .copied()
                .unwrap_or(edge.to.as_str());
            let label_part = if edge.label.trim().is_empty() {
                String::new()
            } else {
                format!(": {}", compact_text(&edge.label, 48))
            };
            edge_lines.push(format!("- {from} --({})--> {to}{label_part}", edge.kind));
        }
        if !edge_lines.is_empty() {
            lines.push(String::new());
            lines.push("Key Boundaries (Data & Dependency Flow):".to_string());
            lines.extend(edge_lines);
        }
    }

    lines.join("\n")
}

pub fn format_indexed_repos_overview(indexes: &[ProjectRepoIndex]) -> Option<String> {
    if indexes.is_empty() {
        return None;
    }
    let mut lines = vec!["### Indexed Repositories".to_string()];
    for idx in indexes.iter().take(8) {
        let arch = compact_text(&idx.architecture_summary, 140);
        if idx.is_monorepo && !idx.apps.is_empty() {
            let app_labels: Vec<&str> = idx
                .apps
                .iter()
                .take(6)
                .map(|a| a.label.as_str())
                .collect();
            lines.push(format!(
                "- **{}** (monorepo, project_id: `{}`): {} Apps: {} ({} total domains)",
                idx.repo_name,
                idx.project_id,
                arch,
                app_labels.join(", "),
                idx.domains.len()
            ));
        } else {
            let domain_parts: Vec<String> = idx
                .domains
                .iter()
                .take(8)
                .map(|d| format!("{} [{}]", d.label, d.layer))
                .collect();
            lines.push(format!(
                "- **{}** (project_id: `{}`): {} Domains: {}",
                idx.repo_name,
                idx.project_id,
                arch,
                domain_parts.join(", ")
            ));
        }
        let sample_contracts: Vec<String> = idx
            .domains
            .iter()
            .flat_map(|d| d.contracts.iter())
            .take(5)
            .map(|c| compact_text(c, 56))
            .collect();
        if !sample_contracts.is_empty() {
            lines.push(format!("  Key contracts: {}", sample_contracts.join(" · ")));
        }
    }
    Some(lines.join("\n"))
}
