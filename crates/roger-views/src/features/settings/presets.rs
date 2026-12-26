use super::widgets::{column, fill, row, Field, View};
use roger_core::{
    AnchorTo, Border, CursorKind, FontWeight, IconKind, Role, SettingsAction, SetupStep, TierPick,
    UiAction, UiCommand,
};
use roger_kit::{label, popover, ButtonVariant, MenuItem, Tone};
use roger_layout::{Align, Element, LayoutStyle, Placement};
use roger_protocol::TierChoices;
use roger_state::features::settings::field;
use roger_state::logic::integrations::engine_setup::{
    build_tier_picker, build_writer_picker, missing_agent, TierCatalog, TierId, TierPicker,
};
use roger_state::logic::integrations::model_presets::{find_matching_preset, ResolvedPreset};
use roger_state::logic::integrations::models::EffortLevel;
use roger_state::logic::threads::build_copy::describe_build;

struct Copy {
    label: &'static str,
    description: &'static str,
    effort_label: &'static str,
    effort_description: &'static str,
}

fn settings_copy(tier: TierId) -> Copy {
    let (label, description, effort_label, effort_description) = match tier {
        TierId::Dispatcher => (
            "Dispatcher (Roger)",
            "Fast model for the launcher pill — classifies prompts, dispatches threads, and answers direct questions.",
            "Dispatcher effort",
            "Reasoning depth for Roger’s launcher dispatcher.",
        ),
        TierId::Main => (
            "Specs & complex work (main)",
            "Deep reasoning tier for Stage-1 specs/plans, architecture, and complex or stateful bug fixes.",
            "Specs & complex effort",
            "Reasoning depth for specs, architecture, and complex bug threads.",
        ),
        TierId::Build => (
            "Build lead",
            "Implementation tier for direct builds and Plan Card Stage-2 execution.",
            "Build lead effort",
            "Reasoning depth for the model that leads a build.",
        ),
        TierId::Sub => (
            "Fast & queries (sub)",
            "Fast worker tier for Linear lookups, status checks, read-only audits, scouting, and simple ops.",
            "Fast & queries effort",
            "Reasoning depth for fast query, lookup, and scouting threads.",
        ),
        TierId::Chat => (
            "Chat model",
            "Answers Slack questions and writes messages and announcements for people to read. Launcher replies use the dispatcher.",
            "Chat effort",
            "Reasoning depth for Slack questions and writing.",
        ),
        TierId::Modeling3d => (
            "3D modeling",
            "3D assets, meshes, geometry, Blender, CAD and procedural 3D scenes.",
            "3D modeling effort",
            "Reasoning depth for 3D modeling threads.",
        ),
    };
    Copy {
        label,
        description,
        effort_label,
        effort_description,
    }
}

pub(crate) struct Tiers<'a> {
    pub prefix: &'a str,
    pub catalog: &'a TierCatalog,
    pub choices: &'a TierChoices,
    pub pick: &'a dyn Fn(TierPick) -> UiAction,
}

#[derive(Clone, std::marker::Copy)]
enum Part {
    Model,
    Effort,
    WriterModel,
    WriterEffort,
}

impl Tiers<'_> {
    fn menu(
        &self,
        view: &View<'_>,
        tier: TierId,
        part: Part,
        name: &str,
        picker: &TierPicker,
    ) -> Element {
        let suffix = match part {
            Part::Model => "model",
            Part::Effort => "effort",
            Part::WriterModel => "writer-model",
            Part::WriterEffort => "writer-effort",
        };
        let id = format!("{}-{}-{suffix}", self.prefix, tier.as_str());
        let by_effort = matches!(part, Part::Effort | Part::WriterEffort);
        let shown = if by_effort {
            picker.effort.map_or("", EffortLevel::label)
        } else {
            let chosen = picker.options.iter().find(|o| o.id == picker.value);
            chosen.map_or("", |o| o.name.as_str())
        };
        let action = |value: String| {
            let tier = tier.as_str().to_string();
            (self.pick)(match part {
                Part::Model => TierPick::Model {
                    tier,
                    option: value,
                },
                Part::Effort => TierPick::Effort {
                    tier,
                    effort: value,
                },
                Part::WriterModel => TierPick::WriterModel(value),
                Part::WriterEffort => TierPick::WriterEffort(value),
            })
        };
        let item = |value: &str, text: &str, chosen: bool| {
            MenuItem::new(
                format!("{id}-{value}"),
                text,
                action(value.to_string()),
            )
            .checked(chosen)
        };
        view.select(&id, name, shown, || {
            if by_effort {
                picker
                    .efforts
                    .iter()
                    .map(|e| item(e.as_str(), e.label(), Some(*e) == picker.effort))
                    .collect()
            } else {
                picker
                    .options
                    .iter()
                    .map(|option| {
                        let chosen = option.id == picker.value;
                        let item = item(&option.id, &option.name, chosen);
                        match &option.description {
                            Some(description) => item.hint(description.as_str()),
                            None => item,
                        }
                    })
                    .collect()
            }
        })
    }

    fn not_ready(&self, view: &View<'_>, tier: TierId, picker: &TierPicker) -> Option<Element> {
        if picker.ready {
            return None;
        }
        let engines = self.catalog.engines.as_deref().unwrap_or_default();
        let choice = tier.choice(self.choices);
        let agent = missing_agent(tier, choice, engines).unwrap_or(&choice.agent);
        let engine = engines.iter().find(|e| e.id == agent);
        let name = engine.map_or(agent, |e| &e.name);
        let message = format!("{name} isn't ready, so this model can't run.");
        let id = format!("{}-{}-open-setup", self.prefix, tier.as_str());
        Some(
            row(8.0)
                .child(fill(0.0).child(view.status(&message, view.tokens.danger)))
                .child(view.button(
                    &id,
                    "Open setup",
                    ButtonVariant::Secondary,
                    None,
                    UiAction::OpenSetup(SetupStep::Engines),
                )),
        )
    }

    pub fn rows(&self, view: &View<'_>) -> Vec<Element> {
        let mut rows = Vec::new();
        let line = |title: &str, description: &str, control: Element| {
            row(16.0)
                .with_style(LayoutStyle::row().gap(16.0).py(4.0).align(Align::Center))
                .child(
                    fill(2.0)
                        .child(view.title(title))
                        .child(view.detail(description)),
                )
                .child(control)
        };
        for tier in TierId::ALL {
            let choice = tier.choice(self.choices);
            let picker = build_tier_picker(tier, choice, self.catalog);
            let copy = settings_copy(tier);
            let description = if tier == TierId::Build {
                let models = view.state.features.settings.models.as_ref();
                describe_build(&choice.model, models).settings
            } else {
                copy.description.to_string()
            };
            rows.push(line(
                copy.label,
                &description,
                self.menu(view, tier, Part::Model, copy.label, &picker),
            ));
            rows.extend(self.not_ready(view, tier, &picker));
            if !picker.efforts.is_empty() {
                rows.push(line(
                    copy.effort_label,
                    copy.effort_description,
                    self.menu(view, tier, Part::Effort, copy.effort_label, &picker),
                ));
            }
            if tier != TierId::Build {
                continue;
            }
            let Some(writer) = build_writer_picker(choice, self.catalog) else {
                continue;
            };
            rows.push(line(
                "Build writer",
                "Writes the code for the lead; research stays up to the lead.",
                self.menu(view, tier, Part::WriterModel, "Build writer", &writer),
            ));
            if !writer.efforts.is_empty() {
                rows.push(line(
                    "Build writer effort",
                    "Reasoning depth for the model that writes the code.",
                    self.menu(
                        view,
                        tier,
                        Part::WriterEffort,
                        "Build writer effort",
                        &writer,
                    ),
                ));
            }
        }
        rows
    }

    pub fn picks(&self, view: &View<'_>, tier: TierId, name: &str) -> Element {
        let choice = tier.choice(self.choices);
        let picker = build_tier_picker(tier, choice, self.catalog);
        let pair = |who: &str, model: Part, effort: Part, picker: &TierPicker| {
            let mut pair = row(6.0).child(self.menu(
                view,
                tier,
                model,
                &format!("{who} model"),
                picker,
            ));
            if !picker.efforts.is_empty() {
                let name = format!("{who} effort");
                pair = pair.child(self.menu(view, tier, effort, &name, picker));
            }
            pair
        };
        if tier != TierId::Build {
            return pair(name, Part::Model, Part::Effort, &picker);
        }
        let role = |role: &str, pair: Element| {
            row(6.0).child(view.muted(role)).child(pair)
        };
        let mut picks = column(6.0).child(role(
            "Lead",
            pair("Build lead", Part::Model, Part::Effort, &picker),
        ));
        if let Some(writer) = build_writer_picker(choice, self.catalog) {
            picks = picks.child(role(
                "Writer",
                pair(
                    "Build writer",
                    Part::WriterModel,
                    Part::WriterEffort,
                    &writer,
                ),
            ));
        }
        picks
    }
}

pub(crate) fn picker(
    view: &View<'_>,
    id: &str,
    choices: &TierChoices,
    presets: &[ResolvedPreset],
    apply: &dyn Fn(String) -> UiAction,
) -> Element {
    let draft = &view.state.features.settings.draft;
    let selected = draft.selected_preset.as_deref();
    let matched = find_matching_preset(choices, presets, selected);
    let modified = match matched {
        Some(_) => None,
        None => selected.and_then(|id| presets.iter().find(|p| !p.builtin && p.id == id)),
    };
    let shown = match (matched, modified) {
        (Some(preset), _) => preset.name.clone(),
        (None, Some(preset)) => format!("{} · modified", preset.name),
        (None, None) => "Custom".to_string(),
    };
    let list = format!("{id}-popover");
    let tokens = view.tokens;
    let trigger = row(6.0)
        .with_role(Role::Button)
        .with_test_id(id)
        .with_label("Preset")
        .with_value(shown.clone())
        .with_style(
            LayoutStyle::row()
                .h(30.0)
                .px(10.0)
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_elevated)
        .with_border(if view.ctx.ui.is_focused(id) {
            Border::new(1.0, tokens.focus_ring)
        } else {
            Border::new(1.0, tokens.border_medium)
        })
        .with_radius(tokens.radius_md)
        .with_action(UiAction::Ui(UiCommand::TogglePopover {
            id: list.clone(),
            anchor: AnchorTo::Node(id.to_string()),
        }))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(label(
            shown,
            12.0,
            FontWeight::Regular,
            tokens.text_primary,
        ))
        .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 11.0));
    let panel = popover(view.ctx.ui, &list, Placement::default(), tokens, || {
        panel(view, id, presets, matched, modified, apply)
    });
    column(0.0).child(trigger).children(panel)
}

fn panel(
    view: &View<'_>,
    id: &str,
    presets: &[ResolvedPreset],
    matched: Option<&ResolvedPreset>,
    modified: Option<&ResolvedPreset>,
    apply: &dyn Fn(String) -> UiAction,
) -> Element {
    let tokens = view.tokens;
    let option = |preset: &ResolvedPreset| {
        let option_id = format!("{id}-option-{}", preset.id);
        let chosen = matched.is_some_and(|m| m.id == preset.id);
        let tick = if chosen {
            tokens.text_primary
        } else {
            roger_core::Color::TRANSPARENT
        };
        let mut option = row(8.0)
            .with_role(Role::MenuItem)
            .with_test_id(option_id.clone())
            .with_label(preset.name.clone())
            .with_style(
                LayoutStyle::row()
                    .px(8.0)
                    .py(5.0)
                    .gap(8.0)
                    .grow(1.0)
                    .align(Align::Center),
            )
            .with_radius(tokens.radius_sm)
            .with_action(apply(preset.id.clone()))
            .with_focusable(true)
            .with_checked(Some(chosen))
            .with_cursor(CursorKind::Pointer)
            .child(Element::icon(IconKind::Check, tick, 12.0))
            .child(
                fill(1.0)
                    .child(label(
                        &preset.name,
                        12.5,
                        FontWeight::Medium,
                        tokens.text_primary,
                    ))
                    .child(view.muted(&preset.summary)),
            );
        if view.ctx.ui.is_hovered(&option_id) || view.ctx.ui.is_focused(&option_id) {
            option = option.with_background(tokens.bg_surface_hover);
        }
        option
    };
    let mut panel = column(2.0)
        .with_style(LayoutStyle::column().w(320.0).p(6.0).gap(2.0))
        .with_label("Presets");
    let built_in = presets.iter().filter(|p| p.builtin);
    let mut built_in = built_in.peekable();
    if built_in.peek().is_some() {
        panel = panel.child(view.muted("Built-in"));
        panel = panel.children(built_in.map(option));
    }
    let custom: Vec<&ResolvedPreset> = presets.iter().filter(|p| !p.builtin).collect();
    if !custom.is_empty() {
        panel = panel.child(view.muted("Custom"));
    }
    for preset in custom {
        let key = format!("preset:{}", preset.id);
        panel = panel.child(if view.confirming(&key) {
            view.confirm_bar(
                &format!("{id}-confirm-{}", preset.id),
                &format!("Delete \"{}\"?", preset.name),
                "Delete",
                SettingsAction::DeletePreset(preset.id.clone()),
            )
        } else {
            row(4.0).child(option(preset)).child(view.icon_button(
                &format!("{id}-delete-{}", preset.id),
                &format!("Delete preset {}", preset.name),
                IconKind::X,
                SettingsAction::Confirm(Some(key)),
            ))
        });
    }
    if view.state.features.settings.draft.naming_preset {
        return panel.child(name_form(view, id));
    }
    if let Some(preset) = modified {
        panel = panel.child(
            view.button(
                &format!("{id}-update"),
                &format!("Update \"{}\"", preset.name),
                ButtonVariant::Ghost,
                Some(IconKind::Check),
                SettingsAction::UpdatePreset(preset.id.clone()),
            )
            .with_role(Role::MenuItem),
        );
    }
    let create = if modified.is_some() {
        "Save as new preset…"
    } else {
        "Create preset…"
    };
    panel.child(view.button(
        &format!("{id}-create"),
        create,
        ButtonVariant::Ghost,
        Some(IconKind::Plus),
        SettingsAction::NamePreset(true),
    ))
}

fn name_form(view: &View<'_>, id: &str) -> Element {
    let named = !view.state.field_text(field::PRESET_NAME).trim().is_empty();
    let save_id = format!("{id}-save");
    let save = if named {
        view.button(
            &save_id,
            "Save",
            ButtonVariant::Primary,
            None,
            SettingsAction::SavePreset,
        )
        .with_role(Role::MenuItem)
    } else {
        view.disabled_button(&save_id, "Save", ButtonVariant::Primary)
    };
    column(6.0)
        .child(row(0.0).child(view.field(
            Field::new(field::PRESET_NAME, "Preset name", "Preset name")
                .submit(SettingsAction::SavePreset),
        )))
        .child(
            row(8.0)
                .child(fill(0.0))
                .child(view.button(
                    &format!("{id}-create-cancel"),
                    "Cancel",
                    ButtonVariant::Ghost,
                    None,
                    SettingsAction::NamePreset(false),
                ))
                .child(save),
        )
        .on_escape(SettingsAction::NamePreset(false).into())
}

pub(crate) fn changed_badge(view: &View<'_>) -> Element {
    view.badge("Changed", Tone::Warning)
}
