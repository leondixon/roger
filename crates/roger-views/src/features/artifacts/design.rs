use super::editing::{bar_button, BarButtonTone};
use crate::features::composer::{composer, Composer};
use crate::features::widgets::{banner, empty_state, small_button, text_line};
use crate::main_view::RenderCtx;
use roger_core::{
    ArtifactsAction, Border, Color, CornerRadii, CursorKind, DesignViewport, DocumentAction, Ease,
    Edges, FontKind, FontWeight, IconKind, PaintCommand, Rect, Role, SandboxStep, SubmitKey,
    ThemeMode,
    UiAction, WebAuth, WebContent,
};
use roger_kit::{
    label, mono_line, split_wrapping_row, text_field, wrapping_row, ButtonVariant, FieldProps, Tone,
};
use roger_layout::{AbsoluteInset, Align, Dim, Element, Justify, LayoutStyle};
use roger_protocol::{OrchArtifact, OrchTask};
use roger_state::features::artifacts::design::{design_surface, pin_draft, pin_field, DesignView};
use roger_state::features::artifacts::documents::Conflict;
use roger_state::fields::artifact_field;
use roger_state::logic::threads::sandbox_session::{SandboxPhase, SandboxState};

pub fn build(ctx: &RenderCtx<'_>, task: &OrchTask, artifact: &OrchArtifact) -> Element {
    let view = ctx.state.design_view(&artifact.id);
    let mut column = Element::column(Role::Region)
        .with_test_id("design-canvas")
        .with_label("Design canvas")
        .with_style(LayoutStyle::column().grow(1.0).w_full().min_h(0.0).clip())
        .children(super::chat::branch_bar(ctx, artifact))
        .child(toolbar(ctx, artifact, view))
        .child(roger_kit::divider(ctx.tokens))
        .children(conflict(ctx, artifact))
        .children(sandbox_strip(ctx, artifact));
    let main = if let Some((compare_bar, compare_body)) =
        super::revisions::comparison_parts(ctx, task, artifact)
    {
        column = column.child(compare_bar);
        compare_body
    } else {
        let mut stage = Element::row(Role::Region).with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .h_full()
                .min_w(0.0)
                .min_h(0.0)
                .align(Align::Stretch),
        );
        if view.is_some_and(|view| view.live_edit) {
            stage = stage.child(editor(ctx, artifact));
        }
        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .grow(1.0)
                    .shrink(1.0)
                    .h_full()
                    .min_w(0.0)
                    .min_h(0.0)
                    .clip(),
            )
            .child(stage.child(preview(ctx, artifact, view)))
            .children(view.and_then(|view| pin_form(ctx, artifact, view)))
    };
    let workspace = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .grow(1.0)
                .min_w(0.0)
                .min_h(0.0)
                .align(Align::Stretch)
                .clip(),
        )
        .child(main)
        .children(super::document::comments_panel(ctx, artifact));
    column.child(workspace)
}

fn row(label: &str) -> Element {
    Element::row(Role::Region)
        .with_label(label.to_string())
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_h(39.0)
                .min_w(0.0)
                .shrink(0.0)
                .gap(8.0)
                .padding(Edges::xy(12.0, 5.0))
                .align(Align::Center)
                .wrapping(),
        )
}

fn seg_shell(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .gap(2.0)
                .padding(Edges::all(2.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_chat)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_sm)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SegTone {
    Inactive,
    Active,
    Amber,
}

fn seg_choice(
    ctx: &RenderCtx<'_>,
    id: &str,
    text: &str,
    name: &str,
    icon: Option<IconKind>,
    tone: SegTone,
    action: ArtifactsAction,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(id);
    let focused = ctx.is_focused(id);
    let selected = tone != SegTone::Inactive;
    let amber_col = tokens.spark;
    let (bg, fg) = match tone {
        SegTone::Amber => (amber_col.with_alpha(0.18), amber_col),
        SegTone::Active => (tokens.bg_surface_active, tokens.text_strong),
        SegTone::Inactive if hovered => (Color::TRANSPARENT, tokens.text_primary),
        SegTone::Inactive => (Color::TRANSPARENT, tokens.text_secondary),
    };
    let mut el = Element::row(Role::Button)
        .with_test_id(id)
        .with_label(name)
        .with_tooltip(name.to_string())
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(if text.is_empty() { 7.0 } else { 9.0 })
                .gap(5.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(bg)
        .with_radius(4.0)
        .with_action(action.into())
        .with_selected(selected)
        .with_checked(Some(selected))
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer);
    if let Some(kind) = icon {
        el = el.child(Element::icon(kind, fg, 12.0));
    }
    if !text.is_empty() {
        el = el.child(label(text, tokens.size_2xs, FontWeight::Medium, fg));
    }
    el
}

fn toolbar(ctx: &RenderCtx<'_>, artifact: &OrchArtifact, view: Option<&DesignView>) -> Element {
    let tokens = ctx.tokens;
    let annotate = view.is_some_and(|view| view.annotate);
    let viewport = view.map_or_else(DesignViewport::default, |view| view.viewport);
    let live_edit = view.is_some_and(|view| view.live_edit);
    let mut bar = row("Canvas tools")
        .with_test_id("design-toolbar")
        .with_background(tokens.bg_surface);
    if let Some(view) = view.filter(|view| view.variants.len() > 1) {
        let mut tabs = seg_shell(ctx)
            .with_role(Role::TabList)
            .with_label("Design variants")
            .arrow_navigation(true);
        for variant in &view.variants {
            let selected = view.variant.as_deref() == Some(variant.id.as_str());
            tabs = tabs.child(
                seg_choice(
                    ctx,
                    &format!("design-variant-{}", variant.id),
                    &variant.label,
                    &variant.label,
                    None,
                    if selected {
                        SegTone::Active
                    } else {
                        SegTone::Inactive
                    },
                    ArtifactsAction::SetVariant(variant.id.clone()),
                )
                .with_tooltip(
                    variant
                        .description
                        .as_deref()
                        .unwrap_or(&variant.label)
                        .to_string(),
                )
                .with_role(Role::Tab),
            );
        }
        bar = bar.child(tabs);
    }
    let mode_seg = seg_shell(ctx)
        .child(seg_choice(
            ctx,
            "design-interact",
            "Interact",
            "Interact",
            Some(IconKind::MousePointer2),
            if annotate {
                SegTone::Inactive
            } else {
                SegTone::Active
            },
            ArtifactsAction::SetAnnotate(false),
        ))
        .child(seg_choice(
            ctx,
            "design-annotate",
            "Annotate",
            "Annotate",
            Some(IconKind::MapPin),
            if annotate {
                SegTone::Amber
            } else {
                SegTone::Inactive
            },
            ArtifactsAction::SetAnnotate(true),
        ));
    bar = bar.child(mode_seg).child(roger_kit::spacer());

    let mut vp_seg = seg_shell(ctx);
    for (id, name, hint, icon, size) in [
        (
            "design-desktop",
            "Desktop viewport",
            "Desktop (100%)",
            IconKind::Monitor,
            DesignViewport::Desktop,
        ),
        (
            "design-tablet",
            "Tablet viewport",
            "Tablet (768px)",
            IconKind::Tablet,
            DesignViewport::Tablet,
        ),
        (
            "design-mobile",
            "Mobile viewport",
            "Mobile (390px)",
            IconKind::Smartphone,
            DesignViewport::Mobile,
        ),
    ] {
        vp_seg = vp_seg.child(
            seg_choice(
                ctx,
                id,
                "",
                name,
                Some(icon),
                if viewport == size {
                    SegTone::Active
                } else {
                    SegTone::Inactive
                },
                ArtifactsAction::SetViewport(size),
            )
            .with_tooltip(hint),
        );
    }
    bar = bar
        .child(vp_seg)
        .child(super::editing::zoom_controls(ctx))
        .children(try_live(ctx, artifact))
        .child(
        bar_button(
            ctx,
            "design-live-edit",
            "Live Edit",
            Some(IconKind::Code),
            if live_edit {
                BarButtonTone::Active
            } else {
                BarButtonTone::Default
            },
            false,
            ArtifactsAction::SetLiveEdit(!live_edit).into(),
        )
        .with_checked(Some(live_edit)),
    );
    let saving = ctx
        .state
        .features
        .artifacts
        .documents
        .is_saving(&artifact.id);
    if live_edit {
        let dirty = ctx.state.is_artifact_dirty(&artifact.id);
        if dirty {
            bar = bar.child(
                bar_button(
                    ctx,
                    "design-discard",
                    "Discard",
                    Some(IconKind::Undo2),
                    BarButtonTone::Default,
                    false,
                    ArtifactsAction::Discard(artifact.id.clone()).into(),
                )
                .with_tooltip("Discard unsaved changes"),
            );
        }
        bar = bar.child(
            bar_button(
                ctx,
                "design-save",
                if saving {
                    "Saving…"
                } else if dirty {
                    "Save*"
                } else {
                    "Saved"
                },
                Some(IconKind::Save),
                BarButtonTone::Primary,
                !dirty || saving,
                ArtifactsAction::Save(artifact.id.clone()).into(),
            )
            .with_tooltip("Save as new revision (⌘S)"),
        );
    }
    let pins_open = ctx.state.comments_shown(&artifact.id);
    let pin_count = ctx.state.open_comment_count(&artifact.id);
    let pins_label = if pin_count > 0 {
        format!("Pins ({pin_count})")
    } else {
        "Pins".to_string()
    };
    bar.child(
        bar_button(
            ctx,
            "design-copy",
            "",
            Some(IconKind::Copy),
            BarButtonTone::Default,
            false,
            ArtifactsAction::CopyHtml.into(),
        )
        .with_label("Copy HTML")
        .with_tooltip("Copy HTML"),
    )
    .child(
        bar_button(
            ctx,
            "artifact-comments",
            pins_label,
            Some(IconKind::MessageSquareText),
            if pins_open {
                BarButtonTone::Active
            } else {
                BarButtonTone::Default
            },
            false,
            ArtifactsAction::Document(DocumentAction::ToggleComments(artifact.id.clone())).into(),
        )
        .with_checked(Some(pins_open)),
    )
}

fn conflict(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Option<Element> {
    let message = match ctx.state.document_conflict(&artifact.id)? {
        Conflict::NewVersion(version) => {
            format!("Version {version} was published while you were editing.")
        }
        Conflict::FileChanged(_) => "The file on disk changed since this version.".to_string(),
        Conflict::Unverified(why) => format!("The file on disk could not be checked: {why}"),
    };
    let choice = |id: &str, text: &str, action: ArtifactsAction| {
        small_button(ctx, id, text, ButtonVariant::Secondary, None, action.into())
    };
    Some(banner(
        ctx,
        "design-conflict",
        Tone::Warning,
        "Not saved",
        &message,
        vec![
            choice(
                "design-overwrite",
                "Save anyway",
                ArtifactsAction::Document(DocumentAction::Overwrite(artifact.id.clone())),
            ),
            choice(
                "design-keep-editing",
                "Keep editing",
                ArtifactsAction::Document(DocumentAction::KeepEditing(artifact.id.clone())),
            ),
        ],
    ))
}

fn sandbox<'a>(ctx: &RenderCtx<'a>, artifact: &OrchArtifact) -> Option<&'a SandboxState> {
    let host = &ctx.state.features.artifacts.sandbox;
    (host.artifact_id == artifact.id).then(|| host.session.state())
}

fn try_live(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Option<Element> {
    let state = sandbox(ctx, artifact)?;
    let offered = matches!(state.phase, SandboxPhase::Idle | SandboxPhase::Starting)
        && state.connection.is_none()
        && !ctx.state.read_only;
    offered.then(|| {
        bar_button(
            ctx,
            "design-try-live",
            "Try it live",
            Some(IconKind::Play),
            BarButtonTone::Default,
            state.phase == SandboxPhase::Starting,
            ArtifactsAction::Sandbox(SandboxStep::Start).into(),
        )
        .with_tooltip("Connect this mock to a throwaway copy of Roger with made-up data")
    })
}

fn step_button(ctx: &RenderCtx<'_>, id: &str, text: &str, step: SandboxStep) -> Element {
    small_button(
        ctx,
        id,
        text,
        ButtonVariant::Secondary,
        None,
        ArtifactsAction::Sandbox(step).into(),
    )
}

fn sandbox_strip(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Option<Element> {
    let tokens = ctx.tokens;
    let state = sandbox(ctx, artifact)?;
    let mut strip = split_wrapping_row(6.0)
        .with_label("Sandbox")
        .with_test_id("sandbox-strip");
    strip.style = strip
        .style
        .min_h(39.0)
        .shrink(0.0)
        .padding(Edges::xy(12.0, 5.0));
    match state.phase {
        SandboxPhase::Hidden => None,
        SandboxPhase::Starting => {
            let text = if state.connection.is_some() {
                "Resetting the sandbox…"
            } else {
                "Starting a sandbox with the pixel fruit shop…"
            };
            let line = text_line(text, tokens.size_xs, tokens.text_secondary).ellipsis();
            Some(
                strip.child(
                    Element::row(Role::Region)
                        .with_style(
                            LayoutStyle::row()
                                .gap(6.0)
                                .align(Align::Center)
                                .min_w(0.0)
                                .max_w_full()
                                .shrink(1.0),
                        )
                        .child(Element::icon(IconKind::Loader2, tokens.text_secondary, 12.0))
                        .child(line.with_test_id("sandbox-starting")),
                ),
            )
        }
        SandboxPhase::Ready => {
            let mut status = wrapping_row(6.0).child(
                text_line(
                    "Sandbox · pixel fruit shop · made-up data",
                    tokens.size_xs,
                    tokens.text_secondary,
                )
                .ellipsis(),
            );
            if !state.model_available {
                status = status.child(
                    text_line(
                        "New prompts won't get replies: Claude isn't set up here.",
                        tokens.size_xs,
                        tokens.warning,
                    )
                    .ellipsis(),
                );
            }
            let buttons = wrapping_row(6.0)
                .child(
                    step_button(ctx, "sandbox-reset", "Reset", SandboxStep::Reset)
                        .with_tooltip("Start the shop over"),
                )
                .child(
                    step_button(ctx, "sandbox-stop", "Stop", SandboxStep::Stop)
                        .with_tooltip("Stop the sandbox"),
                );
            Some(strip.child(status).child(buttons))
        }
        SandboxPhase::Failed => Some(banner(
            ctx,
            "sandbox-failed",
            Tone::Danger,
            "",
            state
                .error
                .as_deref()
                .unwrap_or("The sandbox could not start."),
            vec![
                step_button(ctx, "sandbox-retry", "Try again", SandboxStep::Start),
                step_button(ctx, "sandbox-dismiss", "Dismiss", SandboxStep::Dismiss),
            ],
        )),
        SandboxPhase::Idle => state.notice.as_deref().map(|notice| {
            banner(
                ctx,
                "sandbox-notice",
                Tone::Neutral,
                "",
                notice,
                vec![step_button(
                    ctx,
                    "sandbox-dismiss",
                    "Dismiss",
                    SandboxStep::Dismiss,
                )],
            )
        }),
    }
}

fn editor(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Element {
    let pane = Element::column(Role::Region)
        .with_test_id("design-editor")
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .shrink(1.0)
                .h_full()
                .min_w(0.0)
                .min_h(0.0)
                .padding(Edges::all(8.0))
                .clip(),
        )
        .with_background(ctx.tokens.bg_surface)
        .with_border(Border::new(1.0, ctx.tokens.border_subtle));
    if let Err(state) = super::text(ctx, artifact) {
        return pane.child(*state);
    }
    let field = text_field(
        ctx.ui,
        &artifact_field(&artifact.id),
        FieldProps {
            value: ctx.state.document_text(&artifact.id),
            font: FontKind::Mono,
            size: ctx.tokens.size_sm,
            lines: 8..=40,
            submit_key: SubmitKey::CmdEnter,
            on_submit: Some(ArtifactsAction::Save(artifact.id.clone()).into()),
            ..Default::default()
        },
        ctx.tokens,
    )
    .with_label("Design HTML and CSS editor");
    pane.child(field)
}

fn dot_grid(ctx: &RenderCtx<'_>) -> Option<Element> {
    if ctx.tokens.theme != ThemeMode::Dark {
        return None;
    }
    let step = 20.0;
    let width = ctx.viewport.width.max(1.0);
    let height = ctx.viewport.height.max(1.0);
    let cols = (width / step).ceil() as usize;
    let rows = (height / step).ceil() as usize;
    let fill = Color::rgba(1.0, 1.0, 1.0, 0.05);
    let mut commands = Vec::with_capacity(cols.saturating_mul(rows));
    for r in 0..rows {
        let y = r as f32 * step;
        for c in 0..cols {
            let x = c as f32 * step;
            commands.push(PaintCommand::Rect {
                bounds: Rect::new(x, y, 2.0, 2.0),
                radii: CornerRadii::all(1.0),
                fill,
                border: None,
                shadow: None,
            });
        }
    }
    Some(
        Element::drawing(commands)
            .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::fill())),
    )
}

fn preview(ctx: &RenderCtx<'_>, artifact: &OrchArtifact, view: Option<&DesignView>) -> Element {
    let tokens = ctx.tokens;
    let stage = Element::row(Role::Region)
        .with_test_id("design-stage")
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .h_full()
                .min_w(0.0)
                .min_h(0.0)
                .padding(Edges::all(16.0))
                .justify(Justify::Center)
                .align(Align::Stretch)
                .clip(),
        )
        .with_background(tokens.bg_chat)
        .children(dot_grid(ctx));
    let base = ctx.state.backend_url.trim_end_matches('/');
    if base.is_empty() {
        return stage.child(empty_state(
            ctx,
            "design-offline",
            "Design preview needs the Roger backend.",
            "",
            Vec::new(),
        ));
    }
    let surface = design_surface(&artifact.id);
    let error = ctx.state.native.web.get(&surface);
    if let Some(error) = error.and_then(|page| page.error.as_deref()) {
        return stage.child(empty_state(
            ctx,
            "design-failed",
            "Failed to load the design preview",
            error,
            Vec::new(),
        ));
    }
    let mut url = format!(
        "{base}/api/orchestrator/artifacts/{}/preview?v={}",
        artifact.id,
        artifact.version.max(1)
    );
    if let Some(connection) = sandbox(ctx, artifact).and_then(|s| s.connection.as_ref()) {
        url.push_str(&format!(
            "&sandbox={}&load={}",
            connection.id, connection.load
        ));
    }
    let zoom = ctx.state.artifact_zoom_scale();
    let mut page = Element::web(
        surface,
        WebContent::Url {
            url,
            auth: WebAuth::Backend,
        },
    )
    .with_web_zoom(zoom)
    .with_label(format!("Design preview: {}", artifact.title));
    page.style.height = Dim::Percent(100.0);
    page.style.width = Dim::Percent(100.0);
    page.style.flex_grow = 1.0;
    page.style.min_width = Dim::Px(0.0);
    page.style.min_height = Dim::Px(0.0);

    let mut shell_style = LayoutStyle::column()
        .h_full()
        .shrink(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .clip();
    let viewport = view.map_or_else(DesignViewport::default, |view| view.viewport);
    let mut stage_w = ctx.viewport.width - 32.0;
    if ctx.state.features.artifacts.rail {
        stage_w -= 284.0;
    }
    if ctx.state.comments_shown(&artifact.id) {
        stage_w -= 296.0;
    }
    if view.is_some_and(|view| view.live_edit) {
        stage_w *= 0.5;
    }
    let stage_w = stage_w.max(320.0);
    let target_w = match viewport {
        DesignViewport::Desktop => stage_w,
        DesignViewport::Tablet => (768.0 * zoom).min(stage_w),
        DesignViewport::Mobile => (390.0 * zoom).min(stage_w),
    };
    let anim_w = ctx.ui.motion.value("design:frame-width", target_w);
    shell_style.width = if viewport == DesignViewport::Desktop && (anim_w - stage_w).abs() < 0.5 {
        Dim::Percent(100.0)
    } else {
        Dim::Px(anim_w)
    };
    shell_style.max_width = Dim::Percent(100.0);
    let shell = Element::column(Role::Region)
        .with_test_id("design-frame")
        .with_style(shell_style)
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(tokens.radius_md)
        .with_motion("design:frame-width", target_w, target_w, 160, Ease::Out)
        .child(page);
    stage.child(shell)
}

fn pin_form(ctx: &RenderCtx<'_>, artifact: &OrchArtifact, view: &DesignView) -> Option<Element> {
    let tokens = ctx.tokens;
    let pin = view.pin.as_ref()?;
    let field = pin_field(&artifact.id);
    let draft = pin_draft(&artifact.id);
    let quote_text = if !pin.element_label.is_empty() {
        pin.element_label.clone()
    } else {
        pin.selector.clone()
    };
    let mut head = split_wrapping_row(6.0)
        .with_label("Pinned element")
        .child(
            wrapping_row(6.0)
                .child(
                    label(
                        &pin.element_label,
                        tokens.size_sm,
                        FontWeight::SemiBold,
                        tokens.text_strong,
                    )
                    .ellipsis(),
                )
                .child(mono_line(&pin.selector, tokens.size_xs, tokens.text_muted).ellipsis()),
        )
        .child(
            wrapping_row(6.0)
                .child(
                    small_button(
                        ctx,
                        "design-pin-side-chat",
                        "Quote in side chat",
                        ButtonVariant::Ghost,
                        Some(IconKind::MessageSquare),
                        ArtifactsAction::Document(DocumentAction::DiscussPassage {
                            artifact_id: artifact.id.clone(),
                            text: quote_text,
                            heading: None,
                        })
                        .into(),
                    )
                    .with_tooltip("Quote this element in side chat"),
                )
                .child(small_button(
                    ctx,
                    "design-pin-cancel",
                    "Cancel",
                    ButtonVariant::Ghost,
                    None,
                    ArtifactsAction::CancelPin.into(),
                )),
        );
    head.style = head
        .style
        .min_h(39.0)
        .shrink(0.0)
        .padding(Edges::xy(12.0, 5.0));
    let input = composer(
        ctx,
        &Composer {
            field: &field,
            draft: &draft,
            value: ctx.state.field_text(&field),
            placeholder: "Describe the change you want on this element…",
            lines: 1..=4,
            submit: UiAction::from(ArtifactsAction::DropPin),
            send_label: if pin.dropping {
                "Dropping…"
            } else {
                "Drop Pin"
            },
            stop: None,
            catch_all: true,
        },
    );
    Some(
        Element::column(Role::Region)
            .with_test_id("design-pin")
            .with_label("Drop a pin")
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .shrink(0.0)
                    .padding(Edges::new(0.0, 0.0, 8.0, 0.0))
                    .gap(4.0),
            )
            .on_escape(UiAction::from(ArtifactsAction::CancelPin))
            .child(head)
            .child(
                Element::column(Role::Region)
                    .with_style(LayoutStyle::column().w_full().px(12.0))
                    .child(input),
            ),
    )
}
