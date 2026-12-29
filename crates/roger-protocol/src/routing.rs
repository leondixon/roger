use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RoutingSlot {
    Dispatch,
    Easy,
    #[default]
    Medium,
    Hard,
    Hardest,
    #[serde(rename = "3d_build")]
    Build3d,
    #[serde(rename = "3d_design")]
    Design3d,
    Chat,
    ChatFast,
    Define,
}

impl RoutingSlot {
    pub const ALL: [Self; 10] = [
        Self::Dispatch,
        Self::Easy,
        Self::Medium,
        Self::Hard,
        Self::Hardest,
        Self::Build3d,
        Self::Design3d,
        Self::Chat,
        Self::ChatFast,
        Self::Define,
    ];

    pub const WORKER_SLOTS: [Self; 6] = [
        Self::Easy,
        Self::Medium,
        Self::Hard,
        Self::Hardest,
        Self::Build3d,
        Self::Design3d,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dispatch => "dispatch",
            Self::Easy => "easy",
            Self::Medium => "medium",
            Self::Hard => "hard",
            Self::Hardest => "hardest",
            Self::Build3d => "3d_build",
            Self::Design3d => "3d_design",
            Self::Chat => "chat",
            Self::ChatFast => "chat_fast",
            Self::Define => "define",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dispatch => "Dispatch",
            Self::Easy => "Easy",
            Self::Medium => "Medium",
            Self::Hard => "Hard",
            Self::Hardest => "Hardest",
            Self::Build3d => "3D Build",
            Self::Design3d => "3D Design",
            Self::Chat => "Chat",
            Self::ChatFast => "Chat Fast",
            Self::Define => "Define",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "dispatch" => Some(Self::Dispatch),
            "easy" => Some(Self::Easy),
            "medium" => Some(Self::Medium),
            "hard" => Some(Self::Hard),
            "hardest" => Some(Self::Hardest),
            "3d_build" => Some(Self::Build3d),
            "3d_design" => Some(Self::Design3d),
            "chat" => Some(Self::Chat),
            "chat_fast" => Some(Self::ChatFast),
            "define" => Some(Self::Define),
            _ => None,
        }
    }

    pub fn parse_legacy_tier(raw: &str) -> Option<Self> {
        if let Some(slot) = Self::parse(raw) {
            return Some(slot);
        }
        match raw.trim().to_ascii_lowercase().as_str() {
            "dispatcher" => Some(Self::Dispatch),
            "sub" => Some(Self::Easy),
            "build" | "orchestrator_neon" => Some(Self::Medium),
            "main" => Some(Self::Hard),
            "modeling_3d" | "3d" | "3d_modeling" | "three_d" => Some(Self::Build3d),
            _ => None,
        }
    }

    pub fn escalate_once(self) -> Option<Self> {
        match self {
            Self::Easy => Some(Self::Medium),
            Self::Medium => Some(Self::Hard),
            Self::Hard => Some(Self::Hardest),
            Self::Build3d => Some(Self::Design3d),
            Self::Dispatch
            | Self::Chat
            | Self::ChatFast
            | Self::Define
            | Self::Hardest
            | Self::Design3d => None,
        }
    }

    pub const STANDARD_LADDER: [Self; 4] = [Self::Easy, Self::Medium, Self::Hard, Self::Hardest];

    pub const THREE_D_LADDER: [Self; 2] = [Self::Build3d, Self::Design3d];

    pub fn ladder(self) -> Option<&'static [Self]> {
        match self {
            Self::Easy | Self::Medium | Self::Hard | Self::Hardest => Some(&Self::STANDARD_LADDER),
            Self::Build3d | Self::Design3d => Some(&Self::THREE_D_LADDER),
            Self::Dispatch | Self::Chat | Self::ChatFast | Self::Define => None,
        }
    }

    pub fn ladder_range(min: Self, max: Self) -> Vec<Self> {
        let Some(ladder) = min.ladder() else {
            return Vec::new();
        };
        let Some(start) = ladder.iter().position(|&s| s == min) else {
            return Vec::new();
        };
        let Some(end) = ladder.iter().position(|&s| s == max) else {
            return vec![min];
        };
        let (lo, hi) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        ladder[lo..=hi].to_vec()
    }

    pub fn normalize_allowed_slots(default_slot: Self, raw: &[Self]) -> Vec<Self> {
        let Some(ladder) = default_slot.ladder() else {
            return Vec::new();
        };
        let default_idx = ladder
            .iter()
            .position(|&s| s == default_slot)
            .unwrap_or(0);
        let mut lo = default_idx;
        let mut hi = default_idx;
        for &slot in raw {
            if let Some(idx) = ladder.iter().position(|&s| s == slot) {
                lo = lo.min(idx);
                hi = hi.max(idx);
            }
        }
        ladder[lo..=hi].to_vec()
    }

    pub fn default_custom_allowed_slots(default_slot: Self) -> Vec<Self> {
        let Some(ladder) = default_slot.ladder() else {
            return Vec::new();
        };
        let idx = ladder
            .iter()
            .position(|&s| s == default_slot)
            .unwrap_or(0);
        let lo = idx.saturating_sub(1);
        let hi = (idx + 1).min(ladder.len() - 1);
        ladder[lo..=hi].to_vec()
    }

    pub fn is_worker_slot(self) -> bool {
        !matches!(
            self,
            Self::Dispatch | Self::Chat | Self::ChatFast | Self::Define
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkTypeEntry {
    pub slug: String,
    #[serde(rename = "slot")]
    pub default_slot: RoutingSlot,
    #[serde(default)]
    pub allowed_slots: Vec<RoutingSlot>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub builtin: bool,
}

impl WorkTypeEntry {
    pub fn allows_slot(&self, slot: RoutingSlot) -> bool {
        self.allowed_slots.contains(&slot)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkTypeIndexOverrides {
    #[serde(default)]
    pub added: Vec<WorkTypeEntry>,
    #[serde(default)]
    pub description_overrides: BTreeMap<String, String>,
    #[serde(default)]
    pub slot_overrides: BTreeMap<String, RoutingSlot>,
    #[serde(default)]
    pub allowed_overrides: BTreeMap<String, Vec<RoutingSlot>>,
    #[serde(default)]
    pub dismissed_slugs: BTreeMap<String, String>,
}

impl WorkTypeIndexOverrides {
    pub fn normalized(self) -> Self {
        let mut seen = std::collections::HashSet::new();
        let added = self
            .added
            .into_iter()
            .filter_map(|mut entry| {
                let slug = normalize_work_type_slug(&entry.slug);
                if slug.is_empty()
                    || !entry.default_slot.is_worker_slot()
                    || !seen.insert(slug.clone())
                {
                    return None;
                }
                entry.slug = slug;
                entry.allowed_slots = if entry.allowed_slots.is_empty() {
                    RoutingSlot::default_custom_allowed_slots(entry.default_slot)
                } else {
                    RoutingSlot::normalize_allowed_slots(entry.default_slot, &entry.allowed_slots)
                };
                entry.description = entry.description.trim().to_string();
                entry.builtin = false;
                Some(entry)
            })
            .collect();
        let description_overrides = self
            .description_overrides
            .into_iter()
            .filter_map(|(k, v)| {
                let slug = normalize_work_type_slug(&k);
                let desc = v.trim().to_string();
                (!slug.is_empty() && !desc.is_empty()).then_some((slug, desc))
            })
            .collect();
        let slot_overrides = self
            .slot_overrides
            .into_iter()
            .filter_map(|(k, slot)| {
                let slug = normalize_work_type_slug(&k);
                (!slug.is_empty() && slot.is_worker_slot()).then_some((slug, slot))
            })
            .collect();
        let allowed_overrides = self
            .allowed_overrides
            .into_iter()
            .filter_map(|(k, slots)| {
                let slug = normalize_work_type_slug(&k);
                if slug.is_empty() {
                    return None;
                }
                let mut valid = Vec::new();
                for slot in slots {
                    if slot.is_worker_slot() && !valid.contains(&slot) {
                        valid.push(slot);
                    }
                }
                (!valid.is_empty()).then_some((slug, valid))
            })
            .collect();
        let dismissed_slugs = self
            .dismissed_slugs
            .into_iter()
            .filter_map(|(k, v)| {
                let slug = normalize_work_type_slug(&k);
                let ts = v.trim().to_string();
                (!slug.is_empty() && !ts.is_empty()).then_some((slug, ts))
            })
            .collect();
        Self {
            added,
            description_overrides,
            slot_overrides,
            allowed_overrides,
            dismissed_slugs,
        }
    }

    pub fn is_builtin_modified(&self, slug: &str) -> bool {
        let norm = normalize_work_type_slug(slug);
        if norm.is_empty() {
            return false;
        }
        self.description_overrides.contains_key(&norm)
            || self.slot_overrides.contains_key(&norm)
            || self.allowed_overrides.contains_key(&norm)
            || self
                .added
                .iter()
                .any(|entry| normalize_work_type_slug(&entry.slug) == norm)
    }

    pub fn reset_builtin(&mut self, slug: &str) -> bool {
        let norm = normalize_work_type_slug(slug);
        if norm.is_empty() {
            return false;
        }
        let mut changed = self.description_overrides.remove(&norm).is_some();
        changed |= self.slot_overrides.remove(&norm).is_some();
        changed |= self.allowed_overrides.remove(&norm).is_some();
        let before = self.added.len();
        self.added
            .retain(|entry| normalize_work_type_slug(&entry.slug) != norm);
        changed |= self.added.len() != before;
        changed
    }
}

pub const UNCLASSIFIED_WORK_TYPE: &str = "unclassified";

pub const BUILTIN_WORK_TYPE_DEFS: &[(&str, RoutingSlot, RoutingSlot, RoutingSlot, &str)] = &[
    (
        "lookup",
        RoutingSlot::Easy,
        RoutingSlot::Easy,
        RoutingSlot::Medium,
        "Quick factual, file, symbol, Linear, or Slack lookups with no code edits.",
    ),
    (
        "ops_status",
        RoutingSlot::Easy,
        RoutingSlot::Easy,
        RoutingSlot::Medium,
        "CI, deploy, server, branch, or service health status checks.",
    ),
    (
        "mechanical_edit",
        RoutingSlot::Easy,
        RoutingSlot::Easy,
        RoutingSlot::Medium,
        "Straightforward renames, formatting, config flips, or repetitive find-and-replace edits.",
    ),
    (
        "small_fix",
        RoutingSlot::Easy,
        RoutingSlot::Easy,
        RoutingSlot::Medium,
        "Obvious single-site bug fix or typo correction with clear cause and low risk.",
    ),
    (
        "arch_visual",
        RoutingSlot::Easy,
        RoutingSlot::Easy,
        RoutingSlot::Medium,
        "Architecture diagrams, Mermaid flowcharts, or visual summaries of existing code.",
    ),
    (
        "git_ship",
        RoutingSlot::Easy,
        RoutingSlot::Easy,
        RoutingSlot::Medium,
        "Git branch ops, rebases, commits, PR creation, or shipping an already-verified change.",
    ),
    (
        "ticket_admin",
        RoutingSlot::Easy,
        RoutingSlot::Easy,
        RoutingSlot::Medium,
        "Creating, updating, labeling, or triaging Linear issues and project metadata.",
    ),
    (
        "doc_update",
        RoutingSlot::Easy,
        RoutingSlot::Easy,
        RoutingSlot::Medium,
        "Updating READMEs, guides, changelogs, or documentation without code changes.",
    ),
    (
        "log_triage",
        RoutingSlot::Easy,
        RoutingSlot::Easy,
        RoutingSlot::Hard,
        "Inspecting logs, stack traces, or crash outputs to summarize what failed.",
    ),
    (
        "bounded_feature",
        RoutingSlot::Medium,
        RoutingSlot::Easy,
        RoutingSlot::Hard,
        "Well-scoped feature implementation within a clear subsystem or agreed spec.",
    ),
    (
        "contained_bug",
        RoutingSlot::Medium,
        RoutingSlot::Easy,
        RoutingSlot::Hard,
        "Reproducible bug fix localized to one module without cross-cutting state races.",
    ),
    (
        "tests_and_qa",
        RoutingSlot::Medium,
        RoutingSlot::Easy,
        RoutingSlot::Hard,
        "Writing or fixing unit, integration, or regression test suites and fixtures.",
    ),
    (
        "local_refactor",
        RoutingSlot::Medium,
        RoutingSlot::Easy,
        RoutingSlot::Hard,
        "Cleanup or restructuring within a single file or module preserving external contracts.",
    ),
    (
        "build_lint_chore",
        RoutingSlot::Medium,
        RoutingSlot::Easy,
        RoutingSlot::Hard,
        "Build system, dependency, clippy/lint, or CI workflow maintenance.",
    ),
    (
        "ui_tweak",
        RoutingSlot::Medium,
        RoutingSlot::Easy,
        RoutingSlot::Hard,
        "Targeted UI layout, copy, styling, badge, or interaction adjustments.",
    ),
    (
        "standard_review",
        RoutingSlot::Medium,
        RoutingSlot::Easy,
        RoutingSlot::Hard,
        "Routine PR/diff review checking correctness, style, and test coverage.",
    ),
    (
        "codebase_research",
        RoutingSlot::Medium,
        RoutingSlot::Easy,
        RoutingSlot::Hardest,
        "Read-only multi-file investigation, audit, or codebase survey.",
    ),
    (
        "api_or_tool_wiring",
        RoutingSlot::Medium,
        RoutingSlot::Easy,
        RoutingSlot::Hard,
        "Connecting existing HTTP endpoints, MCP tools, CLI flags, or SDK wrappers.",
    ),
    (
        "browser_e2e_verify",
        RoutingSlot::Medium,
        RoutingSlot::Easy,
        RoutingSlot::Hard,
        "Headless UI, browser screenshot, or end-to-end verification runs.",
    ),
    (
        "script_or_fixture",
        RoutingSlot::Medium,
        RoutingSlot::Easy,
        RoutingSlot::Hard,
        "Developer scripts, seed data, demo fixtures, or automation utilities.",
    ),
    (
        "skill_or_prompt_edit",
        RoutingSlot::Medium,
        RoutingSlot::Easy,
        RoutingSlot::Hard,
        "Editing agent skills, system prompts, or workflow instructions.",
    ),
    (
        "human_comms",
        RoutingSlot::Hard,
        RoutingSlot::Easy,
        RoutingSlot::Hard,
        "Drafting Slack replies, announcements, emails, or external prose for people to read.",
    ),
    (
        "feature_spec",
        RoutingSlot::Hard,
        RoutingSlot::Medium,
        RoutingSlot::Hardest,
        "Stage-1 planning, technical design specs, and scoping for non-trivial features.",
    ),
    (
        "stateful_bug",
        RoutingSlot::Hard,
        RoutingSlot::Medium,
        RoutingSlot::Hardest,
        "Concurrency, caching, persistence, sync, or subtle multi-step state bugs.",
    ),
    (
        "module_refactor",
        RoutingSlot::Hard,
        RoutingSlot::Medium,
        RoutingSlot::Hardest,
        "Multi-file module restructuring that reshapes internal boundaries or traits.",
    ),
    (
        "high_risk_review",
        RoutingSlot::Hard,
        RoutingSlot::Hard,
        RoutingSlot::Hardest,
        "Deep audit of security-sensitive, data-mutating, or core architectural diffs.",
    ),
    (
        "swarm_plan",
        RoutingSlot::Hard,
        RoutingSlot::Hard,
        RoutingSlot::Hardest,
        "Planning and orchestrating parallel multi-slice builds with explicit slice specs.",
    ),
    (
        "ui_ux_design",
        RoutingSlot::Hard,
        RoutingSlot::Medium,
        RoutingSlot::Hardest,
        "New UI workflows, interactive prototypes, visual design systems, or UX architecture.",
    ),
    (
        "perf_optimization",
        RoutingSlot::Hard,
        RoutingSlot::Medium,
        RoutingSlot::Hardest,
        "Profiling, latency reduction, memory optimization, or rendering performance tuning.",
    ),
    (
        "shader_or_graphics",
        RoutingSlot::Hard,
        RoutingSlot::Medium,
        RoutingSlot::Hardest,
        "GPU pipelines, WGSL/GLSL shaders, text/glyph rendering, or graphics math.",
    ),
    (
        "domain_modeling",
        RoutingSlot::Hard,
        RoutingSlot::Medium,
        RoutingSlot::Hardest,
        "Defining domain boundaries, event models, aggregates, or core state machines.",
    ),
    (
        "security_or_auth",
        RoutingSlot::Hard,
        RoutingSlot::Hard,
        RoutingSlot::Hardest,
        "Authentication, permissions, sandboxing, secret handling, or access control.",
    ),
    (
        "plan_redteam",
        RoutingSlot::Hard,
        RoutingSlot::Medium,
        RoutingSlot::Hardest,
        "Adversarial review stress-testing an architecture, plan, or rollout for edge cases.",
    ),
    (
        "repo_rearchitecture",
        RoutingSlot::Hardest,
        RoutingSlot::Hard,
        RoutingSlot::Hardest,
        "Workspace-wide architectural overhaul reshaping crates, layers, or ownership.",
    ),
    (
        "core_engine_design",
        RoutingSlot::Hardest,
        RoutingSlot::Hard,
        RoutingSlot::Hardest,
        "Designing foundational runtime, scheduler, layout, or execution engines.",
    ),
    (
        "schema_or_contract_overhaul",
        RoutingSlot::Hardest,
        RoutingSlot::Hard,
        RoutingSlot::Hardest,
        "Breaking wire protocol, database schema, or cross-crate contract redesigns.",
    ),
    (
        "cross_repo_migration",
        RoutingSlot::Hardest,
        RoutingSlot::Hard,
        RoutingSlot::Hardest,
        "Coordinated multi-repository migrations across independent codebases.",
    ),
    (
        "deep_root_cause",
        RoutingSlot::Hardest,
        RoutingSlot::Hard,
        RoutingSlot::Hardest,
        "Elusive multi-layer bugs spanning async runtimes, IPC, GPU, or distributed sync.",
    ),
    (
        "greenfield_system",
        RoutingSlot::Hardest,
        RoutingSlot::Hard,
        RoutingSlot::Hardest,
        "Architecting a brand-new end-to-end subsystem or application from scratch.",
    ),
    (
        "coordination_protocol",
        RoutingSlot::Hardest,
        RoutingSlot::Hard,
        RoutingSlot::Hardest,
        "Distributed sync, multi-machine worker routing, locking, or consensus protocols.",
    ),
    (
        "breaking_data_migration",
        RoutingSlot::Hardest,
        RoutingSlot::Hardest,
        RoutingSlot::Hardest,
        "Irreversible production data or storage migrations requiring strict safety guarantees.",
    ),
    (
        "3d_build",
        RoutingSlot::Build3d,
        RoutingSlot::Build3d,
        RoutingSlot::Design3d,
        "3D mesh, UV, material, or script execution within an agreed rig and style spec.",
    ),
    (
        "3d_design",
        RoutingSlot::Design3d,
        RoutingSlot::Design3d,
        RoutingSlot::Design3d,
        "3D rig hierarchy, biomechanics, topology budget, and export pipeline design.",
    ),
];

pub fn builtin_work_types() -> Vec<WorkTypeEntry> {
    BUILTIN_WORK_TYPE_DEFS
        .iter()
        .map(
            |&(slug, default_slot, min_slot, max_slot, description)| WorkTypeEntry {
                slug: slug.to_string(),
                default_slot,
                allowed_slots: RoutingSlot::normalize_allowed_slots(
                    default_slot,
                    &RoutingSlot::ladder_range(min_slot, max_slot),
                ),
                description: description.to_string(),
                builtin: true,
            },
        )
        .collect()
}

pub fn merged_work_type_index(overrides: &WorkTypeIndexOverrides) -> Vec<WorkTypeEntry> {
    let mut entries = builtin_work_types();
    for entry in &mut entries {
        if let Some(&slot) = overrides.slot_overrides.get(&entry.slug) {
            if slot.is_worker_slot() {
                entry.default_slot = slot;
            }
        }
        let raw_allowed = overrides
            .allowed_overrides
            .get(&entry.slug)
            .map(Vec::as_slice)
            .unwrap_or(&entry.allowed_slots);
        entry.allowed_slots =
            RoutingSlot::normalize_allowed_slots(entry.default_slot, raw_allowed);
        if let Some(desc) = overrides.description_overrides.get(&entry.slug) {
            if !desc.trim().is_empty() {
                entry.description = desc.trim().to_string();
            }
        }
    }
    for custom in &overrides.added {
        let slug = normalize_work_type_slug(&custom.slug);
        if slug.is_empty() || !custom.default_slot.is_worker_slot() {
            continue;
        }
        let default_slot = overrides
            .slot_overrides
            .get(&slug)
            .copied()
            .filter(|s| s.is_worker_slot())
            .unwrap_or(custom.default_slot);
        let fallback_allowed = if custom.allowed_slots.is_empty() {
            RoutingSlot::default_custom_allowed_slots(custom.default_slot)
        } else {
            custom.allowed_slots.clone()
        };
        let raw_allowed = overrides
            .allowed_overrides
            .get(&slug)
            .map(Vec::as_slice)
            .unwrap_or(&fallback_allowed);
        let allowed_slots = RoutingSlot::normalize_allowed_slots(default_slot, raw_allowed);
        let desc = overrides
            .description_overrides
            .get(&slug)
            .cloned()
            .unwrap_or_else(|| custom.description.trim().to_string());
        if let Some(existing) = entries.iter_mut().find(|e| e.slug == slug) {
            existing.default_slot = default_slot;
            existing.allowed_slots = allowed_slots;
            if !desc.is_empty() {
                existing.description = desc;
            }
        } else {
            entries.push(WorkTypeEntry {
                slug,
                default_slot,
                allowed_slots,
                description: desc,
                builtin: false,
            });
        }
    }
    entries
}

pub fn is_unclassified_work_type(work_type: &str) -> bool {
    let lower = work_type.trim().to_ascii_lowercase();
    lower == UNCLASSIFIED_WORK_TYPE || lower.starts_with(&format!("{UNCLASSIFIED_WORK_TYPE}:"))
}

pub fn lookup_work_type(slug: &str, overrides: &WorkTypeIndexOverrides) -> Option<WorkTypeEntry> {
    let normalized = normalize_work_type_slug(slug);
    if normalized.is_empty() {
        return None;
    }
    merged_work_type_index(overrides)
        .into_iter()
        .find(|entry| entry.slug == normalized)
}

pub fn normalize_work_type_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_underscore = false;
    for ch in raw.trim().chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
            prev_underscore = false;
        } else if (lower == '_' || lower == '-' || lower.is_whitespace())
            && !out.is_empty()
            && !prev_underscore
        {
            out.push('_');
            prev_underscore = true;
        }
        if out.len() >= 64 {
            break;
        }
    }
    out.trim_matches('_').to_string()
}

pub fn is_plan_high_work_type(work_type: Option<&str>, slot: Option<RoutingSlot>) -> bool {
    if slot == Some(RoutingSlot::Hardest) {
        return true;
    }
    work_type
        .map(normalize_work_type_slug)
        .is_some_and(|slug| slug == "swarm_plan")
}

pub fn legacy_task_class_to_work_type(
    task_class: Option<&str>,
    model_tier: Option<&str>,
) -> (Option<String>, Option<RoutingSlot>, bool) {
    let raw_class = task_class.map(str::trim).filter(|s| !s.is_empty());
    let raw_tier = model_tier.map(str::trim).filter(|s| !s.is_empty());
    if let Some(cls) = raw_class {
        let lower = cls.to_ascii_lowercase();
        if lower == "writer" {
            return (
                Some("bounded_feature".to_string()),
                Some(RoutingSlot::Medium),
                true,
            );
        }
        if let Some(entry) = lookup_work_type(&lower, &WorkTypeIndexOverrides::default()) {
            return (Some(entry.slug), Some(entry.default_slot), false);
        }
        let mapped = match lower.as_str() {
            "query" | "triage" => ("lookup", RoutingSlot::Easy),
            "audit" | "scout" | "research" => ("codebase_research", RoutingSlot::Medium),
            "ops" => {
                if raw_tier.is_some_and(|t| t.eq_ignore_ascii_case("chat")) {
                    ("human_comms", RoutingSlot::Hard)
                } else {
                    ("ops_status", RoutingSlot::Easy)
                }
            }
            "run" => ("mechanical_edit", RoutingSlot::Easy),
            "spec" | "plan" | "architecture" => ("feature_spec", RoutingSlot::Hard),
            "complex_fix" | "complex" => ("stateful_bug", RoutingSlot::Hard),
            "build" | "implementation" | "implement" => ("bounded_feature", RoutingSlot::Medium),
            "3d" | "3d_modeling" | "modeling_3d" | "three_d" => ("3d_build", RoutingSlot::Build3d),
            _ => {
                let slot = raw_tier.and_then(RoutingSlot::parse_legacy_tier);
                return (None, slot, false);
            }
        };
        return (Some(mapped.0.to_string()), Some(mapped.1), false);
    }
    let slot = raw_tier.and_then(RoutingSlot::parse_legacy_tier);
    (None, slot, false)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutingBadgeParts {
    pub slot: Option<RoutingSlot>,
    pub work_type: Option<String>,
    pub work_type_usual_slot: Option<RoutingSlot>,
    pub model_label: String,
}

pub fn routing_badge_parts(
    slot: Option<RoutingSlot>,
    work_type: Option<&str>,
    model_label: &str,
    overrides: &WorkTypeIndexOverrides,
) -> RoutingBadgeParts {
    let wt = work_type
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let work_type_usual_slot = wt.as_deref().and_then(|raw| {
        if is_unclassified_work_type(raw) {
            None
        } else {
            lookup_work_type(raw, overrides).map(|entry| entry.default_slot)
        }
    });
    RoutingBadgeParts {
        slot,
        work_type: wt,
        work_type_usual_slot,
        model_label: model_label.trim().to_string(),
    }
}

pub fn format_routing_badge(
    slot: Option<RoutingSlot>,
    work_type: Option<&str>,
    model_label: &str,
) -> String {
    let model = model_label.trim();
    let wt = work_type
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match (slot, wt) {
        (Some(slot), Some(wt)) if !model.is_empty() => {
            format!("{} · {wt} -> {model}", slot.as_str())
        }
        (Some(slot), Some(wt)) => format!("{} · {wt}", slot.as_str()),
        (Some(slot), None) if !model.is_empty() => format!("{} -> {model}", slot.as_str()),
        (Some(slot), None) => slot.as_str().to_string(),
        (None, Some(wt)) if !model.is_empty() => format!("{wt} -> {model}"),
        (None, Some(wt)) => wt.to_string(),
        (None, None) => model.to_string(),
    }
}

pub struct BuiltinSlotBinding {
    pub agent: &'static str,
    pub model: &'static str,
    pub family_word: &'static str,
    pub effort: Option<&'static str>,
}

pub fn builtin_preset_binding(preset_id: &str, slot: RoutingSlot) -> BuiltinSlotBinding {
    match preset_id {
        "builtin:gemini" => match slot {
            RoutingSlot::Dispatch => BuiltinSlotBinding {
                agent: "agy",
                model: "gemini-helium-low",
                family_word: "helium",
                effort: Some("low"),
            },
            RoutingSlot::Easy | RoutingSlot::ChatFast => BuiltinSlotBinding {
                agent: "agy",
                model: "gemini-helium-medium",
                family_word: "helium",
                effort: Some("medium"),
            },
            RoutingSlot::Define => BuiltinSlotBinding {
                agent: "agy",
                model: "gemini-helium-high",
                family_word: "helium",
                effort: Some("high"),
            },
            RoutingSlot::Medium | RoutingSlot::Build3d | RoutingSlot::Chat => BuiltinSlotBinding {
                agent: "agy",
                model: "gemini-4-neon-medium",
                family_word: "neon",
                effort: Some("medium"),
            },
            RoutingSlot::Hard | RoutingSlot::Design3d => BuiltinSlotBinding {
                agent: "agy",
                model: "gemini-4-neon-high",
                family_word: "neon",
                effort: Some("high"),
            },
            RoutingSlot::Hardest => BuiltinSlotBinding {
                agent: "agy",
                model: "gemini-4-neon-xhigh",
                family_word: "neon",
                effort: Some("xhigh"),
            },
        },
        "builtin:claude" => match slot {
            RoutingSlot::Dispatch => BuiltinSlotBinding {
                agent: "claude",
                model: "haiku",
                family_word: "haiku",
                effort: None,
            },
            RoutingSlot::Easy | RoutingSlot::ChatFast => BuiltinSlotBinding {
                agent: "claude",
                model: "sonnet-low",
                family_word: "sonnet",
                effort: Some("low"),
            },
            RoutingSlot::Medium | RoutingSlot::Chat | RoutingSlot::Define => BuiltinSlotBinding {
                agent: "claude",
                model: "sonnet-medium",
                family_word: "sonnet",
                effort: Some("medium"),
            },
            RoutingSlot::Hard | RoutingSlot::Build3d => BuiltinSlotBinding {
                agent: "claude",
                model: "opus-medium",
                family_word: "opus",
                effort: Some("medium"),
            },
            RoutingSlot::Hardest | RoutingSlot::Design3d => BuiltinSlotBinding {
                agent: "claude",
                model: "opus-high",
                family_word: "opus",
                effort: Some("high"),
            },
        },
        _ => match slot {
            RoutingSlot::Dispatch => BuiltinSlotBinding {
                agent: "agy",
                model: "gemini-helium-low",
                family_word: "helium",
                effort: Some("low"),
            },
            RoutingSlot::Easy | RoutingSlot::ChatFast => BuiltinSlotBinding {
                agent: "agy",
                model: "gemini-helium-medium",
                family_word: "helium",
                effort: Some("medium"),
            },
            RoutingSlot::Define => BuiltinSlotBinding {
                agent: "agy",
                model: "gemini-helium-high",
                family_word: "helium",
                effort: Some("high"),
            },
            RoutingSlot::Medium => BuiltinSlotBinding {
                agent: "agy",
                model: "gemini-4-neon-medium",
                family_word: "neon",
                effort: Some("medium"),
            },
            RoutingSlot::Hard => BuiltinSlotBinding {
                agent: "agy",
                model: "gemini-4-neon-high",
                family_word: "neon",
                effort: Some("high"),
            },
            RoutingSlot::Hardest => BuiltinSlotBinding {
                agent: "claude",
                model: "opus-high",
                family_word: "opus",
                effort: Some("high"),
            },
            RoutingSlot::Build3d => BuiltinSlotBinding {
                agent: "claude",
                model: "opus-medium",
                family_word: "opus",
                effort: Some("medium"),
            },
            RoutingSlot::Design3d => BuiltinSlotBinding {
                agent: "claude",
                model: "opus-high",
                family_word: "opus",
                effort: Some("high"),
            },
            RoutingSlot::Chat => BuiltinSlotBinding {
                agent: "agy",
                model: "gemini-4-neon-medium",
                family_word: "neon",
                effort: Some("medium"),
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_ranges_match_plan_and_invariants() {
        let entries = builtin_work_types();
        assert_eq!(entries.len(), 43);
        let by_slug = |slug: &str| {
            entries
                .iter()
                .find(|e| e.slug == slug)
                .unwrap_or_else(|| panic!("missing {slug}"))
        };
        assert_eq!(
            by_slug("log_triage").allowed_slots,
            vec![RoutingSlot::Easy, RoutingSlot::Medium, RoutingSlot::Hard]
        );
        assert_eq!(
            by_slug("lookup").allowed_slots,
            vec![RoutingSlot::Easy, RoutingSlot::Medium]
        );
        assert_eq!(
            by_slug("codebase_research").allowed_slots,
            vec![
                RoutingSlot::Easy,
                RoutingSlot::Medium,
                RoutingSlot::Hard,
                RoutingSlot::Hardest
            ]
        );
        assert_eq!(
            by_slug("bounded_feature").allowed_slots,
            vec![RoutingSlot::Easy, RoutingSlot::Medium, RoutingSlot::Hard]
        );
        assert_eq!(
            by_slug("human_comms").allowed_slots,
            vec![RoutingSlot::Easy, RoutingSlot::Medium, RoutingSlot::Hard]
        );
        for slug in ["security_or_auth", "high_risk_review", "swarm_plan"] {
            assert_eq!(
                by_slug(slug).allowed_slots,
                vec![RoutingSlot::Hard, RoutingSlot::Hardest]
            );
        }
        assert_eq!(
            by_slug("feature_spec").allowed_slots,
            vec![RoutingSlot::Medium, RoutingSlot::Hard, RoutingSlot::Hardest]
        );
        assert_eq!(
            by_slug("breaking_data_migration").allowed_slots,
            vec![RoutingSlot::Hardest]
        );
        assert_eq!(
            by_slug("deep_root_cause").allowed_slots,
            vec![RoutingSlot::Hard, RoutingSlot::Hardest]
        );
        assert_eq!(
            by_slug("3d_build").allowed_slots,
            vec![RoutingSlot::Build3d, RoutingSlot::Design3d]
        );
        assert_eq!(
            by_slug("3d_design").allowed_slots,
            vec![RoutingSlot::Design3d]
        );
        for entry in &entries {
            assert!(entry.allows_slot(entry.default_slot), "{}", entry.slug);
            assert!(!entry.allowed_slots.is_empty(), "{}", entry.slug);
        }
    }

    #[test]
    fn merged_index_normalizes_gaps_ladders_legacy_customs_and_reset() {
        let legacy_json = r#"{
            "added": [{"slug": "legacy_custom", "slot": "hard", "description": "Old custom", "builtin": false}],
            "slot_overrides": {"feature_spec": "easy"},
            "allowed_overrides": {"small_fix": ["easy", "hardest", "3d_build"]}
        }"#;
        let mut overrides: WorkTypeIndexOverrides = serde_json::from_str(legacy_json).unwrap();
        let merged = merged_work_type_index(&overrides);
        let find = |slug: &str| merged.iter().find(|e| e.slug == slug).unwrap();

        let feature_spec = find("feature_spec");
        assert_eq!(feature_spec.default_slot, RoutingSlot::Easy);
        assert_eq!(
            feature_spec.allowed_slots,
            vec![
                RoutingSlot::Easy,
                RoutingSlot::Medium,
                RoutingSlot::Hard,
                RoutingSlot::Hardest
            ]
        );

        let small_fix = find("small_fix");
        assert_eq!(small_fix.default_slot, RoutingSlot::Easy);
        assert_eq!(
            small_fix.allowed_slots,
            vec![
                RoutingSlot::Easy,
                RoutingSlot::Medium,
                RoutingSlot::Hard,
                RoutingSlot::Hardest
            ]
        );

        let legacy_custom = find("legacy_custom");
        assert_eq!(legacy_custom.default_slot, RoutingSlot::Hard);
        assert_eq!(
            legacy_custom.allowed_slots,
            vec![RoutingSlot::Medium, RoutingSlot::Hard, RoutingSlot::Hardest]
        );

        assert!(overrides.is_builtin_modified("small_fix"));
        assert!(overrides.reset_builtin("small_fix"));
        assert!(!overrides.is_builtin_modified("small_fix"));
        let reset = lookup_work_type("small_fix", &overrides).unwrap();
        assert_eq!(reset.allowed_slots, vec![RoutingSlot::Easy, RoutingSlot::Medium]);
    }
}
