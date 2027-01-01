use super::widgets::{column, fill, row, tone_fg, tone_soft_bg, wrapping_row, BtnSize, Field, View};
use super::{run, Section};
use crate::features::cards::{tool_buttons, tool_note};
use crate::features::shell::{dialog_modal, DialogSpec};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CardsAction, CursorKind, Edges, FontKind, FontWeight, IconKind, NativeAction, Role,
    Secrecy, SettingsAction, TextAlign, TextStyle, UiAction,
};
use roger_kit::{
    button, divider, label, paragraph, split_wrapping_row, text_field, ButtonVariant, FieldProps,
    Tone,
};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::{
    AgentProblemKind, CatchUpState, HeldWorker, HubCommand, HubSetup, HubUpdateAction,
    HubUpdateState, HubUpdateStatus, HubWorkerView, LoadStage, MachineRole, NodeRoutingMode,
    OrchTaskStatus, OriginSync, PatchWorkerReq, SetWorkerProjectsRootReq, SyncState,
    TerminalTarget, UpsertWorkerGithubTokenReq, WorkerCapabilities, WorkerCommand,
    WorkerGithubTokenStatus, WorkerGithubTokenView, WorkerHubBuildInfo, WorkerMismatchKind,
    WorkerNodeStatus, WorkerNodeView, WorkerPairReq, WorkerTelemetry, WorkerUpdateState,
};
use roger_state::features::settings::{
    catch_up_summary, field, format_last_seen, status_label, worker_status_line, HubBusy,
    HubStatus, HubStatusTone, HUB_ACTION_CONNECT, HUB_ACTION_CONNECT_OPEN, HUB_ACTION_DISCONNECT,
    HUB_ACTION_MEMBER_PAIR_TOGGLE, HUB_ACTION_SETUP_CLOSE, HUB_ACTION_SETUP_OPEN,
    HUB_ACTION_SETUP_SUBMIT, HUB_ACTION_SETUP_TOGGLE_PROJECT_WORK, HUB_ACTION_STOP_SETUP,
    HUB_ACTION_TEST,
};
use roger_state::logic::integrations::dates::parse_iso_ms;

use roger_state::AppState;

const INSTALL_SNIPPET: &str = "curl -fsSL https://github.com/leondixon/roger/releases/latest/download/install-worker.sh | sh\nroger-backend worker init --name \"Mac Mini\"";
const MANUAL_UPDATE_COMMAND: &str =
    "curl -fsSL https://github.com/leondixon/roger/releases/latest/download/install-worker.sh | sh";
const CREATE_GITHUB_TOKEN_URL: &str = "https://github.com/settings/personal-access-tokens/new?name=Roger+Workers&description=Clone+and+push+repositories+from+Roger+workers&contents=write";
const DEFAULT_LOCAL_PROJECTS_ROOT: &str = "~/Documents/coding";
const DEFAULT_WORKER_PROJECTS_ROOT: &str = "~/coding";
pub(crate) const HUB_EXPAND_ID: &str = "__hub__";
pub(crate) const CLIENT_EXPAND_ID: &str = "__client__";

fn short_hash(raw: &str, max_chars: usize) -> String {
    raw.trim().chars().take(max_chars).collect()
}

fn format_version(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('v') {
        Some(trimmed.to_string())
    } else {
        Some(format!("v{trimmed}"))
    }
}

fn format_platform(os: Option<&str>, arch: Option<&str>) -> Option<String> {
    let os = os.map(str::trim).filter(|s| !s.is_empty());
    let arch = arch.map(str::trim).filter(|s| !s.is_empty());
    match (os, arch) {
        (Some(os), Some(arch)) => Some(format!("{os}/{arch}")),
        (Some(os), None) => Some(os.to_string()),
        (None, Some(arch)) => Some(arch.to_string()),
        (None, None) => None,
    }
}

fn worker_has_build_info(cap: &WorkerCapabilities) -> bool {
    cap.worker_version
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
        || cap.commit.as_deref().is_some_and(|s| !s.trim().is_empty())
        || cap
            .build_profile
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        || cap
            .build_id
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        || cap.protocol_version.is_some()
}

fn format_worker_descriptor(
    cap: &WorkerCapabilities,
    include_platform: bool,
    show_unknown_build: bool,
) -> String {
    let mut parts = Vec::new();
    if let Some(ver) = cap.worker_version.as_deref().and_then(format_version) {
        parts.push(ver);
    }
    if let Some(commit) = cap.commit.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(short_hash(commit, 7));
    }
    if let Some(profile) = cap
        .build_profile
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(profile.to_string());
    }
    match cap
        .build_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(build_id) => parts.push(format!("build {}", short_hash(build_id, 8))),
        None if show_unknown_build => parts.push("build unknown".to_string()),
        None => {}
    }
    if let Some(proto) = cap.protocol_version {
        parts.push(format!("proto v{proto}"));
    }
    if include_platform {
        if let Some(plat) = format_platform(cap.os.as_deref(), cap.arch.as_deref()) {
            parts.push(plat);
        }
    }
    if parts.is_empty() {
        "version unknown · build unknown".to_string()
    } else {
        parts.join(" · ")
    }
}

fn format_hub_descriptor(hub: &WorkerHubBuildInfo) -> String {
    let mut parts = Vec::new();
    if let Some(ver) = format_version(&hub.version) {
        parts.push(ver);
    }
    if let Some(commit) = hub.commit.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(short_hash(commit, 7));
    }
    if let Some(profile) = hub
        .build_profile
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(profile.to_string());
    }
    match hub
        .build_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(build_id) => parts.push(format!("build {}", short_hash(build_id, 8))),
        None => parts.push("build unknown".to_string()),
    }
    if hub.protocol_version > 0 {
        parts.push(format!("proto v{}", hub.protocol_version));
    }
    if let Some(plat) = format_platform(Some(&hub.os), Some(&hub.arch)) {
        parts.push(plat);
    }
    if parts.is_empty() {
        "build unknown".to_string()
    } else {
        parts.join(" · ")
    }
}

fn pct(value: f32) -> String {
    if value.is_finite() {
        format!("{}%", value.round().clamp(0.0, 100.0))
    } else {
        "—".to_string()
    }
}

fn format_gb(value: f32) -> String {
    if value >= 10.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.1}")
    }
}

fn format_gpu_mem(used_mb: u64, total_mb: Option<u64>) -> String {
    let fmt = |mb: u64| {
        if mb >= 1024 {
            format!("{} GB", format_gb(mb as f32 / 1024.0))
        } else {
            format!("{mb} MB")
        }
    };
    match total_mb.filter(|total| *total > 0) {
        Some(total) if used_mb >= 1024 && total >= 1024 => {
            format!(
                "{}/{} GB",
                format_gb(used_mb as f32 / 1024.0),
                format_gb(total as f32 / 1024.0)
            )
        }
        Some(total) => format!("{} / {}", fmt(used_mb), fmt(total)),
        None => fmt(used_mb),
    }
}

fn ram(telemetry: &WorkerTelemetry) -> String {
    let used_pct = pct(telemetry.ram_pct);
    let has_used = telemetry.ram_used_gb.is_finite() && telemetry.ram_used_gb > 0.0;
    let has_total = telemetry.ram_total_gb.is_finite() && telemetry.ram_total_gb > 0.0;
    match (has_used, has_total) {
        (true, true) => format!(
            "{used_pct} ({}/{} GB)",
            format_gb(telemetry.ram_used_gb),
            format_gb(telemetry.ram_total_gb)
        ),
        (true, false) => format!("{used_pct} ({} GB)", format_gb(telemetry.ram_used_gb)),
        (false, true) => format!("{used_pct} ({} GB)", format_gb(telemetry.ram_total_gb)),
        (false, false) => used_pct,
    }
}

fn format_hardware_summary(cap: &WorkerCapabilities) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(gpu) = cap
        .gpu_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let gpu_label = match cap.gpu_vram_mb.filter(|&mb| mb > 0) {
            Some(mb) if mb >= 1024 => format!("{gpu} ({}GB)", (mb + 512) / 1024),
            Some(mb) => format!("{gpu} ({mb}MB)"),
            None => gpu.to_string(),
        };
        parts.push(gpu_label);
    }
    if let Some(cpu) = cap
        .cpu_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(cpu.to_string());
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" · "))
    }
}

fn heading(view: &View<'_>, id: &str, icon: IconKind, actions: Vec<Element>) -> Element {
    let entry = super::search::entry(id);
    view.card(id).child(view.card_header_desc(
        icon,
        entry.label,
        entry.description,
        actions,
    ))
}

fn show_workers_extra(view: &View<'_>, keywords: &str) -> bool {
    if !view.search.searching() {
        return true;
    }
    view.search
        .terms
        .iter()
        .all(|term| keywords.contains(term.as_str()))
}

fn format_expiry(raw: &str) -> &str {
    let trimmed = raw.trim();
    trimmed.split('T').next().unwrap_or(trimmed)
}

fn disabled_field(
    view: &View<'_>,
    id: &str,
    title: &str,
    value: &str,
    placeholder: &str,
) -> Element {
    let input = text_field(
        view.ctx.ui,
        id,
        FieldProps {
            value: Some(value),
            placeholder,
            size: 12.5,
            lines: 1..=1,
            ..FieldProps::default()
        },
        view.tokens,
    )
    .with_label(title)
    .with_disabled(true);
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .h(30.0)
                .px(10.0)
                .min_w(0.0)
                .grow(1.0)
                .shrink(1.0)
                .align(Align::Center),
        )
        .with_background(view.tokens.bg_elevated)
        .with_border(Border::new(1.0, view.tokens.border_subtle))
        .with_radius(7.0)
        .with_effects(0.6, 0.0, 0.0)
        .child(input)
}

fn github_token_row(view: &View<'_>, token: &WorkerGithubTokenView) -> Element {
    let tokens = view.tokens;
    let owner = &token.owner;
    let (badge_tone, badge_text) = match token.status {
        WorkerGithubTokenStatus::Valid => (Tone::Success, "Valid"),
        WorkerGithubTokenStatus::Expired => (Tone::Danger, "Expired"),
        WorkerGithubTokenStatus::Invalid => (Tone::Danger, "Invalid"),
        WorkerGithubTokenStatus::Unchecked | WorkerGithubTokenStatus::Unknown => {
            (Tone::Neutral, "Unchecked")
        }
    };
    let mut left = wrapping_row(8.0)
        .child(label(owner, 12.5, FontWeight::SemiBold, tokens.text_strong).ellipsis())
        .child(
            view.status_badge(badge_tone, badge_text)
                .with_test_id(format!("worker-github-token-status-{owner}")),
        );
    if let Some(exp) = token
        .expires_at
        .as_deref()
        .map(format_expiry)
        .filter(|s| !s.is_empty())
    {
        left = left.child(
            label(
                format!("Expires {exp}"),
                11.5,
                FontWeight::Regular,
                tokens.text_muted,
            )
            .ellipsis()
            .with_test_id(format!("worker-github-token-expiry-{owner}")),
        );
    }
    let delete_cmd = WorkerCommand::DeleteGithubToken {
        owner: owner.clone(),
    };
    let deleting = view.state.is_loading(delete_cmd.clone());
    let remove_btn = if deleting {
        view.disabled_button_sized(
            &format!("worker-github-token-remove-{owner}"),
            "Removing…",
            ButtonVariant::Secondary,
            BtnSize::Xs,
            true,
        )
    } else {
        view.card_button_xs(
            &format!("worker-github-token-remove-{owner}"),
            "Remove",
            ButtonVariant::Secondary,
            None,
            run(delete_cmd),
        )
    };
    let replace_btn = view.card_button_xs(
        &format!("worker-github-token-replace-{owner}"),
        "Replace",
        ButtonVariant::Secondary,
        None,
        UiAction::InputChanged {
            id: field::GITHUB_TOKEN_OWNER.to_string(),
            text: owner.clone(),
        },
    );
    let mut header = split_wrapping_row(8.0)
        .child(left)
        .child(wrapping_row(6.0).child(replace_btn).child(remove_btn));
    header.style.flex_shrink = 0.0;

    let mut block = column(6.0)
        .with_test_id(format!("worker-github-token-row-{owner}"))
        .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0))
        .child(header);

    if matches!(
        token.status,
        WorkerGithubTokenStatus::Expired | WorkerGithubTokenStatus::Invalid
    ) {
        let notice = if token.status == WorkerGithubTokenStatus::Expired {
            "This token has expired. Replace it so workers can clone and push."
        } else {
            "This token is invalid. Replace it so workers can clone and push."
        };
        block = block.child(
            view.banner_simple(Tone::Warning, notice, None)
                .with_test_id(format!("worker-github-token-status-warning-{owner}")),
        );
    }
    if !token.inaccessible_repos.is_empty() {
        let repos = token.inaccessible_repos.join(", ");
        let msg = format!("Can't open {repos}. Add it to the token on GitHub.");
        block = block.child(
            view.banner_simple(Tone::Warning, &msg, None)
                .with_test_id(format!("worker-github-token-inaccessible-{owner}")),
        );
    }
    block
}

fn github_tokens(view: &View<'_>) -> Element {
    let state = view.state;
    let draft = &state.features.settings.draft;
    let create_btn = view.card_button_xs(
        "workers-github-create-token",
        "Create token on GitHub",
        ButtonVariant::Secondary,
        Some(IconKind::ExternalLink),
        UiAction::Native(NativeAction::OpenExternal(
            CREATE_GITHUB_TOKEN_URL.to_string(),
        )),
    );
    let mut card = view.card("workers-github-tokens").child(
        view.card_header_desc(
            IconKind::KeyRound,
            "GitHub access for workers",
            "Every paired worker uses these tokens to clone and push.",
            vec![create_btn],
        ),
    );
    if let Some(error) = draft
        .github_token_error
        .as_deref()
        .or_else(|| state.load_error(WorkerCommand::ListGithubTokens {}))
    {
        card = card.child(view.error(error));
    }

    let saved = &state.features.settings.worker_github_tokens;
    if !saved.is_empty() {
        let mut list = column(8.0).with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0));
        for (idx, token) in saved.iter().enumerate() {
            if idx > 0 {
                list = list.child(divider(view.tokens));
            }
            list = list.child(github_token_row(view, token));
        }
        card = card.child(list).child(divider(view.tokens));
    }

    let owner_val = state.field_text(field::GITHUB_TOKEN_OWNER).trim().to_string();
    let token_val = state.field_text(field::GITHUB_TOKEN_VALUE).trim().to_string();
    let saving = state.is_loading(WorkerCommand::UpsertGithubToken {
        body: UpsertWorkerGithubTokenReq::default(),
    });
    let save_cmd = (!token_val.is_empty()).then(|| {
        run(WorkerCommand::UpsertGithubToken {
            body: UpsertWorkerGithubTokenReq {
                owner: (!owner_val.is_empty()).then_some(owner_val.clone()),
                token: token_val.clone(),
            },
        })
    });
    let shown = draft
        .revealed
        .iter()
        .any(|revealed| revealed == field::GITHUB_TOKEN_VALUE);
    let secrecy = if shown {
        Secrecy::Private
    } else {
        Secrecy::Masked
    };
    let verb = if shown { "Hide" } else { "Show" };
    let mut token_field = Field::new(field::GITHUB_TOKEN_VALUE, "GitHub token", "Paste token")
        .secrecy(secrecy);
    if let Some(action) = save_cmd.clone() {
        token_field = token_field.submit(action);
    }
    let save_btn = if saving {
        view.disabled_button_sized(
            "worker-github-token-save",
            "Saving…",
            ButtonVariant::Primary,
            BtnSize::Sm,
            false,
        )
    } else if let Some(action) = save_cmd {
        view.btn_sized(
            "worker-github-token-save",
            "Save",
            ButtonVariant::Primary,
            BtnSize::Sm,
            None,
            action,
            false,
        )
    } else {
        view.disabled_button_sized(
            "worker-github-token-save",
            "Save",
            ButtonVariant::Primary,
            BtnSize::Sm,
            false,
        )
    };
    let reveal_btn = view.surface_icon_button(
        "reveal-worker-github-token",
        &format!("{verb} GitHub token"),
        if shown { IconKind::EyeOff } else { IconKind::Eye },
        SettingsAction::ToggleReveal(field::GITHUB_TOKEN_VALUE.to_string()),
    );
    let owner_input = view.field(Field::new(
        field::GITHUB_TOKEN_OWNER,
        "Owner",
        "Owner (optional)",
    ));
    let add_row = if view.ctx.is_compact() {
        column(6.0)
            .with_test_id("workers-github-token-add-row")
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .gap(6.0)
                    .min_w(0.0)
                    .shrink(0.0),
            )
            .child(
                row(0.0)
                    .with_style(LayoutStyle::row().w_full().min_w(0.0).shrink(0.0))
                    .child(owner_input),
            )
            .child(
                row(6.0)
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .gap(6.0)
                            .align(Align::Center)
                            .min_w(0.0)
                            .shrink(0.0),
                    )
                    .child(view.field(token_field))
                    .child(reveal_btn)
                    .child(save_btn),
            )
    } else {
        row(6.0)
            .with_test_id("workers-github-token-add-row")
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(6.0)
                    .align(Align::Center)
                    .min_w(0.0)
                    .shrink(0.0),
            )
            .child(
                row(0.0)
                    .with_style(
                        LayoutStyle::row()
                            .w(150.0)
                            .min_w(0.0)
                            .max_w_full()
                            .shrink(0.0),
                    )
                    .child(owner_input),
            )
            .child(view.field(token_field))
            .child(reveal_btn)
            .child(save_btn)
    };

    card.child(add_row)
}

fn projects_folders(view: &View<'_>) -> Element {
    let state = view.state;
    let tokens = view.tokens;
    let mut card = view.card("workers-projects-folders").child(
        view.card_header_desc(
            IconKind::Folder,
            "Projects folders",
            "Default folder where Roger clones repositories on this Mac and each paired worker.",
            Vec::new(),
        ),
    );

    let local_value = state.settings_field(field::PROJECTS_ROOT).trim().to_string();
    let local_save_action: UiAction =
        SettingsAction::Patch(serde_json::json!({ "projects_root": local_value })).into();
    let local_row = column(6.0)
        .with_test_id("workers-projects-folder-local")
        .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0))
        .child(label(
            "This Mac",
            12.5,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(
            row(6.0)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(6.0)
                        .align(Align::Center)
                        .min_w(0.0)
                        .shrink(0.0),
                )
                .child(view.field(
                    Field::new(
                        field::PROJECTS_ROOT,
                        "This Mac projects folder",
                        DEFAULT_LOCAL_PROJECTS_ROOT,
                    )
                    .submit(local_save_action.clone()),
                ))
                .child(view.card_button(
                    "workers-projects-folder-local-browse",
                    "Browse",
                    ButtonVariant::Secondary,
                    Some(IconKind::FolderOpen),
                    UiAction::Native(NativeAction::PickDirectory),
                ))
                .child(view.btn_sized(
                    "workers-projects-folder-local-save",
                    "Save",
                    ButtonVariant::Primary,
                    BtnSize::Sm,
                    None,
                    local_save_action,
                    false,
                )),
        );
    card = card.child(local_row);

    for w in &state.workers {
        let id = &w.id;
        let field_id = field::worker_projects_root(id);
        let current = w
            .capabilities
            .projects_root
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_WORKER_PROJECTS_ROOT);
        let value = state
            .typed_text(&field_id)
            .unwrap_or(current)
            .to_string();
        let trimmed = value.trim().to_string();
        let online = w.status == WorkerNodeStatus::Online;
        let cloned_count = w.capabilities.repo_paths.len();
        let cloned_label = if cloned_count == 1 {
            "1 repo cloned".to_string()
        } else {
            format!("{cloned_count} repos cloned")
        };
        let saving = state.is_loading(WorkerCommand::SetProjectsRoot {
            id: id.clone(),
            body: SetWorkerProjectsRootReq {
                projects_root: String::new(),
            },
        });
        let save_cmd = WorkerCommand::SetProjectsRoot {
            id: id.clone(),
            body: SetWorkerProjectsRootReq {
                projects_root: trimmed.clone(),
            },
        };
        let field_label = format!("{} projects folder", w.name);
        let input_el = if online {
            let mut f = Field::new(&field_id, &field_label, DEFAULT_WORKER_PROJECTS_ROOT)
                .value(value);
            if !trimmed.is_empty() && !saving {
                f = f.submit(run(save_cmd.clone()));
            }
            view.field(f)
        } else {
            disabled_field(
                view,
                &field_id,
                &field_label,
                &value,
                DEFAULT_WORKER_PROJECTS_ROOT,
            )
        };
        let save_btn = if !online || trimmed.is_empty() || saving {
            view.disabled_button_sized(
                &format!("worker-projects-folder-save-{id}"),
                if saving { "Saving…" } else { "Save" },
                ButtonVariant::Primary,
                BtnSize::Sm,
                false,
            )
        } else {
            view.btn_sized(
                &format!("worker-projects-folder-save-{id}"),
                "Save",
                ButtonVariant::Primary,
                BtnSize::Sm,
                None,
                run(save_cmd),
                false,
            )
        };
        let mut worker_block = column(6.0)
            .with_test_id(format!("workers-projects-folder-{id}"))
            .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0))
            .child(
                row(8.0)
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .gap(8.0)
                            .align(Align::Center)
                            .min_w(0.0)
                            .shrink(0.0),
                    )
                    .child(
                        label(&w.name, 12.5, FontWeight::SemiBold, tokens.text_strong).ellipsis(),
                    )
                    .child(
                        label(
                            cloned_label.clone(),
                            11.5,
                            FontWeight::Regular,
                            tokens.text_muted,
                        )
                        .with_style(LayoutStyle::default().shrink(0.0))
                        .with_test_id(format!("worker-projects-repos-count-{id}"))
                        .with_label(cloned_label),
                    ),
            )
            .child(
                row(6.0)
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .gap(6.0)
                            .align(Align::Center)
                            .min_w(0.0)
                            .shrink(0.0),
                    )
                    .child(input_el)
                    .child(save_btn),
            );
        if !online {
            worker_block = worker_block.child(
                paragraph(
                    "Offline. You can change this when it is back.",
                    11.5,
                    tokens.text_muted,
                    1.4,
                )
                .with_test_id(format!("worker-projects-offline-{id}")),
            );
        }
        card = card.child(divider(tokens)).child(worker_block);
    }

    card
}

fn routing(view: &View<'_>) -> Element {
    let mode = view
        .state
        .settings
        .as_ref()
        .map(|s| s.node_routing_mode)
        .unwrap_or_default();
    let active = mode.as_str();
    let options = [
        ("Balanced", "balanced"),
        ("Prefer workers", "prefer_workers"),
        ("Local first", "local_first"),
    ]
    .map(|(label, value)| {
        let patch = serde_json::json!({ "node_routing_mode": value });
        (label, value, SettingsAction::Patch(patch).into())
    });
    let description = match mode {
        NodeRoutingMode::Balanced => {
            "Spreads new Auto threads evenly across this Mac and online workers by slot usage and live CPU/RAM/GPU load, keeping light headroom on this Mac."
        }
        NodeRoutingMode::PreferWorkers => {
            "Routes eligible Auto threads to idle paired workers first, using this Mac once workers are busy or offline."
        }
        NodeRoutingMode::LocalFirst => {
            "Runs Auto threads on this Mac first and overflows to paired workers only when local caps or load are reached."
        }
    };
    let evaluating = view.state.is_loading(WorkerCommand::EvaluateRouting {});
    let suggest_btn = if evaluating {
        view.disabled_button_sized(
            "workers-suggest-routing",
            "Evaluating…",
            ButtonVariant::Secondary,
            BtnSize::Sm,
            true,
        )
    } else if view.state.workers.is_empty() {
        view.disabled_button_sized(
            "workers-suggest-routing",
            "Suggest defaults",
            ButtonVariant::Secondary,
            BtnSize::Sm,
            true,
        )
    } else {
        view.card_button(
            "workers-suggest-routing",
            "Suggest defaults",
            ButtonVariant::Secondary,
            None,
            run(WorkerCommand::EvaluateRouting {}),
        )
    };
    let instructions = column(6.0)
        .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0))
        .child(view.setting_custom(
            "Routing instructions",
            "Tell Roger which tasks belong on which machine (e.g. GPU or OS rules). Used by the dispatcher alongside live worker status.",
            suggest_btn,
            true,
        ))
        .child(
            row(0.0)
                .with_style(LayoutStyle::row().w_full().shrink(0.0))
                .child(view.field(
                    Field::new(
                        field::NODE_ROUTING_INSTRUCTIONS,
                        "Routing instructions",
                        "e.g. Whenever my Linux/Omarchy machine is online, route GPU rendering and 3D asset work there because it has the fastest GPU.",
                    )
                    .rows(4),
                )),
        );
    let card = heading(view, "workers-routing", IconKind::Layers, Vec::new());
    card.child(view.setting_custom(
        "Auto routing mode",
        description,
        view.segmented_xs("workers-routing-mode", "Node routing", options.into(), &active),
        true,
    ))
    .child(divider(view.tokens))
    .child(instructions)
}

fn hub_update_badge(update: &HubUpdateStatus) -> Option<(Tone, &'static str)> {
    match update.state {
        HubUpdateState::Building => Some((Tone::Accent, "Building…")),
        HubUpdateState::Rehearsing => Some((Tone::Accent, "Testing build…")),
        HubUpdateState::Restarting => Some((Tone::Accent, "Restarting…")),
        HubUpdateState::NeedsApproval => Some((Tone::Warning, "Update needs OK")),
        HubUpdateState::WaitingForIdle => Some((Tone::Warning, "Waiting for idle")),
        HubUpdateState::Failed => Some((Tone::Danger, "Update failed")),
        HubUpdateState::RolledBack => Some((Tone::Danger, "Rolled back")),
        HubUpdateState::Offline => Some((Tone::Warning, "Can't reach GitHub")),
        _ => None,
    }
}

fn hub(view: &View<'_>) -> Element {
    let state = view.state;
    let tokens = view.tokens;
    let hub = &state.features.settings.hub;
    let draft = &state.features.settings.draft;
    let demo = state.connection.is_demo();
    let expanded = draft.expanded_workers.contains(HUB_EXPAND_ID);

    let (status_tone, status_text) = if demo {
        (HubStatusTone::Neutral, "Not connected".to_string())
    } else {
        hub.status_line(state.now_ms)
    };
    let badge_tone = match status_tone {
        HubStatusTone::Neutral => Tone::Neutral,
        HubStatusTone::Success => Tone::Success,
        HubStatusTone::Warning => Tone::Warning,
        HubStatusTone::Danger => Tone::Danger,
    };

    let is_this_hub = state.this_machine.hub;
    let hub_no_project_work = if is_this_hub {
        state
            .settings
            .as_ref()
            .is_some_and(|s| s.local_no_project_work)
    } else {
        hub.no_project_work
    };
    let hub_name = if is_this_hub {
        state.this_machine.name.trim()
    } else {
        hub.hub_name.as_deref().map(str::trim).unwrap_or("")
    };
    let hub_title = if hub_name.is_empty() { "Hub" } else { hub_name };
    let hub_display = if hub_name.is_empty() {
        "the hub".to_string()
    } else {
        format!("{hub_name} (the hub)")
    };
    let hub_toggle_label = "Machine actions only (no project work)";
    let hub_toggle_cmd = HubCommand::SetProjectWork {
        no_project_work: !hub_no_project_work,
    };
    let hub_toggle_disabled = if is_this_hub {
        demo || state.hub_transfer_locked() || state.is_loading(hub_toggle_cmd.clone())
    } else {
        demo || !hub.connected
            || hub.is_unreachable()
            || state.hub_transfer_locked()
            || state.is_loading(hub_toggle_cmd.clone())
    };
    let hub_toggle_desc = if !is_this_hub && !hub.connected {
        "Connect to a hub to control whether it accepts project work.".to_string()
    } else if !is_this_hub && hub.is_unreachable() {
        format!("{hub_display} is currently unreachable. Reconnect to change this setting.")
    } else {
        format!(
            "Allows terminals, machine actions, and hub coordination on {hub_display} while keeping project threads on workers. A new hub with less than 15 GB of memory starts with this on."
        )
    };
    let mut hub_no_project_work_switch = view
        .switch_small(
            "hub-no-project-work",
            hub_toggle_label,
            hub_no_project_work,
            run(hub_toggle_cmd),
        )
        .with_tooltip(hub_toggle_desc.clone());
    if hub_toggle_disabled {
        hub_no_project_work_switch.action = None;
        hub_no_project_work_switch = hub_no_project_work_switch
            .with_disabled(true)
            .with_focusable(false)
            .with_effects(0.5, 0.0, 0.0);
    }

    let mut badges = Vec::new();
    if !hub_name.is_empty() {
        badges.push(view.status_badge(Tone::Accent, "Hub"));
    }
    if is_this_hub {
        badges.push(view.status_badge(Tone::Neutral, "This Mac"));
    }
    badges.push(
        view.status_badge(badge_tone, status_text.clone())
            .with_role(Role::Status)
            .with_test_id("hub-status")
            .with_label(status_text.clone()),
    );
    if hub_no_project_work {
        badges.push(
            view.status_badge(Tone::Neutral, "Machine actions only")
                .with_test_id("hub-no-project-work-badge"),
        );
    }
    if let Some(update) = &hub.update {
        if let Some((u_tone, u_label)) = hub_update_badge(update) {
            badges.push(view.status_badge(u_tone, u_label));
        }
    }

    let toggle_id = "hub-toggle";
    let toggle_hovered = view.ctx.ui.is_hovered(toggle_id);
    let toggle_focused = view.ctx.ui.is_focused(toggle_id);
    let chevron = if expanded {
        IconKind::ChevronDown
    } else {
        IconKind::ChevronRight
    };
    let toggle_btn = Element::row(Role::Button)
        .with_test_id(toggle_id)
        .with_label(format!(
            "{} {hub_title}",
            if expanded { "Collapse" } else { "Expand" }
        ))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_action(SettingsAction::ToggleWorkerExpanded(HUB_EXPAND_ID.to_string()).into())
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(8.0)
                .padding(Edges::xy(4.0, 3.0))
                .align(Align::Center),
        )
        .with_background(if toggle_hovered {
            tokens.bg_surface_hover
        } else {
            roger_core::Color::TRANSPARENT
        })
        .with_border(if toggle_focused {
            Border::new(1.0, tokens.accent_color)
        } else {
            Border::new(1.0, roger_core::Color::TRANSPARENT)
        })
        .with_radius(tokens.radius_sm)
        .child(Element::icon(chevron, tokens.text_muted, 14.0))
        .child(
            wrapping_row(6.0)
                .with_style(
                    LayoutStyle::row()
                        .grow(1.0)
                        .shrink(1.0)
                        .min_w(0.0)
                        .gap(6.0)
                        .align(Align::Center)
                        .wrapping(),
                )
                .child(
                    label(hub_title, 13.5, FontWeight::SemiBold, tokens.text_strong).ellipsis(),
                )
                .children(badges),
        );

    let quick_controls = row(6.0)
        .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0))
        .child(label(
            "Machine actions only",
            11.5,
            FontWeight::Medium,
            tokens.text_secondary,
        ))
        .child(hub_no_project_work_switch);

    let mut header_row = split_wrapping_row(10.0)
        .child(toggle_btn)
        .child(quick_controls);
    header_row.style = header_row.style.w_full().align(Align::Center).shrink(0.0);

    let mut card = view
        .card("workers-hub")
        .with_label(hub_title.to_string())
        .child(header_row);
    if !expanded {
        return card;
    }

    let entry = super::search::entry("workers-hub");
    let shown = draft
        .revealed
        .iter()
        .any(|revealed| revealed == field::HUB_TOKEN);
    let secrecy = if shown {
        Secrecy::Private
    } else {
        Secrecy::Masked
    };
    let verb = if shown { "Hide" } else { "Show" };
    let token_placeholder = if hub.has_saved_token {
        "Saved on this computer"
    } else {
        "Hub token or pairing code"
    };
    let token_control = row(6.0)
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(6.0)
                .align(Align::Center),
        )
        .child(
            view.field(
                Field::new(field::HUB_TOKEN, "Hub token", token_placeholder)
                    .secrecy(secrecy)
                    .submit(UiAction::Custom(HUB_ACTION_CONNECT.to_string())),
            ),
        )
        .child(view.surface_icon_button(
            "reveal-hub-token",
            &format!("{verb} hub token"),
            if shown { IconKind::EyeOff } else { IconKind::Eye },
            SettingsAction::ToggleReveal(field::HUB_TOKEN.to_string()),
        ));

    let busy = hub.busy.is_some();
    let test_btn = if demo || busy || state.hub_transfer_locked() {
        view.disabled_button_sized(
            "hub-test",
            if hub.busy == Some(HubBusy::Testing) {
                "Testing…"
            } else {
                "Test connection"
            },
            ButtonVariant::Secondary,
            BtnSize::Sm,
            true,
        )
    } else {
        view.card_button(
            "hub-test",
            "Test connection",
            ButtonVariant::Secondary,
            None,
            UiAction::Custom(HUB_ACTION_TEST.to_string()),
        )
    };

    let sync_healthy = hub.sync_status.as_ref().is_none_or(|sync| {
        matches!(
            sync.state,
            SyncState::UpToDate | SyncState::Syncing | SyncState::Connecting
        )
    });
    let connect_disabled = demo
        || busy
        || state.hub_transfer_locked()
        || (hub.connected
            && matches!(hub.status, HubStatus::Connected { .. })
            && sync_healthy
            && !hub.sync_unsupported
            && state.field_text(field::HUB_TOKEN).trim().is_empty());
    let connect_btn = if connect_disabled {
        view.disabled_button_sized(
            "hub-connect",
            if hub.busy == Some(HubBusy::Connecting) {
                "Connecting…"
            } else {
                "Connect"
            },
            ButtonVariant::Primary,
            BtnSize::Sm,
            false,
        )
    } else {
        view.btn_sized(
            "hub-connect",
            "Connect",
            ButtonVariant::Primary,
            BtnSize::Sm,
            None,
            UiAction::Custom(HUB_ACTION_CONNECT.to_string()),
            false,
        )
    };

    let disconnect_btn = if demo || !hub.connected {
        view.disabled_button_sized(
            "hub-disconnect",
            "Disconnect",
            ButtonVariant::Secondary,
            BtnSize::Sm,
            true,
        )
    } else {
        view.card_button(
            "hub-disconnect",
            "Disconnect",
            ButtonVariant::Secondary,
            None,
            UiAction::Custom(HUB_ACTION_DISCONNECT.to_string()),
        )
    };

    let actions = wrapping_row(6.0)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(6.0)
                .align(Align::Center)
                .justify(Justify::End)
                .wrapping()
                .min_w(0.0)
                .shrink(0.0),
        )
        .child(test_btn)
        .child(connect_btn)
        .child(disconnect_btn);

    let open_terminal_btn = if demo {
        view.disabled_button_sized(
            "workers-hub-open-terminal",
            "Open terminal",
            ButtonVariant::Secondary,
            BtnSize::Sm,
            true,
        )
    } else {
        view.card_button(
            "workers-hub-open-terminal",
            "Open terminal",
            ButtonVariant::Secondary,
            Some(IconKind::Terminal),
            CardsAction::OpenTerminalForTarget(TerminalTarget::Local),
        )
    };

    let mut desc_bar = split_wrapping_row(8.0)
        .child(fill(0.0).child(paragraph(
            entry.description,
            12.0,
            tokens.text_secondary,
            1.45,
        )))
        .child(open_terminal_btn);
    desc_bar.style = desc_bar.style.w_full().align(Align::Center).shrink(0.0);

    card = card
        .child(divider(tokens))
        .child(desc_bar)
        .child(
            column(8.0)
                .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
                .child(view.form_row(
                    "Address",
                    view.field(
                        Field::new(field::HUB_ADDRESS, "Hub address", "http://100.x.y.z:47821")
                            .submit(UiAction::Custom(HUB_ACTION_CONNECT.to_string())),
                    ),
                ))
                .child(view.form_row("Token", token_control)),
        );
    if !demo && hub.connected {
        if let Some(ver) = hub.version.as_deref().and_then(format_version) {
            let text = match hub
                .commit
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(commit) => format!("Hub {ver} · {}", short_hash(commit, 7)),
                None => format!("Hub {ver}"),
            };
            card = card.child(
                row(6.0)
                    .with_test_id("hub-build-info")
                    .with_label(text.clone())
                    .child(view.mono(&text)),
            );
        }
    }
    card = card.child(actions);
    if let Some(update) = &state.features.settings.hub.update {
        card = card.child(divider(tokens)).children(hub_update(view, update));
    }
    card = card
        .child(divider(tokens))
        .child(paragraph(
            &hub_toggle_desc,
            11.5,
            tokens.text_secondary,
            1.4,
        ));
    if state.machine_role() == MachineRole::Hub && state.this_machine.can_stop_hub {
        let stopping = state.is_loading(HubCommand::StopSetup {});
        let stop_btn = if stopping || state.hub_transfer_locked() {
            view.disabled_button_sized(
                "hub-stop-setup",
                if stopping {
                    "Stopping…"
                } else {
                    "Stop being a hub"
                },
                ButtonVariant::Secondary,
                BtnSize::Sm,
                true,
            )
        } else {
            view.card_button(
                "hub-stop-setup",
                "Stop being a hub",
                ButtonVariant::Secondary,
                None,
                UiAction::Custom(HUB_ACTION_STOP_SETUP.to_string()),
            )
        };
        let mut stop_block = column(6.0)
            .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0))
            .child(view.setting_custom(
                "Stop being a hub",
                "Turn off hub mode on this machine.",
                stop_btn,
                true,
            ));
        if let Some(error) = &hub.stop_error {
            stop_block = stop_block.child(view.error(error).with_test_id("hub-stop-error"));
        }
        card = card.child(divider(tokens)).child(stop_block);
    }
    card.children(super::phone::section(view))
        .children(super::devices::section(view))
        .children(super::transfer::section(view))
}

fn client_machine(view: &View<'_>) -> Element {
    let state = view.state;
    let tokens = view.tokens;
    let demo = state.connection.is_demo();
    let expanded = state
        .features
        .settings
        .draft
        .expanded_workers
        .contains(CLIENT_EXPAND_ID);
    let raw_name = state.this_machine.name.trim();
    let title = if raw_name.is_empty() {
        "This Mac"
    } else {
        raw_name
    };
    let local_no_project_work = state
        .settings
        .as_ref()
        .is_some_and(|s| s.local_no_project_work);
    let local_label = "This Mac: machine actions only (no project work)";
    let local_action: UiAction = SettingsAction::Patch(serde_json::json!({
        "local_no_project_work": !local_no_project_work
    }))
    .into();
    let local_switch = view
        .switch_small(
            "local-no-project-work",
            local_label,
            local_no_project_work,
            local_action,
        )
        .with_tooltip(
            "Allows terminals and machine actions on this Mac without routing project threads here.",
        );

    let mut badges = Vec::new();
    badges.push(view.status_badge(
        Tone::Neutral,
        if raw_name.is_empty() {
            "Client"
        } else {
            "This Mac"
        },
    ));
    badges.push(
        view.status_badge(
            if demo { Tone::Neutral } else { Tone::Success },
            if demo { "Demo" } else { "Online" },
        )
        .with_test_id("client-machine-status"),
    );
    if local_no_project_work {
        badges.push(
            view.status_badge(Tone::Neutral, "Machine actions only")
                .with_test_id("client-no-project-work-badge"),
        );
    }

    let toggle_id = "client-machine-toggle";
    let toggle_hovered = view.ctx.ui.is_hovered(toggle_id);
    let toggle_focused = view.ctx.ui.is_focused(toggle_id);
    let chevron = if expanded {
        IconKind::ChevronDown
    } else {
        IconKind::ChevronRight
    };
    let toggle_btn = Element::row(Role::Button)
        .with_test_id(toggle_id)
        .with_label(format!(
            "{} {title}",
            if expanded { "Collapse" } else { "Expand" }
        ))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_action(SettingsAction::ToggleWorkerExpanded(CLIENT_EXPAND_ID.to_string()).into())
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(8.0)
                .padding(Edges::xy(4.0, 3.0))
                .align(Align::Center),
        )
        .with_background(if toggle_hovered {
            tokens.bg_surface_hover
        } else {
            roger_core::Color::TRANSPARENT
        })
        .with_border(if toggle_focused {
            Border::new(1.0, tokens.accent_color)
        } else {
            Border::new(1.0, roger_core::Color::TRANSPARENT)
        })
        .with_radius(tokens.radius_sm)
        .child(Element::icon(chevron, tokens.text_muted, 14.0))
        .child(
            wrapping_row(6.0)
                .with_style(
                    LayoutStyle::row()
                        .grow(1.0)
                        .shrink(1.0)
                        .min_w(0.0)
                        .gap(6.0)
                        .align(Align::Center)
                        .wrapping(),
                )
                .child(label(title, 13.5, FontWeight::SemiBold, tokens.text_strong).ellipsis())
                .children(badges),
        );

    let quick_controls = row(6.0)
        .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0))
        .child(label(
            "Machine actions only",
            11.5,
            FontWeight::Medium,
            tokens.text_secondary,
        ))
        .child(local_switch);

    let mut header_row = split_wrapping_row(10.0)
        .child(toggle_btn)
        .child(quick_controls);
    header_row.style = header_row.style.w_full().align(Align::Center).shrink(0.0);

    let mut card = view
        .card("machine-client")
        .with_label(title.to_string())
        .child(header_row);
    if !expanded {
        return card;
    }

    let open_terminal_btn = if demo {
        view.disabled_button_sized(
            "client-open-terminal",
            "Open terminal",
            ButtonVariant::Secondary,
            BtnSize::Sm,
            true,
        )
    } else {
        view.card_button(
            "client-open-terminal",
            "Open terminal",
            ButtonVariant::Secondary,
            Some(IconKind::Terminal),
            CardsAction::OpenTerminalForTarget(TerminalTarget::Local),
        )
    };
    let mut actions_bar = split_wrapping_row(8.0)
        .child(fill(0.0).child(paragraph(
            "This desktop client. Toggle “Machine actions only” to allow terminals and machine actions on this Mac without routing project threads here.",
            12.0,
            tokens.text_secondary,
            1.45,
        )))
        .child(open_terminal_btn);
    actions_bar.style = actions_bar.style.w_full().align(Align::Center).shrink(0.0);

    card = card.child(divider(tokens)).child(actions_bar);
    if !demo {
        if let Some(ver) = format_version(&state.this_machine.version) {
            let text = match state
                .this_machine
                .commit
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(commit) => format!("Roger {ver} · {}", short_hash(commit, 7)),
                None => format!("Roger {ver}"),
            };
            card = card.child(
                row(6.0)
                    .with_test_id("client-build-info")
                    .with_label(text.clone())
                    .child(view.mono(&text)),
            );
        }
    }
    card
}

fn hub_update(view: &View<'_>, update: &HubUpdateStatus) -> [Element; 2] {
    let tokens = view.tokens;
    let locked = view.state.hub_transfer_locked();
    let said = |text: &Option<String>| {
        text.as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let running = said(&update.running_commit);
    let target = said(&update.target_commit);
    let newer = target.as_deref().filter(|target| {
        running.as_deref().is_none_or(|running| {
            !target.starts_with(running) && !running.starts_with(target)
        })
    });
    let check = Some(("Check now", HubUpdateAction::Check));
    let update_now = Some(("Update now", HubUpdateAction::UpdateNow));
    let retry = Some(("Retry", HubUpdateAction::Retry));
    let check_or_update = if newer.is_some() { update_now } else { check };
    let detail = said(&update.detail);
    let error = said(&update.error).or_else(|| detail.clone());
    let (color, state_text, note, action) = match update.state {
        HubUpdateState::UpToDate => match newer {
            Some(newer) => (
                tokens.warning,
                format!("Behind main ({})", short_hash(newer, 7)),
                detail,
                check_or_update,
            ),
            None => (tokens.success, "Up to date with main".to_string(), detail, check),
        },
        HubUpdateState::Building => (
            tokens.accent_text,
            match &target {
                Some(target) => format!("Building {}", short_hash(target, 7)),
                None => "Building the new version".to_string(),
            },
            detail,
            None,
        ),
        HubUpdateState::Rehearsing => (
            tokens.accent_text,
            "Testing the new build".to_string(),
            detail,
            None,
        ),
        HubUpdateState::NeedsApproval => (
            tokens.warning,
            "Needs your OK".to_string(),
            Some(
                "This update changes the sync tables, so Macs stop syncing until Roger.app is updated on them."
                    .to_string(),
            ),
            update_now,
        ),
        HubUpdateState::WaitingForIdle => (
            tokens.warning,
            "Waiting for work to finish".to_string(),
            detail,
            update_now,
        ),
        HubUpdateState::Restarting => (
            tokens.accent_text,
            "Restarting".to_string(),
            detail,
            None,
        ),
        HubUpdateState::Failed => (tokens.danger, "Update failed".to_string(), error, retry),
        HubUpdateState::RolledBack => (
            tokens.danger,
            "Went back to the previous build".to_string(),
            error,
            retry,
        ),
        HubUpdateState::Offline => (
            tokens.warning,
            "Can't reach GitHub".to_string(),
            detail,
            check_or_update,
        ),
        HubUpdateState::CustomBuild => (
            tokens.text_muted,
            "Custom build, not updated automatically".to_string(),
            detail,
            check_or_update,
        ),
        HubUpdateState::Unsupported => (
            tokens.text_muted,
            "Can't update itself".to_string(),
            detail,
            None,
        ),
        HubUpdateState::Unknown => (
            tokens.text_muted,
            "Update status unknown".to_string(),
            detail,
            check,
        ),
    };
    let text = match &running {
        Some(running) => format!("Running {} · {state_text}", short_hash(running, 7)),
        None => state_text,
    };
    let mut lines = fill(2.0).child(
        paragraph(&text, 12.0, tokens.text_primary, 1.4)
            .with_role(Role::Status)
            .with_test_id("hub-update-state")
            .with_label(text.clone()),
    );
    if let Some(note) = note {
        lines = lines.child(
            paragraph(&note, 11.5, tokens.text_secondary, 1.4)
                .with_test_id("hub-update-note")
                .with_label(note.clone()),
        );
    }
    let mut status = Element::row(Role::Region)
        .with_test_id("hub-update")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .py(4.0)
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(7.0).h(7.0).shrink(0.0))
                .with_background(color)
                .with_radius(3.5),
        )
        .child(lines);
    if let Some((name, action)) = action {
        let command = HubCommand::Update { action };
        let id = "hub-update-action";
        status = status.child(if locked || view.state.is_loading(command.clone()) {
            view.disabled_button_sized(id, name, ButtonVariant::Secondary, BtnSize::Sm, true)
        } else {
            view.card_button(id, name, ButtonVariant::Secondary, None, run(command))
        });
    }
    let follow_main = HubCommand::FollowMain {
        follow_main: !update.follow_main,
    };
    let mut switch = view.switch_small(
        "hub-follow-main",
        "Follow main",
        update.follow_main,
        run(follow_main),
    );
    if locked {
        switch.action = None;
        switch = switch
            .with_disabled(true)
            .with_focusable(false)
            .with_effects(0.5, 0.0, 0.0);
    }
    let follow = view.setting_custom(
        "Follow main",
        "The hub updates itself when main gets new commits, and its workers follow.",
        switch,
        true,
    );
    [status, follow]
}

fn pair(view: &View<'_>) -> Element {
    let draft = &view.state.features.settings.draft;
    let mut card = heading(view, "workers-pair", IconKind::Plus, Vec::new());
    if let Some(error) = &draft.pair_error {
        card = card.child(view.form_error("worker-pair", error));
    }
    let input = |id, name, placeholder| {
        view.form_row(
            name,
            view.field(Field::new(id, name, placeholder).submit(SettingsAction::PairWorker)),
        )
    };
    let shown = draft
        .revealed
        .iter()
        .any(|revealed| revealed == field::WORKER_TOKEN);
    let secrecy = if shown {
        Secrecy::Private
    } else {
        Secrecy::Masked
    };
    let verb = if shown { "Hide" } else { "Show" };
    let token_control = row(6.0)
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(6.0)
                .align(Align::Center),
        )
        .child(
            view.field(
                Field::new(
                    field::WORKER_TOKEN,
                    "Pairing token",
                    "Paste token from worker init",
                )
                .secrecy(secrecy)
                .submit(SettingsAction::PairWorker),
            ),
        )
        .child(view.surface_icon_button(
            "reveal-worker-token",
            &format!("{verb} worker pairing token"),
            if shown { IconKind::EyeOff } else { IconKind::Eye },
            SettingsAction::ToggleReveal(field::WORKER_TOKEN.to_string()),
        ));
    let auto_sync = !draft.pair_without_sync;
    let pairing = view.state.is_loading(WorkerCommand::Pair {
        body: WorkerPairReq::default(),
    });
    card.child(
        column(8.0)
            .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
            .child(input(field::WORKER_NAME, "Name", "Mac Mini"))
            .child(input(
                field::WORKER_URL,
                "Tailscale URL",
                "http://100.x.y.z:47822",
            ))
            .child(view.form_row("Pairing token", token_control)),
    )
    .child(view.checkbox(
        "worker-pair-autosync",
        "Auto-sync MCP servers & configs after pairing",
        auto_sync,
        SettingsAction::SetPairAutoSync(!auto_sync),
    ))
    .child(row(0.0).child(fill(0.0)).child(if view.state.hub_transfer_locked() {
        view.disabled_button_sized(
            "worker-pair",
            "Pair worker",
            ButtonVariant::Primary,
            BtnSize::Md,
            false,
        )
    } else {
        view.submit_button_icon(
            "worker-pair",
            "Pair worker",
            "Pairing…",
            Some(IconKind::Plus),
            pairing,
            SettingsAction::PairWorker,
        )
    }))
}

fn install(view: &View<'_>) -> Element {
    let tokens = view.tokens;
    let copy = view
        .button_xs(
            "workers-copy-install",
            "Copy commands",
            ButtonVariant::Ghost,
            Some(IconKind::Copy),
            UiAction::Native(NativeAction::CopyText(INSTALL_SNIPPET.to_string())),
        )
        .with_label("Copy macOS worker install commands");
    let code_box = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(12.0, 10.0))
                .shrink(0.0)
                .clip(),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md)
        .child(Element::text(
            INSTALL_SNIPPET,
            TextStyle {
                font: FontKind::Mono,
                size: 12.0,
                weight: FontWeight::Regular,
                line_height: 1.55,
                color: tokens.text_primary,
                align: TextAlign::Left,
                wrap: true,
            },
        ));
    heading(view, "workers-install", IconKind::Terminal, vec![copy]).child(code_box)
}

fn busy_button(
    view: &View<'_>,
    id: &str,
    text: &str,
    icon: IconKind,
    command: WorkerCommand,
    in_card: bool,
) -> Element {
    let held = command.is_locked_by_transfer(view.state);
    if held || view.state.is_loading(command.clone()) {
        view.disabled_button_sized(id, text, ButtonVariant::Secondary, BtnSize::Sm, in_card)
    } else if in_card {
        view.card_button(id, text, ButtonVariant::Secondary, Some(icon), run(command))
    } else {
        view.button(id, text, ButtonVariant::Secondary, Some(icon), run(command))
    }
}

trait TransferLock {
    fn is_locked_by_transfer(&self, state: &AppState) -> bool;
}

impl TransferLock for WorkerCommand {
    /// why: refreshing only reads; everything else would change a worker while it is being moved.
    fn is_locked_by_transfer(&self, state: &AppState) -> bool {
        !matches!(self, WorkerCommand::List {}) && state.hub_transfer_locked()
    }
}

fn metric(view: &View<'_>, name: &str, value: String) -> Element {
    let tokens = view.tokens;
    row(5.0)
        .with_label(name)
        .with_value(value.clone())
        .with_style(
            LayoutStyle::row()
                .gap(5.0)
                .padding(Edges::xy(8.0, 3.0))
                .align(Align::Center)
                .min_w(0.0)
                .max_w_full()
                .shrink(0.0),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_sm)
        .child(label(name, 11.5, FontWeight::Medium, tokens.text_muted))
        .child(
            label(
                value,
                11.5,
                FontWeight::SemiBold,
                tokens.text_primary,
            )
            .ellipsis(),
        )
}

fn compare_line(view: &View<'_>, who: &str, descriptor: &str) -> Element {
    row(8.0)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(
            label(who, 11.0, FontWeight::SemiBold, view.tokens.text_muted)
                .with_style(LayoutStyle::default().w(44.0).shrink(0.0)),
        )
        .child(fill(0.0).child(view.mono_primary(descriptor)))
}

fn is_offline(worker: &WorkerNodeView) -> bool {
    matches!(
        worker.status,
        WorkerNodeStatus::Offline | WorkerNodeStatus::Unknown
    )
}

fn build_comparison(view: &View<'_>, worker: &WorkerNodeView) -> Option<Element> {
    let tokens = view.tokens;
    let id = &worker.id;
    let needs_compare = !is_offline(worker)
        && (worker.mismatch.is_some()
            || worker.update_available
            || worker.update_status.state != WorkerUpdateState::Idle);
    if needs_compare {
        let tone = if worker.mismatch == Some(WorkerMismatchKind::ProtocolMismatch)
            || worker.update_status.state == WorkerUpdateState::Failed
        {
            Tone::Danger
        } else {
            Tone::Warning
        };
        let worker_desc = format_worker_descriptor(&worker.capabilities, true, true);
        let hub_desc = worker.hub_build.as_ref().map(format_hub_descriptor);
        let accessible_label = match &hub_desc {
            Some(hub) => format!("Worker: {worker_desc} | Hub: {hub}"),
            None => format!("Worker: {worker_desc}"),
        };
        let mut box_el = Element::column(Role::Region)
            .with_test_id(format!("worker-build-compare-{id}"))
            .with_label(accessible_label)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::xy(10.0, 8.0))
                    .gap(4.0)
                    .shrink(0.0),
            )
            .with_background(tone_soft_bg(tone, tokens))
            .with_border(Border::new(1.0, tone_fg(tone, tokens).with_alpha(0.35)))
            .with_radius(tokens.radius_sm)
            .child(compare_line(view, "Worker", &worker_desc));
        if let Some(hub_desc) = hub_desc {
            box_el = box_el.child(compare_line(view, "Hub", &hub_desc));
        }
        return Some(box_el);
    }

    if worker_has_build_info(&worker.capabilities) {
        let summary = format_worker_descriptor(&worker.capabilities, false, false);
        return Some(
            row(6.0)
                .with_test_id(format!("worker-build-compare-{id}"))
                .with_label(summary.clone())
                .child(view.mono(&summary)),
        );
    }

    None
}

fn update_error_banner(view: &View<'_>, worker: &WorkerNodeView, allow_retry: bool) -> Element {
    let tokens = view.tokens;
    let id = &worker.id;
    let status = &worker.update_status;
    let error_msg = status
        .error
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Auto-update failed.");
    let attempts_text = match status.attempts {
        0 => String::new(),
        1 => "1 attempt".to_string(),
        n => format!("{n} attempts"),
    };
    let retry_note = match status
        .next_retry_at
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(next) => format!("Automatic retry scheduled ({next})."),
        None => "Automatic retries paused — retry manually.".to_string(),
    };
    let meta = if attempts_text.is_empty() {
        retry_note
    } else {
        format!("{attempts_text} · {retry_note}")
    };
    let full_label = format!("Auto-update failed: {error_msg} {meta}");
    let mut banner = Element::row(Role::Alert)
        .with_test_id(format!("worker-update-error-{id}"))
        .with_label(full_label)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(10.0, 8.0))
                .gap(8.0)
                .align(Align::Start)
                .min_w(0.0)
                .shrink(0.0),
        )
        .with_background(tone_soft_bg(Tone::Danger, tokens))
        .with_border(Border::new(1.0, tokens.danger.with_alpha(0.35)))
        .with_radius(tokens.radius_sm)
        .child(Element::icon(IconKind::CircleAlert, tokens.danger, 14.0))
        .child(
            fill(2.0)
                .child(paragraph(error_msg, 12.0, tokens.text_primary, 1.45))
                .child(paragraph(&meta, 11.5, tokens.text_secondary, 1.4)),
        );
    if allow_retry {
        banner = banner.child(upgrade_button(view, id, &format!("worker-retry-inline-{id}"), "Retry"));
    }
    banner
}

const BUSY_UPDATE_KEY: &str = "update-worker:";
const BUSY_UPDATE_MODAL: &str = "worker-busy-update";

pub(crate) fn threads_on<'a>(state: &'a AppState, node_id: &str) -> Vec<&'a str> {
    state
        .tasks
        .iter()
        .filter(|task| {
            task.node_id.as_deref() == Some(node_id) && task.status == OrchTaskStatus::Running
        })
        .map(|task| task.title.as_str())
        .collect()
}

pub(crate) fn is_manual_only(worker: &WorkerNodeView) -> bool {
    worker.update_status.state == WorkerUpdateState::Unsupported
        || worker.mismatch == Some(WorkerMismatchKind::PlatformMismatch)
        || worker.capabilities.can_self_update == Some(false)
}

pub(crate) fn manual_only_reason(worker: &WorkerNodeView) -> String {
    if worker.mismatch == Some(WorkerMismatchKind::PlatformMismatch) {
        return "Runs a different platform from the hub, so it has to be updated by hand."
            .to_string();
    }
    worker
        .update_status
        .error
        .as_deref()
        .map(str::trim)
        .filter(|error| !error.is_empty())
        .unwrap_or("This worker can't update itself. Update roger-backend on that machine.")
        .to_string()
}

pub(crate) fn is_busy(state: &AppState, worker: &WorkerNodeView) -> bool {
    worker.telemetry.active_slots > 0
        || worker.telemetry.open_terminals > 0
        || worker.telemetry.running_execs > 0
        || !threads_on(state, &worker.id).is_empty()
}

fn upgrade_button(view: &View<'_>, node_id: &str, id: &str, text: &str) -> Element {
    let command = WorkerCommand::Upgrade {
        id: node_id.to_string(),
    };
    let worker = view.state.workers.iter().find(|worker| worker.id == node_id);
    if worker.is_some_and(is_offline) {
        return view
            .disabled_button_sized(id, text, ButtonVariant::Secondary, BtnSize::Sm, true)
            .with_tooltip("Worker is offline");
    }
    let busy = worker.is_some_and(|worker| {
        worker.update_status.state == WorkerUpdateState::WaitingForIdle
            || is_busy(view.state, worker)
    });
    if !busy || command.is_locked_by_transfer(view.state) {
        return busy_button(view, id, text, IconKind::Refresh, command, true);
    }
    view.card_button(
        id,
        text,
        ButtonVariant::Secondary,
        Some(IconKind::Refresh),
        SettingsAction::Confirm(Some(format!("{BUSY_UPDATE_KEY}{node_id}"))),
    )
}

pub(crate) fn busy_update_modal(ctx: &RenderCtx<'_>) -> Option<Element> {
    let worker = ctx
        .state
        .features
        .settings
        .draft
        .confirming
        .as_deref()
        .and_then(|key| key.strip_prefix(BUSY_UPDATE_KEY))
        .and_then(|id| ctx.state.workers.iter().find(|worker| worker.id == id));
    dialog_modal(
        ctx,
        DialogSpec {
            id: BUSY_UPDATE_MODAL,
            open: worker.is_some(),
            dismiss: Some(SettingsAction::Confirm(None).into()),
            autofocus: None,
            top_anchored: false,
        },
        || busy_update_card(ctx, worker),
    )
}

fn busy_update_card(ctx: &RenderCtx<'_>, worker: Option<&WorkerNodeView>) -> Element {
    let tokens = ctx.tokens;
    let card = Element::column(Role::Dialog)
        .with_label("Worker is busy")
        .with_style(LayoutStyle::column().w(420.0).max_w_full().p(20.0).gap(12.0))
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(12.0);
    let Some(worker) = worker else {
        return card;
    };
    let threads = threads_on(ctx.state, &worker.id);
    let count = threads.len().max(worker.telemetry.active_slots);
    let summary = match (
        count,
        worker.telemetry.running_execs,
        worker.telemetry.open_terminals,
    ) {
        (1, _, _) => "1 thread is running. Updating restarts the worker.".to_string(),
        (n, _, _) if n > 1 => format!("{n} threads are running. Updating restarts the worker."),
        (0, 1, _) => "1 check is running. Updating restarts the worker.".to_string(),
        (0, n, _) if n > 1 => format!("{n} checks are running. Updating restarts the worker."),
        (0, 0, n) if n > 0 => "A terminal is open. Updating restarts the worker.".to_string(),
        _ => "Work is running on this worker. Updating restarts the worker.".to_string(),
    };
    let footer_button = |id: &str, text: &str, variant, action: SettingsAction| {
        button(
            id,
            text,
            variant,
            None,
            action.into(),
            ctx.is_hovered(id),
            ctx.is_focused(id),
            tokens,
        )
    };
    let update = |force| SettingsAction::UpdateBusyWorker {
        id: worker.id.clone(),
        force,
    };
    let mut card = card
        .child(
            label(
                format!("{} is busy", worker.name),
                15.0,
                FontWeight::SemiBold,
                tokens.text_strong,
            )
            .ellipsis(),
        )
        .child(paragraph(&summary, 12.0, tokens.text_secondary, 1.4));
    for title in threads {
        card = card.child(paragraph(title, 12.0, tokens.text_primary, 1.4));
    }
    card.child(
        wrapping_row(8.0)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(8.0)
                    .align(Align::Center)
                    .justify(Justify::End)
                    .wrapping()
                    .min_w(0.0),
            )
            .child(footer_button(
                "worker-busy-cancel",
                "Cancel",
                ButtonVariant::Secondary,
                SettingsAction::Confirm(None),
            ))
            .child(footer_button(
                "worker-busy-force",
                "Force update",
                ButtonVariant::Danger,
                update(true),
            ))
            .child(footer_button(
                "worker-busy-wait",
                "Wait until idle",
                ButtonVariant::Primary,
                update(false),
            )),
    )
    .child(paragraph(
        "Force update interrupts running threads.",
        11.5,
        tokens.text_muted,
        1.4,
    ))
}

fn update_state_banner(view: &View<'_>, worker: &WorkerNodeView) -> Option<Element> {
    let target_suffix = worker
        .update_status
        .target_build_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|b| format!(" (target build {})", short_hash(b, 8)))
        .unwrap_or_default();
    let (tone, text) = match worker.update_status.state {
        WorkerUpdateState::Idle if !is_offline(worker) => {
            if let Some(note) = worker
                .update_status
                .error
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                (Tone::Warning, note.to_string())
            } else {
                match worker.mismatch {
                    Some(WorkerMismatchKind::WorkerNewer) => (
                        Tone::Warning,
                        "Worker is running a newer Roger build than this hub. Auto-update is paused to avoid downgrading; click Match Hub Build to replace it.".to_string(),
                    ),
                    Some(WorkerMismatchKind::DifferentProfile) => (
                        Tone::Warning,
                        "Worker is running a different build profile at the same commit. Auto-update is paused; click Match Hub Build to replace it.".to_string(),
                    ),
                    Some(WorkerMismatchKind::DifferentBuild) => (
                        Tone::Warning,
                        "Worker is running a different Roger build with ambiguous provenance. Auto-update is paused; click Match Hub Build to replace it.".to_string(),
                    ),
                    _ => return None,
                }
            }
        }
        WorkerUpdateState::WaitingForIdle => (
            Tone::Warning,
            format!(
                "Auto-update queued{target_suffix} — waiting for active threads on this worker to finish."
            ),
        ),
        WorkerUpdateState::Uploading => (
            Tone::Accent,
            format!("Uploading this hub's Roger build{target_suffix} to the worker…"),
        ),
        WorkerUpdateState::Building => (
            Tone::Accent,
            format!("Worker is pulling origin/main and rebuilding Roger{target_suffix}…"),
        ),
        WorkerUpdateState::Restarting => (
            Tone::Accent,
            format!("Worker is restarting onto the new Roger build{target_suffix}…"),
        ),
        _ => return None,
    };
    Some(
        view.banner_simple(tone, &text, None)
            .with_test_id(format!("worker-update-state-{}", worker.id)),
    )
}

fn manual_update_guidance(view: &View<'_>, worker: &WorkerNodeView) -> Option<Element> {
    if is_offline(worker) {
        return None;
    }
    if !is_manual_only(worker) {
        return None;
    }
    let tokens = view.tokens;
    let id = &worker.id;
    let raw_error = worker
        .update_status
        .error
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let lower_err = raw_error.map(str::to_ascii_lowercase).unwrap_or_default();

    let (headline, reason) = if worker.mismatch == Some(WorkerMismatchKind::PlatformMismatch) {
        let worker_plat = format_platform(
            worker.capabilities.os.as_deref(),
            worker.capabilities.arch.as_deref(),
        )
        .unwrap_or_else(|| "a different platform".to_string());
        let hub_plat = worker
            .hub_build
            .as_ref()
            .and_then(|h| format_platform(Some(&h.os), Some(&h.arch)))
            .unwrap_or_else(|| "this hub's platform".to_string());
        (
            "Manual update required (platform mismatch)",
            format!(
                "This worker runs {worker_plat} while the hub runs {hub_plat}, so the hub cannot push its own binary."
            ),
        )
    } else if lower_err.contains("404") || lower_err.contains("not found") {
        (
            "Manual update required (older worker · HTTP 404)",
            "This worker is running an older Roger build without the remote self-update endpoint (HTTP 404). Update it manually once to enable automatic updates.".to_string(),
        )
    } else if lower_err.contains("501")
        || lower_err.contains("not implemented")
        || lower_err.contains("disabled")
        || worker.capabilities.can_self_update == Some(false)
    {
        (
            "Manual update required (self-update disabled · HTTP 501)",
            "Remote self-update is disabled or unsupported on this worker. Install the matching Roger version on the worker machine and restart it.".to_string(),
        )
    } else {
        (
            "Manual update required",
            raw_error
                .unwrap_or("Automatic updates are not supported on this worker. Update roger-backend on the worker machine and restart it.")
                .to_string(),
        )
    };

    let copy_btn = view.card_button_xs(
        &format!("worker-copy-update-{id}"),
        "Copy update command",
        ButtonVariant::Secondary,
        Some(IconKind::Copy),
        UiAction::Native(NativeAction::CopyText(MANUAL_UPDATE_COMMAND.to_string())),
    );

    let mut header_row = split_wrapping_row(8.0)
        .child(label(headline, 12.0, FontWeight::SemiBold, tokens.warning).ellipsis())
        .child(copy_btn);
    header_row.style.flex_shrink = 0.0;

    let mut body = fill(4.0)
        .child(header_row)
        .child(paragraph(&reason, 12.0, tokens.text_primary, 1.45));
    if let Some(err) = raw_error {
        if !reason.contains(err) && !headline.to_ascii_lowercase().contains(&err.to_ascii_lowercase()) {
            body = body.child(paragraph(err, 11.5, tokens.text_secondary, 1.4));
        }
    }
    body = body
        .child(paragraph(
            "Run on the worker machine, then restart roger-backend:",
            11.5,
            tokens.text_secondary,
            1.4,
        ))
        .child(
            Element::column(Role::Region)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .padding(Edges::xy(8.0, 6.0))
                        .shrink(0.0),
                )
                .with_background(tokens.bg_elevated)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(tokens.radius_sm)
                .child(view.mono_primary(MANUAL_UPDATE_COMMAND)),
        );

    let label_summary = format!("{headline}: {reason}");
    Some(
        Element::row(Role::Status)
            .with_test_id(format!("worker-manual-update-{id}"))
            .with_label(label_summary)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::xy(10.0, 8.0))
                    .gap(8.0)
                    .align(Align::Start)
                    .min_w(0.0)
                    .shrink(0.0),
            )
            .with_background(tone_soft_bg(Tone::Warning, tokens))
            .with_border(Border::new(1.0, tokens.warning.with_alpha(0.35)))
            .with_radius(tokens.radius_sm)
            .child(Element::icon(IconKind::AlertTriangle, tokens.warning, 14.0))
            .child(body),
    )
}

fn worker(view: &View<'_>, worker: &WorkerNodeView) -> Element {
    let tokens = view.tokens;
    let id = worker.id.clone();
    let expanded = view
        .state
        .features
        .settings
        .draft
        .expanded_workers
        .contains(&id);
    let tone = match worker.status {
        WorkerNodeStatus::Online => Tone::Success,
        WorkerNodeStatus::Degraded | WorkerNodeStatus::Draining => Tone::Warning,
        WorkerNodeStatus::Offline | WorkerNodeStatus::Unknown => Tone::Muted,
    };
    let catch_up = worker.catch_up.as_ref();
    let catch_up_state = catch_up.map(|c| c.state);
    let catching_up = catch_up_state == Some(CatchUpState::CatchingUp) && !is_offline(worker);
    let catch_up_failed = catch_up_state == Some(CatchUpState::Failed);
    let mut badges = vec![view
        .status_badge(tone, worker_status_line(worker, view.state.now_ms))
        .with_test_id(format!("worker-status-{id}"))];
    if catching_up {
        badges.push(
            view.status_badge(Tone::Neutral, "Catching up")
                .with_test_id(format!("worker-catching-up-{id}")),
        );
    }
    let sync_badge = if !expanded {
        if catch_up_failed {
            Some((Tone::Warning, "Out of date"))
        } else {
            None
        }
    } else if worker.config_in_sync {
        Some((Tone::Success, "In sync"))
    } else if catching_up || is_offline(worker) {
        None
    } else if catch_up_failed {
        Some((Tone::Warning, "Out of date"))
    } else {
        Some((Tone::Neutral, "Out of date"))
    };
    if let Some((sync_tone, sync_label)) = sync_badge {
        badges.push(view.status_badge(sync_tone, sync_label));
    }
    if worker.no_project_work {
        badges.push(
            view.status_badge(Tone::Neutral, "Machine actions only")
                .with_test_id(format!("worker-no-project-work-badge-{id}")),
        );
    }
    if let Some(load) = worker.telemetry.load.as_ref() {
        let stage_badge = match load.stage {
            LoadStage::Open => Some((Tone::Success, "Open")),
            LoadStage::Holding => Some((Tone::Warning, "Holding")),
            LoadStage::Pausing => Some((Tone::Danger, "Pausing")),
            LoadStage::Unknown => None,
        };
        if let Some((stage_tone, stage_text)) = stage_badge {
            badges.push(
                view.status_badge(stage_tone, stage_text)
                    .with_test_id(format!("worker-load-stage-{id}")),
            );
        }
    }
    if !is_offline(worker) {
        match worker.mismatch {
            Some(WorkerMismatchKind::ProtocolMismatch) => {
                badges.push(view.status_badge(Tone::Danger, "Protocol mismatch"));
            }
            Some(WorkerMismatchKind::PlatformMismatch) => {
                badges.push(view.status_badge(Tone::Warning, "Platform mismatch"));
            }
            Some(WorkerMismatchKind::MissingBuildId) => {
                badges.push(view.status_badge(Tone::Warning, "Unverified build"));
            }
            Some(WorkerMismatchKind::WorkerNewer) => {
                if worker.update_status.state == WorkerUpdateState::Idle {
                    badges.push(view.status_badge(Tone::Warning, "Newer Roger"));
                }
            }
            Some(WorkerMismatchKind::DifferentProfile) => {
                if worker.update_status.state == WorkerUpdateState::Idle {
                    badges.push(view.status_badge(Tone::Warning, "Different profile"));
                }
            }
            Some(WorkerMismatchKind::DifferentBuild) => {
                if worker.update_status.state == WorkerUpdateState::Idle {
                    badges.push(view.status_badge(Tone::Warning, "Different build"));
                }
            }
            Some(WorkerMismatchKind::BuildMismatch) => {
                if worker.update_status.state == WorkerUpdateState::Idle {
                    badges.push(view.status_badge(Tone::Warning, "Build mismatch"));
                }
            }
            Some(WorkerMismatchKind::Unknown) => {
                if worker.update_status.state == WorkerUpdateState::Idle {
                    badges.push(view.status_badge(Tone::Warning, "Version mismatch"));
                }
            }
            None if worker.update_available
                && worker.update_status.state == WorkerUpdateState::Idle =>
            {
                badges.push(view.status_badge(Tone::Warning, "Build mismatch"));
            }
            None => {}
        }
    }
    match worker.update_status.state {
        WorkerUpdateState::Idle => {}
        WorkerUpdateState::WaitingForIdle => {
            badges.push(view.status_badge(Tone::Warning, "Waiting for idle"));
        }
        WorkerUpdateState::Uploading => {
            badges.push(view.status_badge(Tone::Accent, "Updating…"));
        }
        WorkerUpdateState::Building => {
            badges.push(view.status_badge(Tone::Accent, "Building…"));
        }
        WorkerUpdateState::Restarting => {
            badges.push(view.status_badge(Tone::Accent, "Restarting…"));
        }
        WorkerUpdateState::Failed => {
            badges.push(view.status_badge(Tone::Danger, "Auto-update failed"));
        }
        WorkerUpdateState::Unsupported => {
            badges.push(view.status_badge(Tone::Warning, "Manual update required"));
        }
        WorkerUpdateState::Unknown => {
            badges.push(view.status_badge(Tone::Warning, "Update status unknown"));
        }
    }

    let origin_syncs: Vec<&OriginSync> = view
        .state
        .project_origin_statuses
        .values()
        .flat_map(|status| status.workers.iter())
        .filter_map(|(node_id, sync)| (node_id == &worker.id).then_some(sync))
        .collect();
    let origin_auth_failed = origin_syncs
        .iter()
        .any(|sync| matches!(sync, OriginSync::AuthFailed { .. }));
    if origin_auth_failed {
        badges.push(view.status_badge(Tone::Danger, "Origin auth failed"));
    } else if let Some(OriginSync::Unreachable { error }) = origin_syncs
        .iter()
        .find(|sync| matches!(sync, OriginSync::Unreachable { .. }))
    {
        badges.push(
            view.status_badge(Tone::Warning, "Origin unreachable")
                .with_tooltip(error.clone()),
        );
    } else if let Some(OriginSync::Diverged {
        local_ahead,
        remote_ahead,
    }) = origin_syncs
        .iter()
        .find(|sync| matches!(sync, OriginSync::Diverged { .. }))
    {
        badges.push(view.status_badge(
            Tone::Warning,
            format!("Origin diverged (+{local_ahead} / -{remote_ahead})"),
        ));
    } else if !origin_syncs.is_empty() {
        badges.push(view.status_badge(Tone::Success, "Origin synced"));
    }

    let draining = worker.status == WorkerNodeStatus::Draining || !worker.enabled;
    let toggle = if draining {
        busy_button(
            view,
            &format!("worker-resume-{id}"),
            "Resume",
            IconKind::Play,
            WorkerCommand::Update {
                id: id.clone(),
                body: PatchWorkerReq {
                    enabled: Some(true),
                    ..Default::default()
                },
            },
            true,
        )
    } else {
        busy_button(
            view,
            &format!("worker-drain-{id}"),
            "Drain",
            IconKind::Pause,
            WorkerCommand::Drain { id: id.clone() },
            true,
        )
    };
    let manual_only = is_manual_only(worker);
    let needs_update = worker.update_available || worker.mismatch.is_some();
    let mut actions = wrapping_row(6.0);
    match worker.update_status.state {
        WorkerUpdateState::Uploading => {
            actions = actions.child(view.disabled_button_sized(
                &format!("worker-upgrade-{id}"),
                "Updating…",
                ButtonVariant::Secondary,
                BtnSize::Sm,
                true,
            ));
        }
        WorkerUpdateState::Building => {
            actions = actions.child(view.disabled_button_sized(
                &format!("worker-upgrade-{id}"),
                "Building…",
                ButtonVariant::Secondary,
                BtnSize::Sm,
                true,
            ));
        }
        WorkerUpdateState::Restarting => {
            actions = actions.child(view.disabled_button_sized(
                &format!("worker-upgrade-{id}"),
                "Restarting…",
                ButtonVariant::Secondary,
                BtnSize::Sm,
                true,
            ));
        }
        WorkerUpdateState::Failed if !manual_only => {
            actions = actions.child(upgrade_button(view, &id, &format!("worker-upgrade-{id}"), "Retry update"));
        }
        _ if needs_update && !manual_only => {
            let label = if worker
                .mismatch
                .is_some_and(WorkerMismatchKind::is_protected_manual_build)
            {
                "Match Hub Build"
            } else {
                "Update Roger"
            };
            actions = actions.child(upgrade_button(view, &id, &format!("worker-upgrade-{id}"), label));
        }
        _ => {}
    }
    if view.state.machine_role() != MachineRole::Member {
        let open_terminal_btn = if is_offline(worker) {
            view.disabled_button_sized(
                &format!("worker-open-terminal-{id}"),
                "Open terminal",
                ButtonVariant::Secondary,
                BtnSize::Sm,
                true,
            )
            .with_tooltip("Worker is offline")
        } else if !worker.capabilities.supports_terminal {
            view.disabled_button_sized(
                &format!("worker-open-terminal-{id}"),
                "Open terminal",
                ButtonVariant::Secondary,
                BtnSize::Sm,
                true,
            )
            .with_tooltip("Update this worker to open a terminal")
        } else {
            view.card_button(
                &format!("worker-open-terminal-{id}"),
                "Open terminal",
                ButtonVariant::Secondary,
                Some(IconKind::Terminal),
                CardsAction::OpenTerminalForTarget(TerminalTarget::Worker {
                    node_id: id.clone(),
                }),
            )
        };
        actions = actions.child(open_terminal_btn);
    }
    actions = actions
        .child(busy_button(
            view,
            &format!("worker-sync-{id}"),
            "Sync MCP & Configs",
            IconKind::Refresh,
            WorkerCommand::SyncConfig {
                id: id.clone(),
                include_mcp_secrets: true,
            },
            true,
        ))
        .child(busy_button(
            view,
            &format!("worker-test-{id}"),
            "Test",
            IconKind::Activity,
            WorkerCommand::Test { id: id.clone() },
            true,
        ))
        .child(toggle);
    let running_value = match worker.max_slots_override {
        Some(limit) => format!("{}/{limit}", worker.telemetry.active_slots),
        None => format!("{} · Auto", worker.telemetry.active_slots),
    };
    let no_project_work_label = "Machine actions only (no project work)";
    let no_project_work_update = WorkerCommand::Update {
        id: id.clone(),
        body: PatchWorkerReq {
            no_project_work: Some(!worker.no_project_work),
            ..Default::default()
        },
    };
    let no_project_work_id = format!("worker-no-project-work-{id}");
    let mut no_project_work_switch = view.switch_small(
        &no_project_work_id,
        no_project_work_label,
        worker.no_project_work,
        run(no_project_work_update),
    );
    if view.state.hub_transfer_locked() {
        no_project_work_switch.action = None;
        no_project_work_switch = no_project_work_switch
            .with_disabled(true)
            .with_focusable(false)
            .with_effects(0.5, 0.0, 0.0);
    }

    let toggle_id = format!("worker-toggle-{id}");
    let toggle_hovered = view.ctx.ui.is_hovered(&toggle_id);
    let toggle_focused = view.ctx.ui.is_focused(&toggle_id);
    let chevron = if expanded {
        IconKind::ChevronDown
    } else {
        IconKind::ChevronRight
    };
    let toggle_btn = Element::row(Role::Button)
        .with_test_id(&toggle_id)
        .with_label(format!(
            "{} {}",
            if expanded { "Collapse" } else { "Expand" },
            worker.name
        ))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_action(SettingsAction::ToggleWorkerExpanded(id.clone()).into())
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(8.0)
                .padding(Edges::xy(4.0, 3.0))
                .align(Align::Center),
        )
        .with_background(if toggle_hovered {
            tokens.bg_surface_hover
        } else {
            roger_core::Color::TRANSPARENT
        })
        .with_border(if toggle_focused {
            Border::new(1.0, tokens.accent_color)
        } else {
            Border::new(1.0, roger_core::Color::TRANSPARENT)
        })
        .with_radius(tokens.radius_sm)
        .child(Element::icon(chevron, tokens.text_muted, 14.0))
        .child(
            wrapping_row(6.0)
                .with_style(
                    LayoutStyle::row()
                        .grow(1.0)
                        .shrink(1.0)
                        .min_w(0.0)
                        .gap(6.0)
                        .align(Align::Center)
                        .wrapping(),
                )
                .child(label(&worker.name, 13.5, FontWeight::SemiBold, tokens.text_strong).ellipsis())
                .children(badges),
        );

    let slots_pill = view
        .outline_pill_badge(running_value.clone(), true)
        .with_test_id(format!("worker-slots-summary-{id}"))
        .with_tooltip("Running threads / slot limit");
    let quick_controls = row(10.0)
        .with_style(
            LayoutStyle::row()
                .gap(10.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(slots_pill)
        .child(
            row(6.0)
                .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0))
                .child(label(
                    "Machine actions only",
                    11.5,
                    FontWeight::Medium,
                    tokens.text_secondary,
                ))
                .child(no_project_work_switch),
        );

    let mut header_row = split_wrapping_row(10.0)
        .child(toggle_btn)
        .child(quick_controls);
    header_row.style = header_row.style.w_full().align(Align::Center).shrink(0.0);

    let mut card = view
        .card(&format!("worker-{id}"))
        .with_label(worker.name.clone())
        .child(header_row);
    if !expanded {
        return card;
    }

    let key = format!("worker:{id}");
    let mut actions_bar = split_wrapping_row(8.0).child(actions);
    if !view.confirming(&key) && !view.state.hub_transfer_locked() {
        actions_bar = actions_bar.child(view.danger_icon_button(
            &format!("worker-delete-{id}"),
            &format!("Remove worker {}", worker.name),
            IconKind::Trash2,
            SettingsAction::Confirm(Some(key.clone())),
        ));
    }
    actions_bar.style = actions_bar.style.w_full().align(Align::Center).shrink(0.0);

    card = card.child(divider(tokens)).child(actions_bar);
    if !is_offline(worker) && !worker.capabilities.supports_terminal {
        card = card.child(
            paragraph(
                "Update this worker to open a terminal",
                11.5,
                tokens.text_muted,
                1.35,
            )
            .with_test_id(format!("worker-terminal-unsupported-{id}")),
        );
    }
    let missing = view.state.worker_tool_offers(worker);
    if !missing.is_empty() {
        let mut list = column(8.0)
            .with_test_id(format!("worker-missing-tools-{id}"))
            .with_label(format!("Missing tools on {}", worker.name));
        for offer in &missing {
            let prefix = format!("worker-{id}-{}", offer.tool.slug());
            let mut line = split_wrapping_row(8.0)
                .child(paragraph(
                    format!("{} is not installed", offer.tool.name()),
                    12.0,
                    tokens.text_primary,
                    1.4,
                ))
                .child(
                    wrapping_row(6.0).children(tool_buttons(view.ctx, &prefix, offer, None)),
                );
            line.style = line.style.w_full().shrink(0.0);
            list = list.child(line).children(tool_note(view.ctx, &prefix, offer));
        }
        card = card.child(list);
    }
    if view.confirming(&key) && !view.state.hub_transfer_locked() {
        card = card.child(view.confirm_bar(
            &format!("worker-confirm-{id}"),
            &format!(
                "Removes “{}” from Roger. Active remote tasks will need to be re-run if interrupted.",
                worker.name
            ),
            "Remove",
            SettingsAction::DeleteWorker(id.clone()),
        ));
    }
    if origin_auth_failed {
        card = card.child(
            view.error(&format!("{} can't push to origin", worker.name))
                .with_test_id(format!("worker-origin-error-{id}")),
        );
    }
    if let Some(catch_up) = catch_up {
        if catch_up.state == CatchUpState::Failed {
            let problem = catch_up
                .problem
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .unwrap_or("Catching up failed.");
            card = card.child(
                view.banner_simple(Tone::Warning, problem, None)
                    .with_test_id(format!("worker-catch-up-failed-{id}")),
            );
        } else if catch_up.state == CatchUpState::Done && !is_offline(worker) {
            if let Some(summary) = catch_up_summary(catch_up) {
                card = card.child(
                    paragraph(&summary, 11.5, tokens.text_secondary, 1.4)
                        .with_test_id(format!("worker-catch-up-{id}"))
                        .with_label(summary.clone()),
                );
            }
        }
    }
    if worker.update_status.state != WorkerUpdateState::Restarting {
        if let Some(error) = worker.last_error.as_deref().filter(|e| !e.is_empty()) {
            let shown = if is_offline(worker) {
                paragraph(error, 11.5, tokens.text_muted, 1.4).with_label(error.to_string())
            } else {
                view.error(error)
            };
            card = card.child(shown.with_test_id(format!("worker-last-error-{id}")));
        }
    }
    if let Some(compare) = build_comparison(view, worker) {
        card = card.child(compare);
    }
    if worker.update_status.state == WorkerUpdateState::Failed {
        card = card.child(update_error_banner(view, worker, !manual_only));
    } else if let Some(state_banner) = update_state_banner(view, worker) {
        card = card.child(state_banner);
    }
    if let Some(guidance) = manual_update_guidance(view, worker) {
        card = card.child(guidance);
    }
    let mut address = wrapping_row(8.0).child(
        view.mono(&worker.tailscale_url)
            .with_style(LayoutStyle::default().min_w(0.0).max_w_full()),
    );
    if let Some(hostname) = worker.capabilities.hostname.as_deref() {
        address = address.child(
            label(
                hostname,
                11.5,
                FontWeight::Regular,
                tokens.text_muted,
            )
            .ellipsis(),
        );
    }
    card = card.child(address);
    if let Some(hardware) = format_hardware_summary(&worker.capabilities) {
        card = card.child(
            row(6.0)
                .with_test_id(format!("worker-hardware-{id}"))
                .with_label(hardware.clone())
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(6.0)
                        .align(Align::Center)
                        .min_w(0.0)
                        .shrink(0.0),
                )
                .child(Element::icon(IconKind::Cpu, tokens.text_muted, 12.0))
                .child(fill(0.0).child(paragraph(
                    hardware,
                    11.5,
                    tokens.text_secondary,
                    1.4,
                ))),
        );
    }

    if let Some(load) = worker.telemetry.load.as_ref() {
        if matches!(load.stage, LoadStage::Holding | LoadStage::Pausing) {
            if let Some(reason) =
                load.reason.as_deref().map(str::trim).filter(|r| !r.is_empty())
            {
                let load_tone = if load.stage == LoadStage::Pausing {
                    Tone::Danger
                } else {
                    Tone::Warning
                };
                card = card.child(
                    view.banner_simple(load_tone, reason, None)
                        .with_test_id(format!("worker-load-reason-{id}")),
                );
            }
        }
    }
    let telemetry = &worker.telemetry;
    let mut metrics = wrapping_row(6.0)
        .child(
            metric(view, "Running", running_value)
                .with_test_id(format!("worker-metric-running-{id}")),
        )
        .child(metric(view, "CPU", pct(telemetry.cpu_pct)));
    match (telemetry.gpu_pct, telemetry.gpu_mem_used_mb) {
        (Some(gpu), Some(used_mb)) => {
            let mem = format_gpu_mem(used_mb, telemetry.gpu_mem_total_mb);
            metrics = metrics.child(
                metric(view, "GPU", format!("{} ({mem})", pct(gpu)))
                    .with_test_id(format!("worker-metric-gpu-{id}")),
            );
        }
        (Some(gpu), None) => {
            metrics = metrics.child(
                metric(view, "GPU", pct(gpu)).with_test_id(format!("worker-metric-gpu-{id}")),
            );
        }
        (None, Some(used_mb)) => {
            let mem = format_gpu_mem(used_mb, telemetry.gpu_mem_total_mb);
            metrics = metrics.child(
                metric(view, "GPU", mem).with_test_id(format!("worker-metric-gpu-{id}")),
            );
        }
        (None, None) => {}
    }
    metrics = metrics.child(
        metric(view, "RAM", ram(telemetry)).with_test_id(format!("worker-metric-ram-{id}")),
    );
    card = card.child(metrics);

    if !worker.capabilities.agents.is_empty() {
        let pills = worker.capabilities.agents.iter().map(|agent| {
            let (tone, text, title) = if let Some(problem) = &agent.problem {
                let short = match problem.kind {
                    AgentProblemKind::NotInstalled => "not installed",
                    AgentProblemKind::NodeMissing => "Node missing",
                    AgentProblemKind::FailedToRun => "failed to run",
                    AgentProblemKind::SignedOut => "sign in",
                    AgentProblemKind::Unknown => "unavailable",
                };
                (
                    Tone::Warning,
                    format!("{} · {short}", agent.id),
                    format!("{} {}", agent.id, problem.kind.reason()),
                )
            } else {
                match (agent.available, agent.logged_in) {
                    (true, true) => {
                        let version = agent.version.as_deref().map(|v| format!(" ({v})"));
                        let ready = format!("{} ready{}", agent.id, version.unwrap_or_default());
                        (Tone::Success, agent.id.clone(), ready)
                    }
                    (true, false) => (
                        Tone::Warning,
                        format!("{} · sign in", agent.id),
                        format!("{} installed, sign-in required", agent.id),
                    ),
                    (false, _) => (
                        Tone::Muted,
                        agent.id.clone(),
                        format!("{} unavailable, update the worker to see why", agent.id),
                    ),
                }
            };
            view.status_badge(tone, text)
                .with_label(title.clone())
                .with_tooltip(title)
        });
        card = card.child(
            wrapping_row(6.0)
                .with_label(format!("Installed agents on {}", worker.name))
                .children(pills),
        );
        for agent in &worker.capabilities.agents {
            let Some(problem) = &agent.problem else {
                continue;
            };
            let mut line = format!(
                "{} {}. {}",
                agent.id,
                problem.kind.reason(),
                problem.kind.fix(&agent.id, &worker.name)
            );
            if problem.kind == AgentProblemKind::FailedToRun {
                line = format!("{line} {}", problem.detail);
            }
            card = card.child(
                paragraph(&line, 11.5, tokens.text_secondary, 1.4)
                    .with_test_id(format!("worker-agent-problem-{id}-{}", agent.id))
                    .with_label(line.clone()),
            );
        }
    }

    let slots_field = field::worker_max_slots(&id);
    let slots_value = match view.state.typed_text(&slots_field) {
        Some(text) => text.to_string(),
        None => worker
            .max_slots_override
            .map(|n| n.to_string())
            .unwrap_or_default(),
    };
    let thread_limit_input = view.field(
        Field::new(&slots_field, "Thread limit", "Auto")
            .value(slots_value)
            .secrecy(Secrecy::Open)
            .align_right()
            .submit(SettingsAction::SaveTypedFields),
    );
    let thread_limit_row = view.setting_custom(
        "Thread limit",
        "Optional cap on concurrent threads for this worker (1–32). Leave blank for automatic load-based scheduling.",
        row(0.0)
            .with_style(LayoutStyle::row().w(84.0).shrink(0.0))
            .child(thread_limit_input),
        true,
    );

    let auto_sync = "Keep up to date";
    let update = WorkerCommand::Update {
        id: id.clone(),
        body: PatchWorkerReq {
            auto_sync_configs: Some(!worker.auto_sync_configs),
            ..Default::default()
        },
    };
    let switch = format!("worker-autosync-{id}");
    let mut auto_sync_switch =
        view.switch_small(&switch, auto_sync, worker.auto_sync_configs, run(update));
    if view.state.hub_transfer_locked() {
        auto_sync_switch.action = None;
        auto_sync_switch = auto_sync_switch
            .with_disabled(true)
            .with_focusable(false)
            .with_effects(0.5, 0.0, 0.0);
    }
    card.child(divider(tokens))
        .child(thread_limit_row)
        .child(divider(tokens))
        .child(view.setting_custom(
            auto_sync,
            "Send this Mac's Roger build, MCP servers and agent config automatically. A new build waits until no thread is running there.",
            auto_sync_switch,
            true,
        ))
}

fn not_set_up(view: &View<'_>) -> Element {
    let state = view.state;
    let tokens = view.tokens;
    let hub = &state.features.settings.hub;
    let demo = state.connection.is_demo();
    let setup_btn = if demo {
        view.disabled_button_sized(
            "hub-setup-open",
            "Set up as hub",
            ButtonVariant::Primary,
            BtnSize::Sm,
            false,
        )
    } else {
        view.btn_sized(
            "hub-setup-open",
            "Set up as hub",
            ButtonVariant::Primary,
            BtnSize::Sm,
            None,
            UiAction::Custom(HUB_ACTION_SETUP_OPEN.to_string()),
            false,
        )
    };
    let connect_btn = if demo {
        view.disabled_button_sized(
            "hub-connect-open",
            "Connect to a hub",
            ButtonVariant::Secondary,
            BtnSize::Sm,
            true,
        )
    } else {
        view.card_button(
            "hub-connect-open",
            "Connect to a hub",
            ButtonVariant::Secondary,
            None,
            UiAction::Custom(HUB_ACTION_CONNECT_OPEN.to_string()),
        )
    };
    let actions = wrapping_row(8.0)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(8.0)
                .align(Align::Center)
                .wrapping()
                .shrink(0.0),
        )
        .child(setup_btn)
        .child(connect_btn);

    let mut card = view
        .card("workers-not-set-up")
        .with_label("No hub yet")
        .child(view.card_header_desc(
            IconKind::Server,
            "No hub yet",
            "Workers belong to a hub.",
            Vec::new(),
        ))
        .child(actions);

    if hub.setup_open {
        let submitting = state.is_loading(HubCommand::Setup {
            body: HubSetup::default(),
        });
        let submit_btn = if submitting {
            view.disabled_button_sized(
                "hub-setup-submit",
                "Setting up…",
                ButtonVariant::Primary,
                BtnSize::Sm,
                false,
            )
        } else {
            view.btn_sized(
                "hub-setup-submit",
                "Set up hub",
                ButtonVariant::Primary,
                BtnSize::Sm,
                None,
                UiAction::Custom(HUB_ACTION_SETUP_SUBMIT.to_string()),
                false,
            )
        };
        let cancel_btn = view.btn_sized(
            "hub-setup-cancel",
            "Cancel",
            ButtonVariant::Ghost,
            BtnSize::Sm,
            None,
            UiAction::Custom(HUB_ACTION_SETUP_CLOSE.to_string()),
            false,
        );
        let mut form = column(8.0)
            .with_test_id("hub-setup-form")
            .with_label("Set up as hub")
            .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0));
        if let Some(error) = &hub.setup_error {
            form = form.child(view.error(error).with_test_id("hub-setup-error"));
        }
        form = form
            .child(view.form_row(
                "Name",
                view.field(
                    Field::new(field::HUB_SETUP_NAME, "Name", "Mac Studio")
                        .submit(UiAction::Custom(HUB_ACTION_SETUP_SUBMIT.to_string())),
                ),
            ))
            .child(view.checkbox(
                "hub-setup-project-work",
                "Run project threads here too",
                hub.setup_project_work,
                UiAction::Custom(HUB_ACTION_SETUP_TOGGLE_PROJECT_WORK.to_string()),
            ))
            .child(
                row(6.0)
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .gap(6.0)
                            .align(Align::Center)
                            .justify(Justify::End)
                            .shrink(0.0),
                    )
                    .child(cancel_btn)
                    .child(submit_btn),
            );
        card = card.child(divider(tokens)).child(form);
    }
    card
}

fn held_worker_detail(held: &HeldWorker, moving: bool) -> String {
    let reason = held
        .waiting_for
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if moving {
        if held.unfinished_threads > 0 {
            let noun = if held.unfinished_threads == 1 {
                "thread"
            } else {
                "threads"
            };
            format!("{} {noun} to finish", held.unfinished_threads)
        } else if let Some(reason) = reason {
            reason.to_string()
        } else {
            "Waiting to move".to_string()
        }
    } else if let Some(reason) = reason {
        format!("{reason} · no new threads")
    } else if held.unfinished_threads > 0 {
        format!("{} unfinished · no new threads", held.unfinished_threads)
    } else {
        "no new threads".to_string()
    }
}

fn held_workers(view: &View<'_>, title: &str, moving: bool) -> Element {
    let tokens = view.tokens;
    let desc = if moving {
        "Finishing existing threads before moving to the hub."
    } else {
        "No new threads start on these workers until this Mac has a hub."
    };
    let mut list = column(6.0).with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0));
    for (idx, held) in view.state.features.settings.hub.held.iter().enumerate() {
        if idx > 0 {
            list = list.child(divider(tokens));
        }
        let detail = held_worker_detail(held, moving);
        let mut item = split_wrapping_row(8.0)
            .with_test_id(format!("worker-held-{}", held.id))
            .with_label(format!("{} · {detail}", held.name))
            .child(label(&held.name, 12.5, FontWeight::SemiBold, tokens.text_strong).ellipsis())
            .child(view.status_badge(Tone::Neutral, detail));
        item.style.flex_shrink = 0.0;
        list = list.child(item);
    }
    view.card("workers-held")
        .with_label(title.to_string())
        .child(view.card_header_desc(IconKind::Clock, title, desc, Vec::new()))
        .child(list)
}

fn member_hub_worker_row(view: &View<'_>, worker: &HubWorkerView, away: bool) -> Element {
    let tokens = view.tokens;
    let tone = if away {
        Tone::Muted
    } else {
        match worker.status {
            WorkerNodeStatus::Online => Tone::Success,
            WorkerNodeStatus::Degraded | WorkerNodeStatus::Draining => Tone::Warning,
            WorkerNodeStatus::Offline | WorkerNodeStatus::Unknown => Tone::Muted,
        }
    };
    let mut badges = vec![view
        .status_badge(tone, status_label(worker.status))
        .with_test_id(format!("hub-worker-status-{}", worker.id))];
    if worker.no_project_work {
        badges.push(view.status_badge(Tone::Neutral, "Machine actions only"));
    }
    let slots = format!("{}/{} slots", worker.active_slots, worker.max_slots);
    let mut meta = wrapping_row(6.0)
        .child(label(slots, 11.5, FontWeight::Regular, tokens.text_muted));
    for provider in &worker.providers {
        meta = meta.child(view.status_badge(Tone::Neutral, provider));
    }
    let mut row_el = column(6.0)
        .with_test_id(format!("hub-worker-{}", worker.id))
        .with_label(worker.name.clone())
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(10.0, 8.0))
                .gap(6.0)
                .shrink(0.0),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md)
        .child(
            split_wrapping_row(8.0)
                .child(
                    wrapping_row(6.0)
                        .child(Element::icon(IconKind::Server, tokens.text_muted, 13.0))
                        .child(
                            label(&worker.name, 13.0, FontWeight::SemiBold, tokens.text_strong)
                                .ellipsis(),
                        ),
                )
                .child(wrapping_row(6.0).children(badges)),
        )
        .child(meta);
    if away {
        row_el = row_el.with_effects(0.55, 0.0, 0.0);
    }
    row_el
}

fn member_hub_workers(view: &View<'_>) -> Element {
    let state = view.state;
    let tokens = view.tokens;
    let hub = &state.features.settings.hub;
    let hub_name = state.effective_hub_name().unwrap_or("Hub");
    let away = state.is_member_hub_away();
    let (status_tone, status_text) = if !away {
        (Tone::Success, "Up to date".to_string())
    } else {
        let seen_ms = hub
            .workers_as_of
            .as_deref()
            .and_then(parse_iso_ms)
            .or(hub.last_seen_ms);
        let text = match seen_ms {
            Some(ms) => format!(
                "Hub away · Last seen {}",
                format_last_seen((state.now_ms - ms).max(0))
            ),
            None => "Hub away".to_string(),
        };
        (Tone::Warning, text)
    };
    let add_label = format!("+ Add worker to {hub_name}");
    let add_btn = if away || state.hub_transfer_locked() {
        view.disabled_button_sized(
            "member-add-worker",
            &add_label,
            ButtonVariant::Primary,
            BtnSize::Sm,
            false,
        )
    } else {
        view.btn_sized(
            "member-add-worker",
            &add_label,
            ButtonVariant::Primary,
            BtnSize::Sm,
            None,
            UiAction::Custom(HUB_ACTION_MEMBER_PAIR_TOGGLE.to_string()),
            false,
        )
    };
    let header_title = format!("{hub_name} (hub)");
    let header = view.card_header_titled(
        IconKind::Server,
        label(
            header_title.clone(),
            13.5,
            FontWeight::SemiBold,
            tokens.text_strong,
        )
        .with_test_id("workers-hub-group-header")
        .with_label(header_title)
        .ellipsis(),
        vec![view
            .status_badge(status_tone, status_text)
            .with_test_id("workers-hub-group-status")],
        vec![add_btn],
    );
    let mut card = view.card("workers-hub-group").child(header);
    if !state.workers.is_empty() {
        let mut list = column(8.0)
            .with_test_id("workers-list")
            .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
            .children(state.workers.iter().map(|w| worker(view, w)));
        if away {
            list = list.with_effects(0.55, 0.0, 0.0);
        }
        card = card.child(list);
    } else if hub.workers.is_empty() {
        card = card.child(
            paragraph(
                format!("No workers paired to {hub_name} yet."),
                12.0,
                tokens.text_muted,
                1.4,
            )
            .with_test_id("workers-hub-group-empty"),
        );
    } else {
        let mut list = column(8.0)
            .with_test_id("workers-hub-group-list")
            .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
            .children(
                hub.workers
                    .iter()
                    .map(|w| member_hub_worker_row(view, w, away)),
            );
        if away {
            list = list.with_effects(0.55, 0.0, 0.0);
        }
        card = card.child(list);
    }
    card
}

fn worker_role(view: &View<'_>) -> Element {
    view.card("workers-role-worker")
        .with_label("This machine is a worker")
        .child(view.card_header_desc(
            IconKind::Server,
            "This machine is a worker",
            "Its hub gives it threads.",
            Vec::new(),
        ))
        .child(
            paragraph(
                "Add workers on the hub.",
                12.5,
                view.tokens.text_secondary,
                1.45,
            )
            .with_test_id("workers-role-worker-note")
            .with_label("Add workers on the hub."),
        )
}

pub(super) fn build(view: &View<'_>) -> Section {
    let state = view.state;
    let role = state.machine_role();
    let mut actions = Vec::new();
    if role == MachineRole::Hub && state.workers.len() > 1 {
        let command = WorkerCommand::SyncAll {
            include_mcp_secrets: true,
        };
        actions.push(if state.is_loading(command.clone()) {
            view.disabled_button("workers-sync-all", "Syncing…", ButtonVariant::Secondary)
        } else {
            view.button(
                "workers-sync-all",
                "Sync All",
                ButtonVariant::Secondary,
                Some(IconKind::Refresh),
                run(command),
            )
        });
    }
    if role != MachineRole::Worker {
        actions.push(busy_button(
            view,
            "workers-refresh",
            "Refresh",
            IconKind::Refresh,
            WorkerCommand::List {},
            false,
        ));
    }

    let mut blocks = Vec::new();
    match role {
        MachineRole::NotSetUp | MachineRole::Unknown => {
            blocks.push(not_set_up(view));
            if !state.features.settings.hub.held.is_empty() {
                blocks.push(held_workers(view, "Waiting for a hub", false));
            }
            if view.show("workers-hub") {
                blocks.push(hub(view));
            }
            if !state.this_machine.hub
                && !view.ctx.is_compact()
                && !view.state.is_paired_device()
            {
                blocks.push(client_machine(view));
            }
        }
        MachineRole::Worker => {
            blocks.push(worker_role(view));
        }
        MachineRole::Member => {
            if view.show("workers-hub") {
                blocks.push(hub(view));
            }
            blocks.push(member_hub_workers(view));
            if !state.this_machine.hub
                && !view.ctx.is_compact()
                && !view.state.is_paired_device()
            {
                blocks.push(client_machine(view));
            }
            if view.show("workers-routing") {
                blocks.push(routing(view));
            }
            if state.features.settings.hub.member_pair_open && !state.is_member_hub_away() {
                blocks.push(pair(view));
            }
            if !state.features.settings.hub.held.is_empty() {
                let hub_name = state.effective_hub_name().unwrap_or("hub");
                blocks.push(held_workers(view, &format!("Moving to {hub_name}"), true));
            }
        }
        MachineRole::Hub => {
            if view.show("workers-hub") {
                blocks.push(hub(view));
            }
            if view.show("workers-routing") {
                blocks.push(routing(view));
            }
            if show_workers_extra(
                view,
                "github access for workers tokens clone push pat personal access token owner",
            ) {
                blocks.push(github_tokens(view));
            }
            if show_workers_extra(
                view,
                "projects folders root coding documents clone repositories this mac worker",
            ) {
                blocks.push(projects_folders(view));
            }
            if view.show("workers-pair") {
                blocks.push(pair(view));
            }
            if view.show("workers-install") {
                blocks.push(install(view));
            }
            if view.show("workers-list") {
                let entry = super::search::entry("workers-list");
                let hub_heading = {
                    let name = state.this_machine.name.trim();
                    if name.is_empty() {
                        entry.label.to_string()
                    } else {
                        format!("{name} (hub)")
                    }
                };
                let mut block = column(10.0)
                    .with_test_id("workers-list")
                    .with_label(hub_heading.clone())
                    .with_style(LayoutStyle::column().w_full().gap(10.0).shrink(0.0))
                    .child(
                        column(2.0)
                            .child(view.title(&hub_heading))
                            .child(view.detail(entry.description)),
                    );
                if let Some(error) = state.load_error(WorkerCommand::List {}) {
                    block = block.child(view.error(error));
                }
                if state.workers.is_empty() {
                    block = block.child(view.empty_with_icon(
                        "workers-empty",
                        Some(IconKind::Cloud),
                        "No worker nodes paired yet",
                        Some(
                            "Install roger-backend on another Mac over Tailscale, run worker init, and pair it above to offload threads.",
                        ),
                    ));
                } else {
                    block = block.child(
                        column(8.0)
                            .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
                            .children(state.workers.iter().map(|w| worker(view, w))),
                    );
                }
                blocks.push(block);
            }
        }
    }
    Section { actions, blocks }
}

#[cfg(test)]
mod tests {
    use crate::render_view;
    use roger_core::{AccentName, SettingsSection, Size, ThemeMode, ViewMode};
    use roger_protocol::{
        AppSettings, HubInfo, NodeRoutingMode, SyncState, SyncStatus, WorkerNodeStatus,
        WorkerNodeView, WorkerTelemetry,
    };
    use roger_state::{AppState, ConnectionStatus, HubEvent, HubProbeOutcome};
    use roger_text::FontEngine;
    use roger_tokens::TokenBundle;

    #[test]
    fn hub_section_renders_sync_description_and_status_in_dark_and_light() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.settings_open = true;
        state.settings_section = SettingsSection::Workers;
        state.now_ms = 1_798_365_900_000;
        state.apply_hub_event(HubEvent::ConnectFinished {
            address: "http://100.64.1.2:47820".into(),
            outcome: HubProbeOutcome::Connected(HubInfo {
                hub: true,
                name: "mini".into(),
                machine_id: "m-1".into(),
                version: "0.1.0".into(),
                commit: None,
                no_project_work: false,
                ..Default::default()
            }),
            saved_token: true,
            at_ms: state.now_ms,
        });
        state.apply_hub_event(HubEvent::SyncStatusUpdated {
            status: SyncStatus {
                on: true,
                hub_name: Some("mini".into()),
                state: SyncState::UpToDate,
                waiting: 0,
                clashes: 0,
                ..SyncStatus::default()
            },
        });

        let bundle = TokenBundle::embedded();
        let engine = FontEngine::new();
        let viewport = Size::new(1280.0, 820.0);

        let collapsed_tokens = bundle.resolve(ThemeMode::Dark, AccentName::Indigo, 3);
        let collapsed_frame = render_view(
            &state,
            &collapsed_tokens,
            viewport,
            ViewMode::Main,
            0.0,
            None,
            None,
            0,
            &engine,
        );
        let collapsed_status = collapsed_frame
            .ui_tree
            .find_by_test_id("hub-status")
            .expect("hub-status node when collapsed");
        assert_eq!(collapsed_status.label, "In step with mini");
        assert!(collapsed_frame
            .ui_tree
            .find_by_test_id("hub-pair-phone")
            .is_none());

        state
            .features
            .settings
            .draft
            .expanded_workers
            .insert(super::HUB_EXPAND_ID.into());

        for theme in [ThemeMode::Dark, ThemeMode::Light] {
            let tokens = bundle.resolve(theme, AccentName::Indigo, 3);
            let frame = render_view(
                &state,
                &tokens,
                viewport,
                ViewMode::Main,
                0.0,
                None,
                None,
                0,
                &engine,
            );
            let status = frame
                .ui_tree
                .find_by_test_id("hub-status")
                .expect("hub-status node");
            assert_eq!(status.label, "In step with mini");
            let has_description = frame.ui_tree.nodes.iter().any(|n| {
                n.label
                    .contains("Keeps this Mac's threads in step with a Roger that is always on.")
            });
            assert!(has_description, "missing updated Hub description in {theme:?}");
            let has_old_text = frame
                .ui_tree
                .nodes
                .iter()
                .any(|n| n.label.contains("Syncing is not available yet"));
            assert!(!has_old_text, "old placeholder text still rendered");
        }

        let render = |state: &AppState| {
            let tokens = bundle.resolve(ThemeMode::Dark, AccentName::Indigo, 3);
            render_view(state, &tokens, viewport, ViewMode::Main, 0.0, None, None, 0, &engine)
        };
        assert!(render(&state).ui_tree.find_by_test_id("hub-pair-phone").is_some());
        state.apply_action(roger_core::UiAction::Custom("hub:pair-phone".into()));
        state.apply_response(
            &roger_protocol::HubCommand::OpenPhoneApp {}.into(),
            roger_protocol::ApiResponse::Hub(roger_protocol::HubReply::OpenPhoneApp(Box::new(
                roger_protocol::PhoneApp {
                    hub_name: "mini".into(),
                    url: "https://mini.ts.net:8443/m/".into(),
                    code: "ABCD-EFGH".into(),
                    expires_at: state.now_ms / 1_000 + 300,
                },
            ))),
        );
        let code = |state: &AppState| {
            let frame = render(state);
            frame.ui_tree.find_by_test_id("hub-phone-code").map(|n| n.label.clone())
        };
        assert_eq!(code(&state).as_deref(), Some("Pairing code ABCD-EFGH"));
        state.now_ms += 301_000;
        assert_eq!(code(&state), None);

        state.apply_hub_event(HubEvent::SyncUnsupported);
        let tokens = bundle.resolve(ThemeMode::Dark, AccentName::Indigo, 3);
        let frame = render_view(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            None,
            None,
            0,
            &engine,
        );
        let status = frame
            .ui_tree
            .find_by_test_id("hub-status")
            .expect("hub-status node");
        assert_eq!(status.label, "Update Roger to sync.");
    }

    #[test]
    fn routing_mode_control_renders_and_updates_in_dark_and_light() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.this_machine.hub = true;
        state.this_machine.role = roger_protocol::MachineRole::Hub;
        state.settings_open = true;
        state.settings_section = SettingsSection::Workers;

        let bundle = TokenBundle::embedded();
        let engine = FontEngine::new();
        let viewport = Size::new(1280.0, 820.0);

        for theme in [ThemeMode::Dark, ThemeMode::Light] {
            let tokens = bundle.resolve(theme, AccentName::Indigo, 3);
            state.settings = None;
            let frame = render_view(
                &state,
                &tokens,
                viewport,
                ViewMode::Main,
                0.0,
                None,
                None,
                0,
                &engine,
            );
            assert!(
                frame.ui_tree.find_by_test_id("workers-routing-mode").is_some(),
                "missing workers-routing-mode in {theme:?}"
            );
            let balanced = frame
                .ui_tree
                .find_by_test_id("workers-routing-mode-balanced")
                .expect("balanced option");
            assert!(balanced.selected, "Balanced should be active by default in {theme:?}");

            state.settings = Some(AppSettings {
                node_routing_mode: NodeRoutingMode::PreferWorkers,
                ..Default::default()
            });
            let frame = render_view(
                &state,
                &tokens,
                viewport,
                ViewMode::Main,
                0.0,
                None,
                None,
                0,
                &engine,
            );
            let prefer = frame
                .ui_tree
                .find_by_test_id("workers-routing-mode-prefer-workers")
                .expect("prefer workers option");
            assert!(prefer.selected, "Prefer workers should be selected in {theme:?}");
            let balanced = frame
                .ui_tree
                .find_by_test_id("workers-routing-mode-balanced")
                .expect("balanced option");
            assert!(!balanced.selected, "Balanced should not be selected in {theme:?}");
        }
    }

    #[test]
    fn worker_card_renders_thread_limit_load_stage_and_memory_metrics() {
        use roger_protocol::{LoadCaps, LoadStage, WorkerLoad};

        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.this_machine.hub = true;
        state.this_machine.role = roger_protocol::MachineRole::Hub;
        state.settings_open = true;
        state.settings_section = SettingsSection::Workers;
        state.workers = vec![
            WorkerNodeView {
                id: "mini".to_string(),
                name: "Mac Mini".to_string(),
                enabled: true,
                status: WorkerNodeStatus::Online,
                max_slots_override: Some(6),
                telemetry: WorkerTelemetry {
                    active_slots: 1,
                    max_slots: 4,
                    cpu_pct: 88.0,
                    gpu_pct: Some(72.0),
                    gpu_mem_used_mb: Some(4096),
                    gpu_mem_total_mb: Some(16384),
                    ram_pct: 65.0,
                    ram_used_gb: 20.8,
                    ram_total_gb: 32.0,
                    load: Some(WorkerLoad {
                        stage: LoadStage::Holding,
                        reason: Some("CPU at 88% (cap 85%)".to_string()),
                        since: None,
                        caps: LoadCaps {
                            cpu_pct: 85,
                            gpu_pct: 85,
                            ram_pct: 85,
                        },
                    }),
                    ..Default::default()
                },
                ..Default::default()
            },
            WorkerNodeView {
                id: "studio".to_string(),
                name: "Mac Studio".to_string(),
                enabled: true,
                status: WorkerNodeStatus::Online,
                max_slots_override: None,
                telemetry: WorkerTelemetry {
                    active_slots: 2,
                    max_slots: 8,
                    cpu_pct: 32.0,
                    gpu_pct: None,
                    ram_pct: 40.0,
                    ram_used_gb: 25.6,
                    ram_total_gb: 64.0,
                    load: Some(WorkerLoad {
                        stage: LoadStage::Open,
                        reason: None,
                        since: None,
                        caps: LoadCaps {
                            cpu_pct: 90,
                            gpu_pct: 85,
                            ram_pct: 85,
                        },
                    }),
                    ..Default::default()
                },
                ..Default::default()
            },
        ];

        state
            .features
            .settings
            .draft
            .expanded_workers
            .extend(["mini".into(), "studio".into()]);

        let bundle = TokenBundle::embedded();
        let tokens = bundle.resolve(ThemeMode::Dark, AccentName::Indigo, 3);
        let engine = FontEngine::new();
        let frame = render_view(
            &state,
            &tokens,
            Size::new(1280.0, 1200.0),
            ViewMode::Main,
            0.0,
            None,
            None,
            0,
            &engine,
        );

        let mini = frame
            .ui_tree
            .find_by_test_id("settings-field-worker-max-slots-mini")
            .expect("mini thread limit field");
        assert_eq!(mini.label, "Thread limit");
        assert_eq!(mini.value.as_deref(), Some("6"));

        let studio = frame
            .ui_tree
            .find_by_test_id("settings-field-worker-max-slots-studio")
            .expect("studio thread limit field");
        assert_eq!(studio.label, "Thread limit");
        assert_eq!(studio.value.as_deref(), Some(""));

        let mini_running = frame
            .ui_tree
            .find_by_test_id("worker-metric-running-mini")
            .expect("mini running metric");
        assert_eq!(mini_running.label, "Running");
        assert_eq!(mini_running.value.as_deref(), Some("1/6"));

        let studio_running = frame
            .ui_tree
            .find_by_test_id("worker-metric-running-studio")
            .expect("studio running metric");
        assert_eq!(studio_running.label, "Running");
        assert_eq!(studio_running.value.as_deref(), Some("2 · Auto"));

        let mini_stage = frame
            .ui_tree
            .find_by_test_id("worker-load-stage-mini")
            .expect("mini load stage");
        assert_eq!(mini_stage.label, "Holding");
        let mini_reason = frame
            .ui_tree
            .find_by_test_id("worker-load-reason-mini")
            .expect("mini load reason");
        assert!(mini_reason.label.contains("CPU at 88% (cap 85%)"));

        let studio_stage = frame
            .ui_tree
            .find_by_test_id("worker-load-stage-studio")
            .expect("studio load stage");
        assert_eq!(studio_stage.label, "Open");
        assert!(frame.ui_tree.find_by_test_id("worker-load-reason-studio").is_none());

        let mini_gpu = frame
            .ui_tree
            .find_by_test_id("worker-metric-gpu-mini")
            .expect("mini gpu metric");
        assert_eq!(mini_gpu.value.as_deref(), Some("72% (4.0/16 GB)"));
        assert!(frame.ui_tree.find_by_test_id("worker-metric-gpu-studio").is_none());

        let mini_ram = frame
            .ui_tree
            .find_by_test_id("worker-metric-ram-mini")
            .expect("mini ram metric");
        assert_eq!(mini_ram.value.as_deref(), Some("65% (21/32 GB)"));
    }

    #[test]
    fn worker_mismatch_comparison_errors_and_manual_guidance_render_in_dark_and_light() {
        use roger_core::Role;
        use roger_protocol::{
            WorkerCapabilities, WorkerHubBuildInfo, WorkerMismatchKind, WorkerUpdateState,
            WorkerUpdateStatus,
        };

        let hub_build = WorkerHubBuildInfo {
            version: "0.2.0".into(),
            commit: Some("fedcba987654".into()),
            build_id: Some("9988776655443322".into()),
            protocol_version: 2,
            os: "macos".into(),
            arch: "aarch64".into(),
            ..Default::default()
        };

        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.this_machine.hub = true;
        state.this_machine.role = roger_protocol::MachineRole::Hub;
        state.settings_open = true;
        state.settings_section = SettingsSection::Workers;
        state.workers = vec![
            WorkerNodeView {
                id: "healthy".into(),
                name: "Healthy Mini".into(),
                enabled: true,
                status: WorkerNodeStatus::Online,
                config_in_sync: true,
                capabilities: WorkerCapabilities {
                    worker_version: Some("0.2.0".into()),
                    commit: Some("fedcba987654".into()),
                    build_id: Some("9988776655443322".into()),
                    protocol_version: Some(2),
                    os: Some("macos".into()),
                    arch: Some("aarch64".into()),
                    ..Default::default()
                },
                hub_build: Some(hub_build.clone()),
                ..Default::default()
            },
            WorkerNodeView {
                id: "failed".into(),
                name: "Failed Mini".into(),
                enabled: true,
                status: WorkerNodeStatus::Online,
                update_available: true,
                mismatch: Some(WorkerMismatchKind::BuildMismatch),
                capabilities: WorkerCapabilities {
                    worker_version: Some("0.1.0".into()),
                    commit: Some("1234567890ab".into()),
                    build_id: Some("1a2b3c4d5e6f7788".into()),
                    protocol_version: Some(2),
                    os: Some("macos".into()),
                    arch: Some("aarch64".into()),
                    ..Default::default()
                },
                hub_build: Some(hub_build.clone()),
                update_status: WorkerUpdateStatus {
                    state: WorkerUpdateState::Failed,
                    error: Some("HTTP 500 binary verification failed".into()),
                    attempts: 3,
                    next_retry_at: None,
                    ..Default::default()
                },
                ..Default::default()
            },
            WorkerNodeView {
                id: "waiting".into(),
                name: "Busy Studio".into(),
                enabled: true,
                status: WorkerNodeStatus::Online,
                update_available: true,
                mismatch: Some(WorkerMismatchKind::BuildMismatch),
                capabilities: WorkerCapabilities {
                    worker_version: Some("0.1.0".into()),
                    build_id: None,
                    protocol_version: Some(2),
                    ..Default::default()
                },
                hub_build: Some(hub_build.clone()),
                update_status: WorkerUpdateStatus {
                    state: WorkerUpdateState::WaitingForIdle,
                    target_build_id: Some("9988776655443322".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
            WorkerNodeView {
                id: "uploading".into(),
                name: "Uploading Air".into(),
                enabled: true,
                status: WorkerNodeStatus::Online,
                update_available: true,
                mismatch: Some(WorkerMismatchKind::BuildMismatch),
                hub_build: Some(hub_build.clone()),
                update_status: WorkerUpdateStatus {
                    state: WorkerUpdateState::Uploading,
                    target_build_id: Some("9988776655443322".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
            WorkerNodeView {
                id: "restarting".into(),
                name: "Restarting Pro".into(),
                enabled: true,
                status: WorkerNodeStatus::Offline,
                last_error: Some("Worker disconnected".into()),
                update_available: true,
                mismatch: Some(WorkerMismatchKind::BuildMismatch),
                hub_build: Some(hub_build.clone()),
                update_status: WorkerUpdateStatus {
                    state: WorkerUpdateState::Restarting,
                    target_build_id: Some("9988776655443322".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
            WorkerNodeView {
                id: "old404".into(),
                name: "Legacy 404".into(),
                enabled: true,
                status: WorkerNodeStatus::Online,
                mismatch: Some(WorkerMismatchKind::MissingBuildId),
                hub_build: Some(hub_build.clone()),
                update_status: WorkerUpdateStatus {
                    state: WorkerUpdateState::Unsupported,
                    error: Some("HTTP 404 Not Found".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
            WorkerNodeView {
                id: "no501".into(),
                name: "Disabled 501".into(),
                enabled: true,
                status: WorkerNodeStatus::Online,
                mismatch: Some(WorkerMismatchKind::ProtocolMismatch),
                capabilities: WorkerCapabilities {
                    can_self_update: Some(false),
                    protocol_version: Some(1),
                    ..Default::default()
                },
                hub_build: Some(hub_build.clone()),
                update_status: WorkerUpdateStatus {
                    state: WorkerUpdateState::Unsupported,
                    error: Some("HTTP 501 self-update disabled".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
            WorkerNodeView {
                id: "linux".into(),
                name: "Linux Box".into(),
                enabled: true,
                status: WorkerNodeStatus::Online,
                mismatch: Some(WorkerMismatchKind::PlatformMismatch),
                capabilities: WorkerCapabilities {
                    worker_version: Some("0.1.0".into()),
                    os: Some("linux".into()),
                    arch: Some("x86_64".into()),
                    ..Default::default()
                },
                hub_build: Some(hub_build),
                ..Default::default()
            },
        ];

        state.features.settings.draft.expanded_workers.extend([
            "healthy".into(),
            "failed".into(),
            "waiting".into(),
            "uploading".into(),
            "restarting".into(),
            "old404".into(),
            "no501".into(),
            "linux".into(),
        ]);

        let bundle = TokenBundle::embedded();
        let engine = FontEngine::new();
        let viewport = Size::new(1280.0, 2400.0);

        for theme in [ThemeMode::Dark, ThemeMode::Light] {
            let tokens = bundle.resolve(theme, AccentName::Indigo, 3);
            let frame = render_view(
                &state,
                &tokens,
                viewport,
                ViewMode::Main,
                0.0,
                None,
                None,
                0,
                &engine,
            );

            let healthy_cmp = frame
                .ui_tree
                .find_by_test_id("worker-build-compare-healthy")
                .expect("healthy summary");
            assert!(healthy_cmp.label.contains("v0.2.0"));
            assert!(healthy_cmp.label.contains("build 99887766"));
            assert!(healthy_cmp.label.contains("proto v2"));

            let failed_cmp = frame
                .ui_tree
                .find_by_test_id("worker-build-compare-failed")
                .expect("failed compare");
            assert!(failed_cmp
                .label
                .contains("v0.1.0 · 1234567 · build 1a2b3c4d · proto v2 · macos/aarch64"));
            assert!(failed_cmp
                .label
                .contains("v0.2.0 · fedcba9 · build 99887766 · proto v2 · macos/aarch64"));

            let err = frame
                .ui_tree
                .find_by_test_id("worker-update-error-failed")
                .expect("failed error banner");
            assert_eq!(err.role, Role::Alert);
            assert!(err.label.contains("HTTP 500 binary verification failed"));
            assert!(err.label.contains("3 attempts"));
            assert!(err.label.contains("paused"));
            assert!(frame
                .ui_tree
                .find_by_test_id("worker-retry-inline-failed")
                .is_some());
            let retry_btn = frame
                .ui_tree
                .find_by_test_id("worker-upgrade-failed")
                .expect("retry button");
            assert_eq!(retry_btn.label, "Retry update");

            let waiting_cmp = frame
                .ui_tree
                .find_by_test_id("worker-build-compare-waiting")
                .expect("waiting compare");
            assert!(waiting_cmp.label.contains("build unknown"));
            let waiting_banner = frame
                .ui_tree
                .find_by_test_id("worker-update-state-waiting")
                .expect("waiting banner");
            assert!(waiting_banner.label.contains("waiting for active threads"));

            let uploading_btn = frame
                .ui_tree
                .find_by_test_id("worker-upgrade-uploading")
                .expect("uploading btn");
            assert_eq!(uploading_btn.label, "Updating…");
            assert!(uploading_btn.disabled);
            assert!(frame
                .ui_tree
                .find_by_test_id("worker-update-state-uploading")
                .is_some());

            let restarting_btn = frame
                .ui_tree
                .find_by_test_id("worker-upgrade-restarting")
                .expect("restarting btn");
            assert_eq!(restarting_btn.label, "Restarting…");
            assert!(restarting_btn.disabled);
            assert!(frame
                .ui_tree
                .find_by_test_id("worker-update-state-restarting")
                .is_some());
            assert!(
                !frame
                    .ui_tree
                    .nodes
                    .iter()
                    .any(|n| n.role == Role::Alert && n.label.contains("Worker disconnected")),
                "restarting worker must not show a disconnect alert banner"
            );

            let old404 = frame
                .ui_tree
                .find_by_test_id("worker-manual-update-old404")
                .expect("404 guidance");
            assert!(old404.label.contains("HTTP 404"));
            assert!(frame
                .ui_tree
                .find_by_test_id("worker-copy-update-old404")
                .is_some());
            assert!(frame
                .ui_tree
                .find_by_test_id("worker-upgrade-old404")
                .is_none());

            let no501 = frame
                .ui_tree
                .find_by_test_id("worker-manual-update-no501")
                .expect("501 guidance");
            assert!(no501.label.contains("501"));
            assert!(frame
                .ui_tree
                .find_by_test_id("worker-copy-update-no501")
                .is_some());

            let linux = frame
                .ui_tree
                .find_by_test_id("worker-manual-update-linux")
                .expect("platform mismatch guidance");
            assert!(linux.label.contains("linux/x86_64"));
            assert!(linux.label.contains("macos/aarch64"));
            assert!(frame
                .ui_tree
                .find_by_test_id("worker-upgrade-linux")
                .is_none());

            let tab_badge = frame
                .ui_tree
                .find_by_test_id("settings-nav-workers-badge")
                .expect("workers tab badge");
            assert_eq!(tab_badge.label, "7");

            let main_banner = frame
                .ui_tree
                .find_by_test_id("version-mismatch-banner")
                .expect("main window mismatch banner");
            assert_eq!(main_banner.role, Role::Alert);
        }
    }

    #[test]
    fn routing_instructions_field_suggest_button_and_hardware_summary_render() {
        use roger_protocol::WorkerCapabilities;
        use roger_state::features::settings::field;

        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.this_machine.hub = true;
        state.this_machine.role = roger_protocol::MachineRole::Hub;
        state.settings_open = true;
        state.settings_section = SettingsSection::Workers;
        state.settings = Some(AppSettings {
            node_routing_instructions: "Send GPU rendering to Omarchy.".to_string(),
            ..Default::default()
        });

        let bundle = TokenBundle::embedded();
        let tokens = bundle.resolve(ThemeMode::Dark, AccentName::Indigo, 3);
        let engine = FontEngine::new();
        let viewport = Size::new(1280.0, 1200.0);

        let frame = render_view(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            None,
            None,
            0,
            &engine,
        );
        let field_node = frame
            .ui_tree
            .find_by_test_id(field::NODE_ROUTING_INSTRUCTIONS)
            .expect("routing instructions field");
        assert_eq!(
            field_node.value.as_deref(),
            Some("Send GPU rendering to Omarchy.")
        );
        let suggest_disabled = frame
            .ui_tree
            .find_by_test_id("workers-suggest-routing")
            .expect("suggest defaults button");
        assert!(suggest_disabled.disabled);
        assert_eq!(suggest_disabled.label, "Suggest defaults");

        state.workers = vec![WorkerNodeView {
            id: "omarchy".to_string(),
            name: "Omarchy Box".to_string(),
            enabled: true,
            status: WorkerNodeStatus::Online,
            capabilities: WorkerCapabilities {
                gpu_model: Some("RTX 4090".to_string()),
                gpu_vram_mb: Some(24576),
                cpu_model: Some("AMD Ryzen 9 7950X".to_string()),
                ..Default::default()
            },
            ..Default::default()
        }];
        state
            .features
            .settings
            .draft
            .expanded_workers
            .insert("omarchy".into());
        let frame = render_view(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            None,
            None,
            0,
            &engine,
        );
        let suggest_enabled = frame
            .ui_tree
            .find_by_test_id("workers-suggest-routing")
            .expect("suggest defaults button");
        assert!(!suggest_enabled.disabled);
        let hardware = frame
            .ui_tree
            .find_by_test_id("worker-hardware-omarchy")
            .expect("worker hardware summary");
        assert_eq!(hardware.label, "RTX 4090 (24GB) · AMD Ryzen 9 7950X");
    }

    #[test]
    fn github_tokens_and_projects_folders_sections_render() {
        use roger_protocol::{
            WorkerCapabilities, WorkerGithubTokenStatus, WorkerGithubTokenView,
        };
        use roger_state::features::settings::field;
        use std::collections::BTreeMap;

        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.this_machine.hub = true;
        state.this_machine.role = roger_protocol::MachineRole::Hub;
        state.settings_open = true;
        state.settings_section = SettingsSection::Workers;
        state.settings = Some(AppSettings {
            projects_root: "~/Documents/work".to_string(),
            ..Default::default()
        });
        state.features.settings.worker_github_tokens = vec![
            WorkerGithubTokenView {
                owner: "acme".to_string(),
                expires_at: Some("2027-03-01T00:00:00Z".to_string()),
                updated_at: "2026-12-28T00:00:00Z".to_string(),
                inaccessible_repos: vec!["acme/private-app".to_string()],
                status: WorkerGithubTokenStatus::Valid,
            },
            WorkerGithubTokenView {
                owner: "oldorg".to_string(),
                expires_at: None,
                updated_at: "2026-01-01T00:00:00Z".to_string(),
                inaccessible_repos: Vec::new(),
                status: WorkerGithubTokenStatus::Expired,
            },
        ];
        let mut repo_paths = BTreeMap::new();
        repo_paths.insert("p1".to_string(), "/Users/dev/coding/app".to_string());
        repo_paths.insert("p2".to_string(), "/Users/dev/coding/api".to_string());
        state.workers = vec![
            WorkerNodeView {
                id: "mini".to_string(),
                name: "Mac Mini".to_string(),
                enabled: true,
                status: WorkerNodeStatus::Online,
                capabilities: WorkerCapabilities {
                    projects_root: Some("~/src".to_string()),
                    repo_paths,
                    ..Default::default()
                },
                ..Default::default()
            },
            WorkerNodeView {
                id: "offline-box".to_string(),
                name: "Offline Box".to_string(),
                enabled: true,
                status: WorkerNodeStatus::Offline,
                capabilities: WorkerCapabilities::default(),
                ..Default::default()
            },
        ];

        let bundle = TokenBundle::embedded();
        let tokens = bundle.resolve(ThemeMode::Dark, AccentName::Indigo, 3);
        let engine = FontEngine::new();
        let frame = render_view(
            &state,
            &tokens,
            Size::new(1280.0, 2000.0),
            ViewMode::Main,
            0.0,
            None,
            None,
            0,
            &engine,
        );

        assert!(frame
            .ui_tree
            .find_by_test_id("workers-github-tokens")
            .is_some());
        assert!(frame
            .ui_tree
            .find_by_test_id("workers-github-create-token")
            .is_some());
        let acme_warn = frame
            .ui_tree
            .find_by_test_id("worker-github-token-inaccessible-acme")
            .expect("acme inaccessible repos warning");
        assert!(acme_warn
            .label
            .contains("Can't open acme/private-app. Add it to the token on GitHub."));
        let expired_warn = frame
            .ui_tree
            .find_by_test_id("worker-github-token-status-warning-oldorg")
            .expect("expired token warning");
        assert!(expired_warn.label.contains("expired"));
        assert!(frame
            .ui_tree
            .find_by_test_id("worker-github-token-replace-acme")
            .is_some());
        assert!(frame
            .ui_tree
            .find_by_test_id("worker-github-token-remove-acme")
            .is_some());
        let save_token_btn = frame
            .ui_tree
            .find_by_test_id("worker-github-token-save")
            .expect("save token button");
        assert!(save_token_btn.disabled);

        let local_field = frame
            .ui_tree
            .find_by_test_id(field::PROJECTS_ROOT)
            .expect("local projects root field");
        assert_eq!(local_field.value.as_deref(), Some("~/Documents/work"));
        assert!(frame
            .ui_tree
            .find_by_test_id("workers-projects-folder-local-browse")
            .is_some());
        assert!(frame
            .ui_tree
            .find_by_test_id("workers-projects-folder-local-save")
            .is_some());

        let mini_field = frame
            .ui_tree
            .find_by_test_id(&field::worker_projects_root("mini"))
            .expect("mini projects root field");
        assert_eq!(mini_field.value.as_deref(), Some("~/src"));
        assert!(!mini_field.disabled);
        let mini_save = frame
            .ui_tree
            .find_by_test_id("worker-projects-folder-save-mini")
            .expect("mini save button");
        assert!(!mini_save.disabled);
        let mini_count = frame
            .ui_tree
            .find_by_test_id("worker-projects-repos-count-mini")
            .expect("mini repo count");
        assert_eq!(mini_count.label, "2 repos cloned");

        let offline_field = frame
            .ui_tree
            .find_by_test_id(&field::worker_projects_root("offline-box"))
            .expect("offline projects root field");
        assert_eq!(offline_field.value.as_deref(), Some("~/coding"));
        assert!(offline_field.disabled);
        let offline_save = frame
            .ui_tree
            .find_by_test_id("worker-projects-folder-save-offline-box")
            .expect("offline save button");
        assert!(offline_save.disabled);
        assert!(frame
            .ui_tree
            .find_by_test_id("worker-projects-offline-offline-box")
            .is_some());
    }

    #[test]
    fn no_project_work_badge_and_toggles_render_for_workers_and_hub() {
        use roger_core::{SettingsAction, UiAction};
        use roger_protocol::{ApiCommand, ApiResponse, HubCommand, HubReply};

        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.this_machine.hub = false;
        state.this_machine.role = roger_protocol::MachineRole::Member;
        state.settings_open = true;
        state.settings_section = SettingsSection::Workers;
        state.settings = Some(AppSettings {
            local_no_project_work: true,
            ..Default::default()
        });
        state.workers = vec![
            WorkerNodeView {
                id: "pi".to_string(),
                name: "Raspberry Pi".to_string(),
                enabled: true,
                status: WorkerNodeStatus::Online,
                no_project_work: true,
                max_slots_override: Some(4),
                telemetry: WorkerTelemetry {
                    active_slots: 1,
                    ..Default::default()
                },
                ..Default::default()
            },
            WorkerNodeView {
                id: "mini".to_string(),
                name: "Mac Mini".to_string(),
                enabled: true,
                status: WorkerNodeStatus::Online,
                no_project_work: false,
                ..Default::default()
            },
        ];

        let bundle = TokenBundle::embedded();
        let engine = FontEngine::new();
        let viewport = Size::new(1280.0, 2000.0);

        for theme in [ThemeMode::Dark, ThemeMode::Light] {
            let tokens = bundle.resolve(theme, AccentName::Indigo, 3);
            let frame = render_view(
                &state,
                &tokens,
                viewport,
                ViewMode::Main,
                0.0,
                None,
                None,
                0,
                &engine,
            );

            let pi_badge = frame
                .ui_tree
                .find_by_test_id("worker-no-project-work-badge-pi")
                .expect("pi no_project_work badge");
            assert_eq!(pi_badge.label, "Machine actions only");
            assert!(frame
                .ui_tree
                .find_by_test_id("worker-no-project-work-badge-mini")
                .is_none());

            let pi_slots = frame
                .ui_tree
                .find_by_test_id("worker-slots-summary-pi")
                .expect("pi slots summary");
            assert_eq!(pi_slots.label, "1/4");
            let mini_slots = frame
                .ui_tree
                .find_by_test_id("worker-slots-summary-mini")
                .expect("mini slots summary");
            assert_eq!(mini_slots.label, "0 · Auto");

            let pi_toggle = frame
                .ui_tree
                .find_by_test_id("worker-no-project-work-pi")
                .expect("pi toggle on collapsed header");
            assert_eq!(pi_toggle.label, "Machine actions only (no project work)");
            assert_eq!(pi_toggle.checked, Some(true));
            assert!(!pi_toggle.disabled);

            let mini_toggle = frame
                .ui_tree
                .find_by_test_id("worker-no-project-work-mini")
                .expect("mini toggle on collapsed header");
            assert_eq!(mini_toggle.checked, Some(false));
            assert!(!mini_toggle.disabled);

            assert!(frame
                .ui_tree
                .find_by_test_id("worker-autosync-pi")
                .is_none());
            assert!(frame
                .ui_tree
                .find_by_test_id("worker-toggle-pi")
                .is_some());

            let local_toggle = frame
                .ui_tree
                .find_by_test_id("local-no-project-work")
                .expect("this mac local_no_project_work toggle");
            assert_eq!(local_toggle.checked, Some(true));
            assert!(!local_toggle.disabled);

            let hub_toggle = frame
                .ui_tree
                .find_by_test_id("hub-no-project-work")
                .expect("hub remote toggle");
            assert_eq!(hub_toggle.checked, Some(false));
            assert!(hub_toggle.disabled);
        }

        state.apply_hub_event(HubEvent::ConnectFinished {
            address: "http://100.64.1.2:47821".into(),
            outcome: HubProbeOutcome::Connected(HubInfo {
                hub: true,
                name: "Studio Hub".into(),
                machine_id: "m-hub".into(),
                version: "0.1.0".into(),
                commit: None,
                no_project_work: false,
                ..Default::default()
            }),
            saved_token: true,
            at_ms: 1_798_365_900_000,
        });
        state.apply_action(UiAction::from(SettingsAction::ToggleWorkerExpanded(
            "pi".into(),
        )));

        let tokens = bundle.resolve(ThemeMode::Dark, AccentName::Indigo, 3);
        let frame = render_view(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            None,
            None,
            0,
            &engine,
        );
        let hub_toggle = frame
            .ui_tree
            .find_by_test_id("hub-no-project-work")
            .expect("connected hub remote toggle");
        assert!(!hub_toggle.disabled);
        assert_eq!(hub_toggle.checked, Some(false));
        assert!(frame
            .ui_tree
            .find_by_test_id("worker-autosync-pi")
            .is_some());
        assert!(frame
            .ui_tree
            .find_by_test_id("worker-autosync-mini")
            .is_none());

        let cmd = ApiCommand::from(HubCommand::SetProjectWork {
            no_project_work: true,
        });
        state.apply_response(
            &cmd,
            ApiResponse::Hub(HubReply::SetProjectWork(Box::new(HubInfo {
                hub: true,
                name: "Studio Hub".into(),
                machine_id: "m-hub".into(),
                version: "0.1.0".into(),
                commit: None,
                no_project_work: true,
                ..Default::default()
            }))),
        );
        assert!(!state.offers_hub());
        let frame = render_view(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            None,
            None,
            0,
            &engine,
        );
        let hub_toggle = frame
            .ui_tree
            .find_by_test_id("hub-no-project-work")
            .expect("updated hub remote toggle");
        assert_eq!(hub_toggle.checked, Some(true));

        state.this_machine.hub = true;
        state.this_machine.role = roger_protocol::MachineRole::Hub;
        state.this_machine.name = "Mac Mini".into();
        let frame = render_view(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            None,
            None,
            0,
            &engine,
        );
        assert!(frame
            .ui_tree
            .find_by_test_id("local-no-project-work")
            .is_none());
        let hub_toggle = frame
            .ui_tree
            .find_by_test_id("hub-no-project-work")
            .expect("this-machine hub toggle");
        assert!(!hub_toggle.disabled);
        assert_eq!(hub_toggle.checked, Some(true));
    }
}
