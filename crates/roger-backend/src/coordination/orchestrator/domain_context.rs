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
    "- **Domain-first delegation:** When delegating plans or implementation to workers, frame the goal around domains, boundaries, data contracts, and user-visible capabilities, and remind workers to close with a domain-first `task_complete` summary (Capabilities Added, Domains & Subdomains, Data Contracts when changed, a compact 1–2 line `> [!TIP]` Why / Mental model note, and verification results — never file-by-file edit lists).";

pub const WORKER_PLAN_SPEC_DOMAIN_GUIDANCE: &str =
    "Structure Plan `spec` artifacts to teach and align at the level of domain boundaries, subdomains, data contracts, and capabilities rather than file-by-file edit lists: inside `## Overview`, state user-visible capabilities, **Domains & Subdomains** touched (using the repo's indexed domain names when present), and a compact 1–2 line **Why / Mental model** note; inside `## Design`, define **Domain Boundaries**, **Data Contracts** (tables, payloads, events, APIs, state transitions), and behavioral flow with crisp fenced code blocks (`sql`, `ts`, `rust`, `json`, `text`, etc.) instead of dense prose or bullets packed with inline code pills; inside `## Implementation`, group work slices by domain/boundary with owned paths kept compactly in the slice plan.";

pub const WORKER_COMPLETE_SUMMARY_DOMAIN_GUIDANCE: &str =
    "Mark finished work complete with a scannable, domain-first `summary` for the Review Card (omit empty sections, skip file-by-file edit lists and low-level code minutiae already shown in Diff/Logs): include `### Capabilities Added` (user-visible outcomes), `### Domains & Subdomains` (anchoring to the repo's indexed domain names), `### Data Contracts` (only when schemas, APIs, events, or persisted state changed — short fenced snippets <=10 lines or compact inline shapes are welcome), a compact 1–2 line `> [!TIP]` **Why / Mental model** takeaway, and key verification results; plus optional `artifacts`.";

pub const SIDE_CHAT_DOMAIN_GUIDANCE: &str =
    "- Communicate and teach at the level of **domain boundaries, subdomains, data contracts, and capabilities** (referencing the repo's indexed domain map when present) rather than reciting file-by-file edits. Keep answers crisp, explain trade-offs via domain ownership and invariants, and include a compact 1–2 line **Why / Mental model** takeaway when clarifying an architectural choice.";

pub const REGULAR_CHAT_DOMAIN_GUIDANCE: &str =
    "Communicate and teach at the level of domain boundaries, subdomains, data contracts, and user-visible capabilities rather than file-by-file code narration. Anchor explanations to the repository's indexed domain names when provided, and include a compact 1–2 line Why / Mental model takeaway when explaining how parts fit together.";

pub const ACTIVITY_SUMMARY_DOMAIN_GUIDANCE: &str =
    "Describe each step by the domain, subdomain, data contract, or user-visible capability being investigated, designed, or built rather than generic verbs or file-path lists.";

pub const MCP_TEST_RESULTS_HELP: &str = "Use `test_results` after running a test suite, so the card shows what passed and failed. Its content (or the file at `path`) is the runner's own JUnit XML or `cargo test` output, or JSON `{\"command\", \"duration_ms\", \"cases\": [{\"name\", \"suite\", \"status\": \"passed|failed|skipped\", \"duration_ms\", \"file\", \"line\", \"message\", \"output\"}]}`. Report only tests you ran in this task, including the ones that failed or were skipped.";

pub const MCP_SPEC_FORMAT_HELP: &str =
    "For `spec`/plan content, structure around domain boundaries, subdomains, data contracts, and capabilities (using indexed repo domain names when present), with a compact 1–2 line Why / Mental model note in Overview. Visualize proposed data contracts and additions (schemas, payloads, events, signatures, UI layouts, formats, and examples) with crisp fenced code blocks instead of dense prose packed with inline code pills.";

pub const MCP_TASK_COMPLETE_SUMMARY_HELP: &str =
    "Domain-first outcome note shown on the Review Card: concise sections for Capabilities Added, Domains & Subdomains, Data Contracts (only when schemas/APIs/events changed; short fenced snippets <=10 lines allowed), a compact 1–2 line `> [!TIP]` Why / Mental model takeaway, and key verification results. Omit empty sections and skip file-by-file edit lists already shown in Diff and Logs. Link the words that mention an attached artifact as `[the events board](artifact:<ref>)`.";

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::repo_index::{
        RepoAppNode, RepoDomainEdge, RepoDomainNode, RepoSubmodule,
    };

    fn sample_single_repo_index() -> ProjectRepoIndex {
        ProjectRepoIndex {
            project_id: "proj-1".to_string(),
            repo_name: "roger".to_string(),
            repo_path: "/tmp/roger".to_string(),
            structural_hash: "abc123".to_string(),
            architecture_summary: "Desktop orchestrator with Rust backend and Svelte UI."
                .to_string(),
            domains: vec![
                RepoDomainNode {
                    id: "orchestrator".to_string(),
                    label: "Orchestrator".to_string(),
                    layer: "core".to_string(),
                    summary: "Thread lifecycle, planning, and card coordination.".to_string(),
                    globs: vec!["backend/src/coordination/orchestrator/**".to_string()],
                    entry_points: vec!["backend/src/coordination/orchestrator/bus.rs".to_string()],
                    submodules: vec![
                        RepoSubmodule {
                            id: "bus".to_string(),
                            label: "bus".to_string(),
                            path: "backend/src/coordination/orchestrator/bus.rs".to_string(),
                            file_count: 1,
                        },
                        RepoSubmodule {
                            id: "runner".to_string(),
                            label: "runner".to_string(),
                            path: "backend/src/coordination/orchestrator/runner.rs".to_string(),
                            file_count: 1,
                        },
                    ],
                    contracts: vec![
                        "type: OrchTask".to_string(),
                        "tool: task_complete".to_string(),
                    ],
                    file_count: 24,
                    personal_commits_30d: 12,
                    total_commits_30d: 20,
                    last_touched_at: None,
                    app_id: None,
                },
                RepoDomainNode {
                    id: "card-ui".to_string(),
                    label: "Card Deck UI".to_string(),
                    layer: "ui".to_string(),
                    summary: "Plan, Decision, Review, and Reply cards.".to_string(),
                    globs: vec!["src/lib/components/orchestrator/**".to_string()],
                    entry_points: vec![],
                    submodules: vec![],
                    contracts: vec!["type: FormattedReviewOutcome".to_string()],
                    file_count: 18,
                    personal_commits_30d: 8,
                    total_commits_30d: 14,
                    last_touched_at: None,
                    app_id: None,
                },
            ],
            edges: vec![RepoDomainEdge {
                from: "orchestrator".to_string(),
                to: "card-ui".to_string(),
                label: "task & decision events".to_string(),
                kind: "data_flow".to_string(),
            }],
            source: "inferred".to_string(),
            total_files: 100,
            indexed_at: "2026-01-01T00:00:00Z".to_string(),
            indexer_version: 3,
            is_monorepo: false,
            apps: vec![],
            app_edges: vec![],
        }
    }

    #[test]
    fn formats_full_single_repo_map_with_subdomains_contracts_and_edges() {
        let rendered = format_repo_domain_context(
            &sample_single_repo_index(),
            DomainContextDetail::Full,
        );
        assert!(rendered.contains("### Repository Domain Map: roger"));
        assert!(rendered.contains("**Orchestrator** [core]"));
        assert!(rendered.contains("Subdomains: bus · runner"));
        assert!(rendered.contains("Contracts: type: OrchTask · tool: task_complete"));
        assert!(rendered.contains("Key Boundaries (Data & Dependency Flow):"));
        assert!(rendered.contains("Orchestrator --(data_flow)--> Card Deck UI: task & decision events"));
    }

    #[test]
    fn formats_monorepo_with_app_prefixes_and_bounds() {
        let mut idx = sample_single_repo_index();
        idx.is_monorepo = true;
        idx.apps = vec![RepoAppNode {
            id: "backend".to_string(),
            label: "Backend".to_string(),
            root_path: "backend".to_string(),
            kind: "app".to_string(),
            summary: "Rust HTTP + MCP server".to_string(),
            runtime: Some("rust".to_string()),
            file_count: 80,
            primary: true,
        }];
        idx.domains[0].app_id = Some("backend".to_string());
        for i in 0..14 {
            idx.domains.push(RepoDomainNode {
                id: format!("extra-{i}"),
                label: format!("Extra {i}"),
                layer: "core".to_string(),
                summary: "Extra domain".to_string(),
                globs: vec![],
                entry_points: vec![],
                submodules: vec![],
                contracts: vec![],
                file_count: 1,
                personal_commits_30d: 0,
                total_commits_30d: 0,
                last_touched_at: None,
                app_id: None,
            });
        }

        let compact = format_repo_domain_context(&idx, DomainContextDetail::Compact);
        assert!(compact.contains("Apps:"));
        assert!(compact.contains("**Backend** [app]"));
        assert!(compact.contains("**Backend / Orchestrator** [core]"));
        assert!(compact.contains("(+6 additional domains indexed)"));
    }

    #[test]
    fn formats_indexed_repos_overview_with_sample_contracts() {
        let overview = format_indexed_repos_overview(&[sample_single_repo_index()])
            .expect("overview should render");
        assert!(overview.contains("### Indexed Repositories"));
        assert!(overview.contains("Orchestrator [core]"));
        assert!(overview.contains("Key contracts: type: OrchTask · tool: task_complete"));
    }
}
