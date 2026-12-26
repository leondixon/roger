use crate::features::composer::{composer, Composer};
use crate::features::widgets::{banner, empty_state, small_button, text_line};
use crate::main_view::RenderCtx;
use roger_core::{
    ArtifactsAction, Border, DesignViewport, DocumentAction, Edges, FontWeight, Role, SandboxStep,
    SubmitKey, UiAction, WebAuth, WebContent,
};
use roger_kit::{label, mono_line, text_field, ButtonVariant, FieldProps, Tone};
use roger_layout::{Align, Dim, Element, Justify, LayoutStyle};
use roger_protocol::OrchArtifact;
use roger_state::features::artifacts::design::{design_surface, pin_draft, pin_field, DesignView};
use roger_state::features::artifacts::documents::Conflict;
use roger_state::fields::artifact_field;
use roger_state::logic::threads::sandbox_session::{SandboxPhase, SandboxState};

pub fn build(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Element {
    let view = ctx.state.design_view(&artifact.id);
    let column = Element::column(Role::Region)
        .with_test_id("design-canvas")
        .with_label("Design canvas")
        .with_style(LayoutStyle::column().grow(1.0).w_full().min_h(0.0).clip())
        .child(toolbar(ctx, artifact, view))
        .children(conflict(ctx, artifact))
        .children(sandbox_strip(ctx, artifact));
    let mut stage = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .grow(1.0)
            .w_full()
            .min_h(0.0)
            .align(Align::Stretch),
    );
    if view.is_some_and(|view| view.live_edit) {
        stage = stage.child(editor(ctx, artifact));
    }
    column
        .child(stage.child(preview(ctx, artifact, view)))
        .children(view.and_then(|view| pin_form(ctx, artifact, view)))
}

fn row(label: &str) -> Element {
    Element::row(Role::Region)
        .with_label(label.to_string())
        .with_style(
            LayoutStyle::row()
                .w_full()
                .shrink(0.0)
                .gap(4.0)
                .padding(Edges::xy(12.0, 4.0))
                .align(Align::Center)
                .clip(),
        )
}

fn choice(
    ctx: &RenderCtx<'_>,
    id: &str,
    text: &str,
    name: &str,
    selected: bool,
    action: ArtifactsAction,
) -> Element {
    let variant = if selected {
        ButtonVariant::Secondary
    } else {
        ButtonVariant::Ghost
    };
    small_button(ctx, id, text, variant, None, action.into())
        .with_label(name)
        .with_tooltip(name.to_string())
        .with_selected(selected)
        .with_checked(Some(selected))
}

fn toolbar(ctx: &RenderCtx<'_>, artifact: &OrchArtifact, view: Option<&DesignView>) -> Element {
    let annotate = view.is_some_and(|view| view.annotate);
    let viewport = view.map_or_else(DesignViewport::default, |view| view.viewport);
    let live_edit = view.is_some_and(|view| view.live_edit);
    let mut bar = row("Canvas tools").with_test_id("design-toolbar");
    if let Some(view) = view.filter(|view| view.variants.len() > 1) {
        let mut tabs = Element::row(Role::TabList)
            .with_label("Design variants")
            .with_style(LayoutStyle::row().gap(4.0).shrink(1.0).min_w(0.0).clip())
            .arrow_navigation(true);
        for variant in &view.variants {
            let selected = view.variant.as_deref() == Some(variant.id.as_str());
            tabs = tabs.child(
                choice(
                    ctx,
                    &format!("design-variant-{}", variant.id),
                    &variant.label,
                    &variant.label,
                    selected,
                    ArtifactsAction::SetVariant(variant.id.clone()),
                )
                .with_role(Role::Tab),
            );
        }
        bar = bar.child(tabs);
    }
    bar = bar
        .child(roger_kit::spacer())
        .child(choice(
            ctx,
            "design-interact",
            "Interact",
            "Interact",
            !annotate,
            ArtifactsAction::SetAnnotate(false),
        ))
        .child(choice(
            ctx,
            "design-annotate",
            "Annotate",
            "Annotate",
            annotate,
            ArtifactsAction::SetAnnotate(true),
        ));
    for (id, text, name, hint, size) in [
        (
            "design-desktop",
            "Desktop",
            "Desktop viewport",
            "Desktop (100%)",
            DesignViewport::Desktop,
        ),
        (
            "design-tablet",
            "Tablet",
            "Tablet viewport",
            "Tablet (768px)",
            DesignViewport::Tablet,
        ),
        (
            "design-mobile",
            "Mobile",
            "Mobile viewport",
            "Mobile (390px)",
            DesignViewport::Mobile,
        ),
    ] {
        bar = bar.child(
            choice(
                ctx,
                id,
                text,
                name,
                viewport == size,
                ArtifactsAction::SetViewport(size),
            )
            .with_tooltip(hint),
        );
    }
    bar = bar.children(try_live(ctx, artifact)).child(choice(
        ctx,
        "design-live-edit",
        "Live edit",
        "Live edit",
        live_edit,
        ArtifactsAction::SetLiveEdit(!live_edit),
    ));
    let saving = ctx
        .state
        .features
        .artifacts
        .documents
        .is_saving(&artifact.id);
    if live_edit && ctx.state.is_artifact_dirty(&artifact.id) {
        bar = bar
            .child(small_button(
                ctx,
                "design-discard",
                "Discard",
                ButtonVariant::Ghost,
                None,
                ArtifactsAction::Discard(artifact.id.clone()).into(),
            ))
            .child(
                small_button(
                    ctx,
                    "design-save",
                    if saving { "Saving…" } else { "Save" },
                    ButtonVariant::Primary,
                    None,
                    ArtifactsAction::Save(artifact.id.clone()).into(),
                )
                .with_disabled(saving),
            );
    }
    bar.child(
        small_button(
            ctx,
            "design-copy",
            "Copy HTML",
            ButtonVariant::Ghost,
            None,
            ArtifactsAction::CopyHtml.into(),
        )
        .with_tooltip("Copy HTML"),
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
        small_button(
            ctx,
            "design-try-live",
            "Try it live",
            ButtonVariant::Secondary,
            None,
            ArtifactsAction::Sandbox(SandboxStep::Start).into(),
        )
        .with_tooltip("Connect this mock to a throwaway copy of Roger with made-up data")
        .with_disabled(state.phase == SandboxPhase::Starting)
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
    let strip = row("Sandbox").with_test_id("sandbox-strip");
    match state.phase {
        SandboxPhase::Hidden => None,
        SandboxPhase::Starting => {
            let text = if state.connection.is_some() {
                "Resetting the sandbox…"
            } else {
                "Starting a sandbox with the pixel fruit shop…"
            };
            let line = text_line(text, tokens.size_xs, tokens.text_secondary);
            Some(strip.child(line.with_test_id("sandbox-starting")))
        }
        SandboxPhase::Ready => {
            let mut strip = strip.child(text_line(
                "Sandbox · pixel fruit shop · made-up data",
                tokens.size_xs,
                tokens.text_secondary,
            ));
            if !state.model_available {
                strip = strip.child(text_line(
                    "New prompts won't get replies: Claude isn't set up here.",
                    tokens.size_xs,
                    tokens.text_muted,
                ));
            }
            Some(
                strip
                    .child(roger_kit::spacer())
                    .child(
                        step_button(ctx, "sandbox-reset", "Reset", SandboxStep::Reset)
                            .with_tooltip("Start the shop over"),
                    )
                    .child(
                        step_button(ctx, "sandbox-stop", "Stop", SandboxStep::Stop)
                            .with_tooltip("Stop the sandbox"),
                    ),
            )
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

fn preview(ctx: &RenderCtx<'_>, artifact: &OrchArtifact, view: Option<&DesignView>) -> Element {
    let stage = Element::row(Role::Region)
        .with_test_id("design-stage")
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .h_full()
                .min_w(0.0)
                .min_h(0.0)
                .justify(Justify::Center)
                .align(Align::Stretch)
                .clip(),
        );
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
    let mut page = Element::web(
        surface,
        WebContent::Url {
            url,
            auth: WebAuth::Backend,
        },
    )
    .with_label(format!("Design preview: {}", artifact.title));
    page.style.height = Dim::Percent(100.0);
    page.style.width = match view.map_or_else(DesignViewport::default, |view| view.viewport) {
        DesignViewport::Desktop => Dim::Percent(100.0),
        DesignViewport::Tablet => Dim::Px(768.0),
        DesignViewport::Mobile => Dim::Px(390.0),
    };
    page.style.flex_shrink = 1.0;
    page.style.min_width = Dim::Px(0.0);
    stage.child(page)
}

fn pin_form(ctx: &RenderCtx<'_>, artifact: &OrchArtifact, view: &DesignView) -> Option<Element> {
    let tokens = ctx.tokens;
    let pin = view.pin.as_ref()?;
    let field = pin_field(&artifact.id);
    let draft = pin_draft(&artifact.id);
    let head = row("Pinned element")
        .child(label(
            &pin.element_label,
            tokens.size_sm,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(mono_line(&pin.selector, tokens.size_xs, tokens.text_muted))
        .child(roger_kit::spacer())
        .child(small_button(
            ctx,
            "design-pin-cancel",
            "Cancel",
            ButtonVariant::Ghost,
            None,
            ArtifactsAction::CancelPin.into(),
        ));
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
