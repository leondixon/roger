use super::shell::{body, footer, head_with_controls, prose, row, CardButton};
use crate::features::widgets::banner;
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CardsAction, CursorKind, Edges, FontKind, FontWeight, IconKind, Role, Secrecy,
    TextAlign, TextStyle, UiAction, WorkerPairCardAction,
};
use roger_kit::{badge, divider, hstack, label, text_field, ButtonVariant, FieldProps, Tone};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::{
    WorkerCommand, WorkerMismatchKind, WorkerPairCard, WorkerPairCardStatus,
    WorkerPairProbePreview, WorkerPairProbeState,
};
use roger_state::features::cards::worker_pair::{
    worker_pair_name_field, worker_pair_projects_root_field, worker_pair_token_field,
    worker_pair_url_field,
};
use roger_state::DeckCard;

struct Card<'a, 'b> {
    ctx: &'a RenderCtx<'b>,
    card: &'a WorkerPairCard,
    busy: Option<WorkerCommand>,
    locked: bool,
}

pub fn build_worker_pair_card(
    ctx: &RenderCtx<'_>,
    base: Element,
    deck: &DeckCard,
    index: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let pair_card = deck
        .id
        .strip_prefix("worker_pair:")
        .and_then(|id| ctx.state.worker_pair_card(id));
    let Some(pair_card) = pair_card else {
        return base;
    };
    let busy = ctx.state.worker_pair_busy(&pair_card.id);
    let paired = matches!(pair_card.state, WorkerPairCardStatus::Paired { .. });
    let pairing = matches!(pair_card.state, WorkerPairCardStatus::Pairing)
        || matches!(busy, Some(WorkerCommand::SubmitPairCard { .. }));
    let checking = matches!(busy, Some(WorkerCommand::ProbePairCard { .. }));
    let locked = paired || pairing || busy.is_some();

    let view = Card {
        ctx,
        card: pair_card,
        busy,
        locked,
    };

    let display_name = ctx.state.effective_name(pair_card);
    let head_name = if display_name.trim().is_empty() {
        "Worker"
    } else {
        display_name
    };
    let mut details = vec![label(
        head_name,
        11.0,
        FontWeight::Medium,
        tokens.text_primary,
    )];
    if let Some(source) = pair_card
        .source_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        details.push(badge(format!("From: {source}"), Tone::Neutral, tokens));
    }

    let mut content = body(ctx, &format!("worker-pair-body-{}", pair_card.id));

    match &pair_card.state {
        WorkerPairCardStatus::Paired {
            updated_existing, ..
        } => {
            let msg = if *updated_existing {
                format!("Updated \"{}\" and reconnected.", pair_card.name)
            } else {
                format!("Paired \"{}\" — connected and online.", pair_card.name)
            };
            content = content.child(banner(
                ctx,
                "worker-pair-success",
                Tone::Success,
                "",
                &msg,
                Vec::new(),
            ));
        }
        _ => {
            if let Some(existing) = &pair_card.existing_worker {
                let msg = format!(
                    "Already paired as \"{}\" — clicking Update & reconnect will rotate its token and reconnect.",
                    existing.name
                );
                content = content.child(banner(
                    ctx,
                    "worker-pair-existing",
                    Tone::Warning,
                    "",
                    &msg,
                    Vec::new(),
                ));
            }
        }
    }

    if let Some(error) = ctx.state.worker_pair_error(pair_card) {
        content = content.child(banner(
            ctx,
            "worker-pair-error",
            Tone::Danger,
            "",
            &error,
            Vec::new(),
        ));
    }

    content = content
        .child(view.field_block(
            "worker-pair-name",
            "Name",
            &worker_pair_name_field(&pair_card.id),
            ctx.state.effective_name(pair_card),
            "e.g. Mac Studio",
            Secrecy::Open,
        ))
        .child(view.field_block(
            "worker-pair-url",
            "Worker URL",
            &worker_pair_url_field(&pair_card.id),
            ctx.state.effective_url(pair_card),
            "http://worker.tailnet:47822",
            Secrecy::Open,
        ));

    if let Some(node_row) = view.node_id_row() {
        content = content.child(node_row);
    }

    content = content
        .child(view.token_section())
        .child(view.field_block(
            "worker-pair-projects-root",
            "Projects folder on that machine",
            &worker_pair_projects_root_field(&pair_card.id),
            ctx.state.effective_projects_root(pair_card),
            "~/coding",
            Secrecy::Open,
        ))
        .child(view.auto_sync_checkbox());

    if let Some(WorkerPairProbeState::Passed(preview)) = &pair_card.probe {
        content = content.child(view.probe_preview(preview));
    }

    let (left, right) = if paired {
        (
            Vec::new(),
            vec![CardButton::new(
                "worker-pair-done",
                "Done",
                view.action(WorkerPairCardAction::Dismiss),
            )
            .variant(ButtonVariant::Primary)
            .enabled(view.busy.is_none())
            .build(ctx)],
        )
    } else {
        let check_label = if checking {
            "Checking…"
        } else {
            "Check connection"
        };
        let submit_label = if pairing {
            "Pairing…"
        } else if pair_card.existing_worker.is_some() {
            "Update & reconnect"
        } else {
            "Pair worker"
        };
        (
            vec![CardButton::new(
                "worker-pair-dismiss",
                "Not now",
                view.action(WorkerPairCardAction::Dismiss),
            )
            .variant(ButtonVariant::Ghost)
            .enabled(!locked)
            .build(ctx)],
            vec![
                CardButton::new(
                    "worker-pair-check",
                    check_label,
                    view.action(WorkerPairCardAction::Probe),
                )
                .variant(ButtonVariant::Secondary)
                .enabled(!locked)
                .build(ctx),
                CardButton::new(
                    "worker-pair-submit",
                    submit_label,
                    view.action(WorkerPairCardAction::Pair),
                )
                .variant(ButtonVariant::Primary)
                .enabled(!locked)
                .build(ctx),
            ],
        )
    };

    base.child(head_with_controls(
        ctx,
        "Pair worker",
        tokens.accent_text,
        details,
        None,
        (index, total),
    ))
    .child(divider(tokens))
    .child(content)
    .child(divider(tokens))
    .child(footer(left, right))
}

impl Card<'_, '_> {
    fn action(&self, action: WorkerPairCardAction) -> UiAction {
        CardsAction::WorkerPair {
            card_id: self.card.id.clone(),
            action,
        }
        .into()
    }

    fn subtitle(&self, text: &str) -> Element {
        label(text, 11.0, FontWeight::SemiBold, self.ctx.tokens.text_muted)
    }

    fn field_block(
        &self,
        wrapper_test_id: &str,
        title: &str,
        field_id: &str,
        value: &str,
        placeholder: &str,
        secrecy: Secrecy,
    ) -> Element {
        let ctx = self.ctx;
        let tokens = ctx.tokens;
        let editor = text_field(
            ctx.ui,
            field_id,
            FieldProps {
                value: Some(value),
                placeholder,
                size: tokens.size_sm,
                on_submit: (!self.locked).then(|| self.action(WorkerPairCardAction::Pair)),
                secrecy,
                ..Default::default()
            },
            tokens,
        )
        .with_label(title)
        .with_disabled(self.locked);
        let border = if !self.locked && ctx.is_focused(field_id) {
            tokens.accent_border
        } else {
            tokens.border_medium
        };
        let input_box = Element::column(Role::Region)
            .with_test_id(wrapper_test_id)
            .with_style(LayoutStyle::column().w_full().px(8.0).py(6.0).shrink(0.0))
            .with_background(tokens.bg_composer)
            .with_border(Border::new(1.0, border))
            .with_radius(tokens.radius_sm)
            .child(editor);
        let input_box = if self.locked {
            input_box.with_effects(0.65, 0.0, 0.0)
        } else {
            input_box
        };
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().gap(5.0).shrink(0.0))
            .child(self.subtitle(title))
            .child(input_box)
    }

    fn node_id_row(&self) -> Option<Element> {
        let tokens = self.ctx.tokens;
        let probe_preview = match &self.card.probe {
            Some(WorkerPairProbeState::Passed(preview)) => Some(preview.as_ref()),
            _ => None,
        };
        let node_id = probe_preview
            .map(|p| p.node_id.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| self.card.node_id.as_deref().filter(|s| !s.is_empty()))?;
        let matches = probe_preview.and_then(|p| p.node_id_matches);

        let mut line = row().child(self.subtitle("Node ID")).child(
            Element::text(
                node_id,
                TextStyle {
                    font: FontKind::Mono,
                    size: 11.5,
                    weight: FontWeight::Medium,
                    line_height: 1.3,
                    color: tokens.text_primary,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .with_style(LayoutStyle::default().shrink(0.0)),
        );

        match matches {
            Some(true) => {
                line = line.child(
                    hstack(4.0)
                        .with_style(LayoutStyle::row().gap(4.0).align(Align::Center).shrink(0.0))
                        .child(Element::icon(IconKind::Check, tokens.success, 12.0))
                        .child(label("Verified", 11.0, FontWeight::Medium, tokens.success)),
                );
            }
            Some(false) => {
                line = line.child(
                    hstack(4.0)
                        .with_style(LayoutStyle::row().gap(4.0).align(Align::Center).shrink(0.0))
                        .child(Element::icon(IconKind::AlertTriangle, tokens.warning, 12.0))
                        .child(label("Mismatch", 11.0, FontWeight::Medium, tokens.warning)),
                );
            }
            None => {}
        }

        Some(line)
    }

    fn token_section(&self) -> Element {
        let ctx = self.ctx;
        let tokens = ctx.tokens;
        let replacing = ctx.state.is_replacing_token(&self.card.id);
        if self.card.has_token && !replacing {
            let preview = self
                .card
                .token_preview
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("••••••••");
            let preview_box = Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .px(10.0)
                        .py(7.0)
                        .align(Align::Center)
                        .justify(Justify::SpaceBetween)
                        .gap(8.0)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_elevated)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(tokens.radius_sm)
                .child(
                    hstack(8.0)
                        .with_style(LayoutStyle::row().gap(8.0).align(Align::Center).shrink(0.0))
                        .child(
                            Element::text(
                                preview,
                                TextStyle {
                                    font: FontKind::Mono,
                                    size: 12.0,
                                    weight: FontWeight::Medium,
                                    line_height: 1.3,
                                    color: tokens.text_primary,
                                    align: TextAlign::Left,
                                    wrap: false,
                                },
                            )
                            .with_style(LayoutStyle::default().shrink(0.0)),
                        )
                        .child(badge("Pre-filled", Tone::Success, tokens)),
                )
                .child(
                    CardButton::new(
                        "worker-pair-replace-token",
                        "Replace",
                        self.action(WorkerPairCardAction::StartReplaceToken),
                    )
                    .variant(ButtonVariant::Ghost)
                    .enabled(!self.locked)
                    .build(ctx),
                );
            return Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().gap(5.0).shrink(0.0))
                .child(self.subtitle("Pairing token"))
                .child(preview_box);
        }

        let mut col = Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0))
            .child(self.field_block(
                "worker-pair-token",
                "Pairing token",
                &worker_pair_token_field(&self.card.id),
                ctx.state.effective_token(&self.card.id),
                "Paste pairing token",
                Secrecy::Masked,
            ));
        if self.card.has_token {
            col = col.child(
                row().child(
                    CardButton::new(
                        "worker-pair-keep-token",
                        "Keep pre-filled",
                        self.action(WorkerPairCardAction::CancelReplaceToken),
                    )
                    .variant(ButtonVariant::Ghost)
                    .enabled(!self.locked)
                    .build(ctx),
                ),
            );
        }
        col
    }

    fn auto_sync_checkbox(&self) -> Element {
        let tokens = self.ctx.tokens;
        let checked = self.ctx.state.effective_auto_sync(self.card);
        let id = "worker-pair-autosync";
        let live = !self.locked;
        let active = live && (self.ctx.is_hovered(id) || self.ctx.is_focused(id));
        let box_el = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w(14.0)
                    .h(14.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_radius(4.0);
        let mark = if checked {
            box_el
                .with_background(tokens.accent_color)
                .child(Element::icon(IconKind::Check, tokens.text_on_accent, 10.0))
        } else {
            box_el.with_border(Border::new(1.5, tokens.text_muted))
        };
        let bg = if checked {
            tokens.accent_soft
        } else if active {
            tokens.bg_surface_hover
        } else {
            tokens.bg_surface
        };
        let title = "Auto-sync MCP servers & configs after pairing";
        let option = Element::row(Role::Switch)
            .with_test_id(id)
            .with_label(title)
            .with_checked(Some(checked))
            .with_disabled(!live)
            .with_focusable(live)
            .with_cursor(if live {
                CursorKind::Pointer
            } else {
                CursorKind::Default
            })
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(10.0)
                    .align(Align::Center)
                    .px(12.0)
                    .py(10.0)
                    .shrink(0.0),
            )
            .with_radius(tokens.radius_md)
            .with_border(Border::new(
                1.0,
                if checked {
                    tokens.accent_border
                } else {
                    tokens.border_medium
                },
            ))
            .with_background(bg)
            .child(mark)
            .child(label(title, 12.5, FontWeight::Medium, tokens.text_primary));
        if live {
            option.with_action(self.action(WorkerPairCardAction::ToggleAutoSync))
        } else {
            option.with_effects(0.65, 0.0, 0.0)
        }
    }

    fn probe_preview(&self, preview: &WorkerPairProbePreview) -> Element {
        let tokens = self.ctx.tokens;
        let caps = &preview.capabilities;
        let tel = &preview.telemetry;

        let hostname = if !preview.hostname.trim().is_empty() {
            Some(preview.hostname.as_str())
        } else {
            caps.hostname.as_deref().filter(|s| !s.trim().is_empty())
        };
        let os_arch = match (
            caps.os.as_deref().filter(|s| !s.is_empty()),
            caps.arch.as_deref().filter(|s| !s.is_empty()),
        ) {
            (Some(os), Some(arch)) => Some(format!("{os}/{arch}")),
            (Some(os), None) => Some(os.to_string()),
            (None, Some(arch)) => Some(arch.to_string()),
            (None, None) => None,
        };
        let version = caps
            .worker_version
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|v| format!("v{v}"));

        let mut header_parts = Vec::new();
        if let Some(host) = hostname {
            header_parts.push(host.to_string());
        }
        if let Some(platform) = os_arch {
            header_parts.push(platform);
        }
        if let Some(ver) = version {
            header_parts.push(ver);
        }

        let mut box_col = Element::column(Role::Region)
            .with_test_id("worker-pair-probe-preview")
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::xy(12.0, 10.0))
                    .gap(6.0)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_elevated)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(tokens.radius_md)
            .child(
                row()
                    .child(Element::icon(IconKind::Check, tokens.success, 13.0))
                    .child(label(
                        "Reachable",
                        12.0,
                        FontWeight::SemiBold,
                        tokens.success,
                    ))
                    .child(label(
                        if header_parts.is_empty() {
                            String::new()
                        } else {
                            format!("· {}", header_parts.join(" · "))
                        },
                        12.0,
                        FontWeight::Regular,
                        tokens.text_secondary,
                    )),
            );

        let mut hw_parts = Vec::new();
        if let Some(cpu) = caps.cpu_model.as_deref().filter(|s| !s.trim().is_empty()) {
            if tel.cpu_cores > 0 {
                hw_parts.push(format!("{cpu} ({} cores)", tel.cpu_cores));
            } else {
                hw_parts.push(cpu.to_string());
            }
        } else if tel.cpu_cores > 0 {
            hw_parts.push(format!("{} CPU cores", tel.cpu_cores));
        }
        if let Some(gpu) = caps.gpu_model.as_deref().filter(|s| !s.trim().is_empty()) {
            if let Some(vram_mb) = caps.gpu_vram_mb.filter(|&v| v > 0) {
                let gb = (vram_mb as f64) / 1024.0;
                hw_parts.push(format!("{gpu} ({gb:.0} GB VRAM)"));
            } else {
                hw_parts.push(gpu.to_string());
            }
        }
        if tel.ram_total_gb > 0.0 {
            hw_parts.push(format!("{:.0} GB RAM", tel.ram_total_gb));
        }
        if !hw_parts.is_empty() {
            box_col = box_col.child(prose(
                hw_parts.join(" · "),
                11.5,
                FontWeight::Regular,
                tokens.text_muted,
            ));
        }

        let agents: Vec<&str> = caps
            .agents
            .iter()
            .filter(|a| a.available)
            .map(|a| a.id.as_str())
            .collect();
        if !agents.is_empty() {
            let mut pills = Element::row(Role::Region).with_style(
                LayoutStyle::row()
                    .w_full()
                    .align(Align::Center)
                    .gap(6.0)
                    .shrink(0.0),
            );
            pills = pills.child(label("Agents:", 11.0, FontWeight::Medium, tokens.text_muted));
            for agent in agents {
                pills = pills.child(badge(agent, Tone::Accent, tokens));
            }
            box_col = box_col.child(pills);
        }

        if preview.node_id_matches == Some(false) {
            box_col = box_col.child(prose(
                "Warning: reported node ID does not match the expected worker node ID.",
                11.5,
                FontWeight::Medium,
                tokens.warning,
            ));
        }
        if let Some(mismatch) = preview.mismatch {
            box_col = box_col.child(prose(
                mismatch_warning(mismatch),
                11.5,
                FontWeight::Medium,
                tokens.warning,
            ));
        }

        box_col
    }
}

fn mismatch_warning(kind: WorkerMismatchKind) -> &'static str {
    match kind {
        WorkerMismatchKind::ProtocolMismatch => {
            "Warning: worker protocol version differs from this hub."
        }
        WorkerMismatchKind::BuildMismatch => "Warning: worker build differs from this hub.",
        WorkerMismatchKind::MissingBuildId => "Warning: worker did not report a build ID.",
        WorkerMismatchKind::PlatformMismatch => "Warning: worker runs a different platform build.",
        WorkerMismatchKind::WorkerNewer => "Warning: worker is running a newer build than this hub.",
        WorkerMismatchKind::DifferentProfile => {
            "Warning: worker uses a different build profile than this hub."
        }
        WorkerMismatchKind::DifferentBuild => "Warning: worker is on a different build lineage.",
        WorkerMismatchKind::Unknown => "Warning: worker version mismatch detected.",
    }
}

#[cfg(test)]
mod tests {
    use crate::render_view;
    use roger_core::{AccentName, CanvasMode, Size, ThemeMode, UiAction, ViewMode};
    use roger_protocol::WorkerPairCard;
    use roger_state::features::cards::worker_pair::worker_pair_projects_root_field;
    use roger_state::{AppState, ConnectionStatus};
    use roger_text::FontEngine;
    use roger_tokens::TokenBundle;

    #[test]
    fn worker_pair_card_renders_projects_folder_field() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
        state.features.settings.worker_pair_cards = vec![WorkerPairCard {
            id: "wpair-1".to_string(),
            name: "Mac Mini".to_string(),
            worker_url: "http://100.64.1.2:47822".to_string(),
            has_token: true,
            auto_sync_configs: true,
            projects_root: None,
            ..Default::default()
        }];

        let bundle = TokenBundle::embedded();
        let tokens = bundle.resolve(ThemeMode::Dark, AccentName::Indigo, 3);
        let engine = FontEngine::new();
        let frame = render_view(
            &state,
            &tokens,
            Size::new(1280.0, 900.0),
            ViewMode::Main,
            0.0,
            None,
            None,
            0,
            &engine,
        );
        let field = frame
            .ui_tree
            .find_by_test_id(&worker_pair_projects_root_field("wpair-1"))
            .expect("projects root field");
        assert_eq!(field.label, "Projects folder on that machine");
        assert_eq!(field.value.as_deref(), Some("~/coding"));
    }
}
