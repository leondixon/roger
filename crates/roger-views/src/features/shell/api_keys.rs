use super::project_modal::{close_button, disabled_unless, form_button, group};
use super::{dialog_modal, DialogSpec};
use crate::features::widgets::banner;
use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, ApiKeyAction, Border, CursorKind, Edges, FontKind, FontWeight, IconKind, Role,
    Secrecy, SettingsSection, Shadow, ShellAction, UiAction, UiCommand,
};
use roger_kit::{
    divider, label, menu, paragraph, scroll_area, spacer, text_field, ButtonVariant, FieldProps,
    MenuItem, Tone,
};
use roger_layout::{Align, Dim, Element, Justify, LayoutStyle, Placement};
use roger_protocol::{Project, ProjectSecretSource, VaultCommand, VaultState};
use roger_state::features::shell::{API_KEY_NAME, API_KEY_VALUE};

const MODAL: &str = "api-key-modal";
const WIDTH: f32 = 440.0;
const PROJECT_PICKER: &str = "api-key-project";
const BITWARDEN_PICKER: &str = "api-key-bitwarden-project";

fn act(action: ApiKeyAction) -> UiAction {
    ShellAction::ApiKey(action).into()
}

fn connect_action() -> UiAction {
    UiAction::OpenSettings(SettingsSection::Integrations)
}

pub(super) fn section(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let section = Element::column(Role::List)
        .with_test_id("api-keys")
        .with_label("API keys")
        .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0));
    let title = label("API keys", 12.5, FontWeight::Regular, tokens.text_secondary);
    let note = |text: String| paragraph(text, 11.5, tokens.text_muted, 1.4);
    let Some(project) = ctx.state.edited_project() else {
        return section
            .child(title)
            .child(note("Save the project first to add keys".to_string()));
    };
    if ctx.state.is_paired_device() {
        return section
            .child(title)
            .child(note("Keys are managed on your Mac.".to_string()));
    }
    let list = ctx.state.project_secrets(&project.id);
    let add = form_button(
        ctx,
        "api-keys-add",
        "Add API key",
        ButtonVariant::Secondary,
        Some(IconKind::Plus),
        true,
        act(ApiKeyAction::Open {
            project_id: Some(project.id.clone()),
            key: None,
        }),
    );
    let mut section = section
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().gap(8.0).align(Align::Center))
                .child(title)
                .child(spacer())
                .child(add),
        )
        .child(note(format!(
            "Threads in {} get these as environment variables. Values are kept in Bitwarden.",
            project.name
        )));

    let command = VaultCommand::ProjectSecrets {
        project_id: project.id.clone(),
    };
    let load_error = ctx.state.load_error(command.clone());
    let failure = load_error.or_else(|| {
        let list = list?;
        list.error.as_deref().or_else(|| {
            (list.vault == VaultState::Unreachable).then_some("Bitwarden can't be reached.")
        })
    });
    if let Some(failure) = failure {
        section = section.child(banner(
            ctx,
            "api-keys-error",
            Tone::Danger,
            "",
            failure,
            Vec::new(),
        ));
    }
    let Some(list) = list else {
        if ctx.state.is_loading(command) {
            section = section.child(note("Loading keys…".to_string()));
        }
        return section;
    };
    if list.vault == VaultState::NotConnected {
        section = section.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().shrink(0.0))
                .child(form_button(
                    ctx,
                    "api-keys-connect",
                    "Connect Bitwarden",
                    ButtonVariant::Primary,
                    Some(IconKind::Lock),
                    true,
                    connect_action(),
                )),
        );
    }

    for secret in &list.secrets {
        let (status, tone) = match secret.source {
            ProjectSecretSource::Bitwarden => ("In Bitwarden", tokens.text_muted),
            ProjectSecretSource::ThisMachine => ("On this machine", tokens.text_muted),
            ProjectSecretSource::Missing => ("Not in Bitwarden", tokens.warning),
            ProjectSecretSource::Unknown => ("Unavailable", tokens.warning),
        };
        let key = &secret.key;
        let idle = !ctx.state.is_changing_api_key(&project.id, key);
        let replace = if secret.source == ProjectSecretSource::Missing {
            "Add value"
        } else {
            "Replace"
        };
        let replace = form_button(
            ctx,
            &format!("api-key-{key}-replace"),
            replace,
            ButtonVariant::Secondary,
            None,
            true,
            act(ApiKeyAction::Open {
                project_id: Some(project.id.clone()),
                key: Some(key.clone()),
            }),
        );
        let remove = form_button(
            ctx,
            &format!("api-key-{key}-remove"),
            "Remove",
            ButtonVariant::Ghost,
            Some(IconKind::Trash2),
            true,
            act(ApiKeyAction::Remove {
                project_id: project.id.clone(),
                key: key.clone(),
            }),
        );
        section = section.child(
            key_row(ctx, key, status, tone)
                .child(disabled_unless(replace, idle))
                .child(disabled_unless(remove, idle)),
        );
    }
    for key in &list.available {
        let allow = form_button(
            ctx,
            &format!("api-key-{key}-allow"),
            "Allow",
            ButtonVariant::Secondary,
            None,
            true,
            act(ApiKeyAction::Allow {
                project_id: project.id.clone(),
                key: key.clone(),
            }),
        );
        let idle = !ctx.state.is_changing_api_key(&project.id, key);
        section = section.child(
            key_row(
                ctx,
                key,
                "In Bitwarden, not allowed here",
                tokens.text_muted,
            )
            .child(disabled_unless(allow, idle)),
        );
    }
    if list.secrets.is_empty() && list.available.is_empty() {
        section = section.child(
            Element::row(Role::Status)
                .with_test_id("api-keys-empty")
                .with_label("No API keys yet")
                .with_style(LayoutStyle::row().w_full().shrink(0.0))
                .child(note("No API keys yet".to_string())),
        );
    } else if !list.secrets.is_empty() {
        section = section.child(note(
            "Removing a key takes it away from this project. The value stays in Bitwarden."
                .to_string(),
        ));
    }
    section
}

fn key_row(ctx: &RenderCtx<'_>, key: &str, status: &str, tone: roger_core::Color) -> Element {
    let tokens = ctx.tokens;
    Element::row(Role::ListItem)
        .with_test_id(format!("api-key-row-{key}"))
        .with_label(format!("{key}, {status}"))
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(10.0, 8.0))
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md)
        .child(
            Element::column(Role::Region)
                .with_style(
                    LayoutStyle::column()
                        .gap(2.0)
                        .grow(1.0)
                        .shrink(1.0)
                        .min_w(0.0)
                        .clip(),
                )
                .child(
                    label(key, 12.0, FontWeight::Medium, tokens.text_primary)
                        .ellipsis()
                        .with_style(LayoutStyle::default().min_w(0.0)),
                )
                .child(label(status, 11.0, FontWeight::Regular, tone)),
        )
}

pub fn api_key_modal(ctx: &RenderCtx<'_>) -> Option<Element> {
    let dialog = &ctx.state.features.shell.api_keys.dialog;
    let dismiss = (!ctx.state.is_saving_api_key()).then(|| act(ApiKeyAction::Close));
    let autofocus = if dialog.name_fixed {
        API_KEY_VALUE
    } else {
        API_KEY_NAME
    };
    dialog_modal(
        ctx,
        DialogSpec {
            id: MODAL,
            open: dialog.open,
            dismiss,
            autofocus: ctx
                .state
                .features
                .settings
                .vault_status
                .configured
                .then(|| autofocus.to_string()),
            top_anchored: false,
        },
        || card(ctx),
    )
}

fn card(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let dialog = &ctx.state.features.shell.api_keys.dialog;
    let title = if dialog.replacing {
        "Replace API key"
    } else {
        "Add API key"
    };
    let busy = ctx.state.is_saving_api_key();
    let width = WIDTH.min((ctx.viewport.width - 32.0).max(240.0));
    let mut style = LayoutStyle::column()
        .w(width)
        .max_w_full()
        .min_h(0.0)
        .clip();
    style.max_height = Dim::Percent(100.0);
    let header = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(14.0, 12.0, 12.0, 18.0))
                .align(Align::Start)
                .shrink(0.0),
        )
        .child(
            label(title, 15.0, FontWeight::SemiBold, tokens.text_strong)
                .with_role(Role::Heading)
                .with_style(LayoutStyle::default().margin(Edges::new(4.0, 0.0, 0.0, 0.0))),
        )
        .child(spacer())
        .child(disabled_unless(
            close_button(ctx, "api-key-close", act(ApiKeyAction::Close)),
            !busy,
        ));
    Element::column(Role::Dialog)
        .with_test_id("api-key-card")
        .with_label(title)
        .with_style(style)
        .with_background(tokens.bg_elevated)
        .with_radius(12.0)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 24.0,
            blur: 64.0,
            spread: 0.0,
            color: tokens.shadow_modal,
        })
        .child(header)
        .child(divider(tokens))
        .child(body(ctx))
        .child(divider(tokens))
        .child(footer(ctx))
}

fn body(ctx: &RenderCtx<'_>) -> Element {
    let (state, tokens) = (ctx.state, ctx.tokens);
    let dialog = &state.features.shell.api_keys.dialog;
    let body = scroll_area(ctx.ui, "api-key-scroll", tokens).with_style(
        LayoutStyle::column()
            .w_full()
            .p(18.0)
            .gap(14.0)
            .min_h(0.0)
            .shrink(1.0)
            .clip(),
    );
    if !state.features.settings.vault_status.configured {
        let text = if state.is_loading(VaultCommand::Status {}) {
            "Checking Bitwarden…"
        } else {
            "Roger saves keys in Bitwarden. Connect it first, then come back here."
        };
        return body.child(
            Element::row(Role::Status)
                .with_test_id("api-key-not-connected")
                .with_label(text)
                .with_style(LayoutStyle::row().w_full().shrink(0.0))
                .child(paragraph(text, 13.0, tokens.text_primary, 1.45)),
        );
    }

    let project_name = state
        .api_key_project()
        .map_or("", |project| project.name.as_str());
    let projects: Vec<MenuItem> = state
        .projects
        .iter()
        .map(|project: &Project| {
            MenuItem::new(
                format!("{PROJECT_PICKER}-{}", project.id),
                project.name.clone(),
                act(ApiKeyAction::SelectProject(project.id.clone())),
            )
            .checked(project.id == dialog.project_id)
        })
        .collect();

    let chosen = state.api_key_bitwarden_project();
    let vault_projects = &state.features.settings.vault_projects;
    let chosen_name = vault_projects
        .iter()
        .find(|project| Some(project.id.as_str()) == chosen)
        .map(|project| project.name.as_str());
    let listing = state.is_loading(VaultCommand::ListProjects {});
    let shown = chosen_name.or(chosen).unwrap_or(if listing {
        "Loading…"
    } else {
        "Choose a Bitwarden project"
    });
    let bitwarden_projects: Vec<MenuItem> = vault_projects
        .iter()
        .map(|project| {
            MenuItem::new(
                format!("{BITWARDEN_PICKER}-{}", project.id),
                project.name.clone(),
                act(ApiKeyAction::SelectBitwardenProject(project.id.clone())),
            )
            .checked(Some(project.id.as_str()) == chosen)
        })
        .collect();
    let busy = state.is_saving_api_key();

    let mut bitwarden = group(ctx, "Bitwarden project").child(picker(
        ctx,
        BITWARDEN_PICKER,
        "Bitwarden project",
        shown,
        bitwarden_projects,
        !busy && !vault_projects.is_empty(),
    ));
    let shared = state.api_key_shared_with();
    if !shared.is_empty() {
        let text = format!(
            "Also used by {}. Replacing a key changes it there too.",
            shared.join(", ")
        );
        bitwarden = bitwarden.child(
            Element::row(Role::Status)
                .with_test_id("api-key-shared")
                .with_label(text.clone())
                .with_style(LayoutStyle::row().w_full().shrink(0.0))
                .child(paragraph(text, 11.5, tokens.warning, 1.4)),
        );
    }

    let secrecy = if dialog.revealed {
        // why: a revealed secret is readable on screen but stays out of the accessibility tree.
        Secrecy::Private
    } else {
        Secrecy::Masked
    };
    let name = input(
        ctx,
        API_KEY_NAME,
        "Name",
        &dialog.name,
        "OPENAI_API_KEY",
        Secrecy::Open,
        !busy && !dialog.name_fixed,
    );
    let value = input(
        ctx,
        API_KEY_VALUE,
        "Value",
        state.api_key_value(),
        "Paste the key",
        secrecy,
        !busy,
    );
    let (verb, eye) = if dialog.revealed {
        ("Hide value", IconKind::EyeOff)
    } else {
        ("Show value", IconKind::Eye)
    };

    let mut body = body
        .child(group(ctx, "Project").child(picker(
            ctx,
            PROJECT_PICKER,
            "Project",
            project_name,
            projects,
            !busy && !dialog.name_fixed,
        )))
        .child(bitwarden)
        .child(group(ctx, "Name").child(name))
        .child(
            group(ctx, "Value").child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().w_full().gap(8.0).align(Align::Center))
                    .child(value)
                    .child(reveal_button(ctx, verb, eye, !busy)),
            ),
        );
    let bitwarden_error = state.load_error(VaultCommand::ListProjects {});
    if let Some(error) = dialog.error.as_deref().or(bitwarden_error) {
        body = body.child(banner(
            ctx,
            "api-key-error",
            Tone::Danger,
            "",
            error,
            Vec::new(),
        ));
    }
    if dialog.conflict {
        body = body.child(banner(
            ctx,
            "api-key-conflict",
            Tone::Warning,
            "",
            &format!(
                "{} is already in Bitwarden. Use it, or replace its value?",
                dialog.name
            ),
            Vec::new(),
        ));
    }
    body
}

fn picker(
    ctx: &RenderCtx<'_>,
    id: &str,
    name: &str,
    shown: &str,
    items: Vec<MenuItem>,
    enabled: bool,
) -> Element {
    let tokens = ctx.tokens;
    let list = format!("{id}-menu");
    let background = if enabled && ctx.is_hovered(id) {
        tokens.bg_surface_hover
    } else {
        tokens.bg_surface
    };
    let mut trigger = Element::row(Role::Button)
        .with_test_id(id)
        .with_label(name)
        .with_value(shown)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(32.0)
                .px(10.0)
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(background)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md)
        .child(
            label(shown, 13.0, FontWeight::Regular, tokens.text_primary)
                .ellipsis()
                .with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0)),
        );
    if enabled {
        trigger = trigger
            .with_action(UiAction::Ui(UiCommand::TogglePopover {
                id: list.clone(),
                anchor: AnchorTo::Node(id.to_string()),
            }))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .child(Element::icon(
                IconKind::ChevronDown,
                tokens.text_muted,
                13.0,
            ));
    } else {
        trigger = trigger.with_disabled(true).with_effects(0.65, 0.0, 0.0);
    }
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
        .child(trigger)
        .children(
            enabled
                .then(|| menu(ctx.ui, &list, Placement::default(), items, tokens))
                .flatten(),
        )
}

fn input(
    ctx: &RenderCtx<'_>,
    id: &str,
    name: &str,
    value: &str,
    placeholder: &str,
    secrecy: Secrecy,
    enabled: bool,
) -> Element {
    let tokens = ctx.tokens;
    let dialog = &ctx.state.features.shell.api_keys.dialog;
    // why: Enter must never be what replaces a key that turned out to exist already.
    let on_submit = (enabled && !dialog.conflict).then(|| act(ApiKeyAction::Submit));
    let field = text_field(
        ctx.ui,
        id,
        FieldProps {
            value: Some(value),
            placeholder,
            font: FontKind::Mono,
            size: 13.0,
            on_submit,
            secrecy,
            ..FieldProps::default()
        },
        tokens,
    )
    .with_label(name)
    .with_disabled(!enabled);
    let border = if enabled && ctx.is_focused(id) {
        tokens.focus_ring
    } else {
        tokens.border_subtle
    };
    let row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .grow(1.0)
                .min_w(0.0)
                .h(32.0)
                .px(10.0)
                .align(Align::Center)
                .clip(),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_md)
        .child(field);
    if enabled {
        row
    } else {
        row.with_effects(0.65, 0.0, 0.0)
    }
}

fn reveal_button(ctx: &RenderCtx<'_>, name: &str, icon: IconKind, enabled: bool) -> Element {
    let tokens = ctx.tokens;
    let id = "api-key-reveal";
    let background = if enabled && ctx.is_hovered(id) {
        tokens.bg_surface_hover
    } else {
        tokens.bg_surface
    };
    let button = Element::row(Role::Button)
        .with_test_id(id)
        .with_label(name)
        .with_action(act(ApiKeyAction::ToggleReveal))
        .with_focusable(enabled)
        .with_cursor(CursorKind::Pointer)
        .with_background(background)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md)
        .with_style(
            LayoutStyle::row()
                .w(32.0)
                .h(32.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .child(Element::icon(icon, tokens.text_secondary, 14.0));
    disabled_unless(button, enabled)
}

fn footer(ctx: &RenderCtx<'_>) -> Element {
    let state = ctx.state;
    let dialog = &state.features.shell.api_keys.dialog;
    let busy = state.is_saving_api_key();
    let button = |id: &str, text: &str, variant, action| {
        disabled_unless(
            form_button(ctx, id, text, variant, None, false, action),
            !busy,
        )
    };
    let row = Element::row(Role::Region)
        .with_test_id("api-key-footer")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(18.0, 12.0))
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(spacer())
        .child(button(
            "api-key-cancel",
            "Cancel",
            ButtonVariant::Secondary,
            act(ApiKeyAction::Close),
        ));
    if !state.features.settings.vault_status.configured {
        return row.child(button(
            "api-key-connect",
            "Connect Bitwarden",
            ButtonVariant::Primary,
            connect_action(),
        ));
    }
    let submit = act(ApiKeyAction::Submit);
    if dialog.conflict {
        return row
            .child(button(
                "api-key-use-existing",
                "Use existing",
                ButtonVariant::Secondary,
                act(ApiKeyAction::UseExisting),
            ))
            .child(button(
                "api-key-submit",
                if busy { "Saving…" } else { "Replace value" },
                ButtonVariant::Primary,
                submit,
            ));
    }
    row.child(button(
        "api-key-submit",
        if busy {
            "Saving…"
        } else {
            "Save to Bitwarden"
        },
        ButtonVariant::Primary,
        submit,
    ))
}
