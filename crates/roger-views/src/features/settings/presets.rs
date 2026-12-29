use super::widgets::{column, fill, mix, row, tone_soft_bg, wrapping_row, BtnSize, Field, View};
use roger_core::{
    AnchorTo, Border, Color, CursorKind, Edges, FontWeight, IconKind, Role, SettingsAction,
    SetupStep, TierPick, UiAction, UiCommand,
};
use roger_kit::{divider, label, popover, ButtonVariant, MenuItem, Tone};
use roger_layout::{Align, Element, Justify, LayoutStyle, Placement, Side};
use roger_protocol::TierChoices;
use roger_state::features::settings::field;
use roger_state::logic::integrations::engine_setup::{
    build_tier_picker, missing_agent, TierCatalog, TierId, TierPicker,
};
use roger_state::logic::integrations::model_presets::{find_matching_preset, ResolvedPreset};
use roger_state::logic::integrations::models::EffortLevel;

struct Copy {
    label: &'static str,
    description: &'static str,
    effort_label: &'static str,
}

fn settings_copy(tier: TierId) -> Copy {
    let (label, description, effort_label) = match tier {
        TierId::Dispatch => (
            "Dispatch",
            "Classifies prompts in the launcher, routes to the right work type, and answers quick replies.",
            "Dispatch reasoning",
        ),
        TierId::Easy => (
            "Easy",
            "Lookups, status checks, mechanical edits, small fixes, docs, and ticket admin.",
            "Easy reasoning",
        ),
        TierId::Medium => (
            "Medium",
            "Bounded features, contained bugs, tests, local refactors, UI tweaks, and research.",
            "Medium reasoning",
        ),
        TierId::Hard => (
            "Hard",
            "Specs, stateful bugs, multi-file refactors, high-risk reviews, UI/UX, and security.",
            "Hard reasoning",
        ),
        TierId::Hardest => (
            "Hardest",
            "Repo rearchitecture, core engines, schema overhauls, and deep root causes.",
            "Hardest reasoning",
        ),
        TierId::Build3d => (
            "3D Build",
            "3D meshes, UVs, materials, and script execution within an agreed rig and style spec.",
            "3D Build reasoning",
        ),
        TierId::Design3d => (
            "3D Design",
            "3D rig hierarchy, biomechanics, topology budget, and export pipeline design.",
            "3D Design reasoning",
        ),
        TierId::Chat => (
            "Chat",
            "Default model for standalone chats. You can still pick any model manually per chat.",
            "Chat reasoning",
        ),
        TierId::ChatFast => (
            "Chat Fast",
            "Fast model option for quick chat replies and side chats.",
            "Chat Fast reasoning",
        ),
        TierId::Define => (
            "Define",
            "Explains selected terms and concepts in context",
            "Define reasoning",
        ),
    };
    Copy {
        label,
        description,
        effort_label,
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
}

impl Tiers<'_> {
    fn menu(
        &self,
        view: &View<'_>,
        tier: TierId,
        part: Part,
        name: &str,
        picker: &TierPicker,
        width: f32,
    ) -> Element {
        let suffix = match part {
            Part::Model => "model",
            Part::Effort => "effort",
        };
        let id = format!("{}-{}-{suffix}", self.prefix, tier.as_str());
        let by_effort = matches!(part, Part::Effort);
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
            })
        };
        let item = |value: &str, text: &str, chosen: bool| {
            MenuItem::new(format!("{id}-{value}"), text, action(value.to_string())).checked(chosen)
        };
        view.select_w(&id, name, shown, width, || {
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
            Element::column(Role::Region)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .padding(Edges::new(0.0, 0.0, 10.0, 0.0))
                        .shrink(0.0),
                )
                .child(view.banner_simple(
                    Tone::Warning,
                    &message,
                    Some(view.card_button_xs(
                        &id,
                        "Open setup",
                        ButtonVariant::Secondary,
                        None,
                        UiAction::OpenSetup(SetupStep::Engines),
                    )),
                )),
        )
    }

    pub fn rows(&self, view: &View<'_>) -> Vec<Element> {
        let mut rows = Vec::new();
        for tier in TierId::ALL {
            let choice = tier.choice(self.choices);
            let picker = build_tier_picker(tier, choice, self.catalog);
            let copy = settings_copy(tier);
            let control = if picker.efforts.is_empty() {
                self.menu(view, tier, Part::Model, copy.label, &picker, 240.0)
            } else {
                wrapping_row(6.0)
                    .child(self.menu(view, tier, Part::Model, copy.label, &picker, 174.0))
                    .child(self.menu(
                        view,
                        tier,
                        Part::Effort,
                        copy.effort_label,
                        &picker,
                        108.0,
                    ))
            };
            let main_row = view.setting_custom(copy.label, copy.description, control, true);
            if let Some(warning) = self.not_ready(view, tier, &picker) {
                rows.push(
                    column(0.0)
                        .with_style(LayoutStyle::column().w_full().shrink(0.0))
                        .child(main_row)
                        .child(warning),
                );
            } else {
                rows.push(main_row);
            }
        }
        rows
    }

    pub fn picks(&self, view: &View<'_>, tier: TierId, name: &str) -> Element {
        let choice = tier.choice(self.choices);
        let picker = build_tier_picker(tier, choice, self.catalog);
        let mut pair = wrapping_row(6.0).child(self.menu(
            view,
            tier,
            Part::Model,
            &format!("{name} model"),
            &picker,
            178.0,
        ));
        if !picker.efforts.is_empty() {
            pair = pair.child(self.menu(
                view,
                tier,
                Part::Effort,
                &format!("{name} effort"),
                &picker,
                104.0,
            ));
        } else {
            pair = pair.child(
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(104.0).h(1.0).shrink(0.0)),
            );
        }
        pair
    }
}

pub(crate) fn picker(
    view: &View<'_>,
    id: &str,
    choices: &TierChoices,
    presets: &[ResolvedPreset],
    apply: &dyn Fn(String) -> UiAction,
) -> Element {
    picker_w(view, id, 240.0, choices, presets, apply)
}

pub(crate) fn picker_w(
    view: &View<'_>,
    id: &str,
    width: f32,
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
        (None, Some(preset)) => preset.name.clone(),
        (None, None) => "Custom".to_string(),
    };
    let value_attr = match (matched, modified) {
        (Some(preset), _) => preset.name.clone(),
        (None, Some(preset)) => format!("{} · modified", preset.name),
        (None, None) => "Custom".to_string(),
    };
    let list = format!("{id}-popover");
    let tokens = view.tokens;
    let open = view.ctx.ui.popovers.anchor(&list).is_some();
    let hovered = view.ctx.ui.is_hovered(id);
    let bg = if hovered || open {
        mix(tokens.bg_elevated, tokens.text_primary, 0.05)
    } else {
        tokens.bg_elevated
    };
    let border = if hovered || open {
        tokens.border_medium
    } else {
        tokens.border_subtle
    };
    let mut content = row(6.0)
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(6.0)
                .align(Align::Center),
        )
        .child(label(shown, 12.5, FontWeight::Regular, tokens.text_primary).ellipsis());
    if modified.is_some() {
        content = content.child(
            Element::row(Role::Badge)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(5.0, 1.0))
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_surface)
                .with_radius(tokens.radius_sm)
                .child(label("modified", 10.5, FontWeight::Medium, tokens.text_muted)),
        );
    }
    let trigger = row(8.0)
        .with_role(Role::Button)
        .with_test_id(id)
        .with_label("Preset")
        .with_value(value_attr)
        .with_style(
            LayoutStyle::row()
                .w(width)
                .max_w_full()
                .h(30.0)
                .padding(Edges::new(0.0, 8.0, 0.0, 10.0))
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border))
        .with_radius(7.0)
        .with_action(UiAction::Ui(UiCommand::TogglePopover {
            id: list.clone(),
            anchor: AnchorTo::Node(id.to_string()),
        }))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(content)
        .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 13.0));
    let panel = popover(
        view.ctx.ui,
        &list,
        Placement {
            side: Side::Bottom,
            align: Align::End,
            offset: 4.0,
        },
        tokens,
        || panel(view, id, presets, matched, modified, apply),
    );
    column(0.0)
        .with_style(
            LayoutStyle::column()
                .min_w(0.0)
                .max_w_full()
                .shrink(0.0),
        )
        .child(trigger)
        .children(panel)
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
    let heading = |text: &str| {
        Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::new(4.0, 8.0, 3.0, 26.0))
                    .shrink(0.0),
            )
            .child(
                label(text.to_uppercase(), 11.0, FontWeight::Medium, tokens.text_muted)
                    .with_letter_spacing_em(0.03),
            )
    };
    let option = |preset: &ResolvedPreset, full_width: bool| {
        let option_id = format!("{id}-option-{}", preset.id);
        let chosen = matched.is_some_and(|m| m.id == preset.id);
        let tick = if chosen {
            tokens.accent_text
        } else {
            Color::TRANSPARENT
        };
        let style = if full_width {
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(6.0, 8.0, 6.0, 4.0))
                .gap(6.0)
                .min_w(0.0)
                .align(Align::Start)
                .shrink(0.0)
        } else {
            LayoutStyle::row()
                .padding(Edges::new(6.0, 8.0, 6.0, 4.0))
                .gap(6.0)
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .align(Align::Start)
        };
        let mut option = row(6.0)
            .with_role(Role::MenuItem)
            .with_test_id(option_id.clone())
            .with_label(preset.name.clone())
            .with_style(style)
            .with_radius(tokens.radius_md)
            .with_action(apply(preset.id.clone()))
            .with_focusable(true)
            .with_checked(Some(chosen))
            .with_cursor(CursorKind::Pointer)
            .child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .w(16.0)
                            .h(18.0)
                            .align(Align::Center)
                            .justify(Justify::Center)
                            .shrink(0.0),
                    )
                    .child(Element::icon(IconKind::Check, tick, 13.0)),
            )
            .child(
                fill(1.0)
                    .child(
                        label(&preset.name, 12.5, FontWeight::Medium, tokens.text_primary)
                            .ellipsis(),
                    )
                    .child(
                        label(
                            &preset.summary,
                            11.5,
                            FontWeight::Regular,
                            tokens.text_secondary,
                        )
                        .ellipsis(),
                    ),
            );
        if chosen
            || view.ctx.ui.is_hovered(&option_id)
            || (view.ctx.ui.shows_ring() && view.ctx.ui.is_focused(&option_id))
        {
            option = option.with_background(tokens.bg_surface_hover);
        }
        option
    };
    let mut panel = column(2.0)
        .with_style(LayoutStyle::column().w(280.0).p(4.0).gap(1.0))
        .with_label("Presets");
    let built_in: Vec<&ResolvedPreset> = presets.iter().filter(|p| p.builtin).collect();
    if !built_in.is_empty() {
        panel = panel.child(heading("Built-in"));
        panel = panel.children(built_in.iter().copied().map(|preset| option(preset, true)));
    }
    let custom: Vec<&ResolvedPreset> = presets.iter().filter(|p| !p.builtin).collect();
    if !custom.is_empty() {
        if !built_in.is_empty() {
            panel = panel.child(divider(tokens));
        }
        panel = panel.child(heading("Custom"));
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
            row(2.0)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(2.0)
                        .align(Align::Center)
                        .min_w(0.0)
                        .shrink(0.0),
                )
                .child(option(preset, false))
                .child(view.danger_icon_button(
                    &format!("{id}-delete-{}", preset.id),
                    &format!("Delete preset {}", preset.name),
                    IconKind::Trash2,
                    SettingsAction::Confirm(Some(key)),
                ))
        });
    }
    panel = panel.child(
        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::new(4.0, 0.0, 0.0, 0.0))
                    .gap(4.0)
                    .shrink(0.0),
            )
            .child(divider(tokens)),
    );
    if view.state.features.settings.draft.naming_preset {
        return panel.child(name_form(view, id));
    }
    if let Some(preset) = modified {
        let upd_id = format!("{id}-update");
        let hovered = view.ctx.ui.is_hovered(&upd_id);
        let mut btn = row(6.0)
            .with_role(Role::MenuItem)
            .with_test_id(upd_id)
            .with_label(format!("Update \"{}\"", preset.name))
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::xy(8.0, 6.0))
                    .gap(6.0)
                    .align(Align::Center)
                    .min_w(0.0)
                    .shrink(0.0),
            )
            .with_radius(tokens.radius_md)
            .with_action(SettingsAction::UpdatePreset(preset.id.clone()).into())
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .child(Element::icon(IconKind::Check, tokens.accent_text, 13.0))
            .child(
                label(
                    format!("Update \"{}\"", preset.name),
                    12.5,
                    FontWeight::Medium,
                    tokens.accent_text,
                )
                .ellipsis(),
            );
        if hovered {
            btn = btn.with_background(tokens.accent_soft);
        }
        panel = panel.child(btn);
    }
    let create_text = if modified.is_some() {
        "Save as new preset…"
    } else {
        "Create preset…"
    };
    let create_id = format!("{id}-create");
    let create_hovered = view.ctx.ui.is_hovered(&create_id);
    let mut create_btn = row(6.0)
        .with_role(Role::Button)
        .with_test_id(create_id)
        .with_label(create_text)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(8.0, 6.0))
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(tokens.radius_md)
        .with_action(SettingsAction::NamePreset(true).into())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(
            IconKind::Plus,
            if create_hovered {
                tokens.text_primary
            } else {
                tokens.text_secondary
            },
            13.0,
        ))
        .child(label(
            create_text,
            12.5,
            FontWeight::Medium,
            if create_hovered {
                tokens.text_primary
            } else {
                tokens.text_secondary
            },
        ));
    if create_hovered {
        create_btn = create_btn.with_background(tokens.bg_surface_hover);
    }
    panel.child(create_btn)
}

fn name_form(view: &View<'_>, id: &str) -> Element {
    let named = !view.state.field_text(field::PRESET_NAME).trim().is_empty();
    let save_id = format!("{id}-save");
    let save = if named {
        view.button_xs(
            &save_id,
            "Save",
            ButtonVariant::Primary,
            None,
            SettingsAction::SavePreset,
        )
        .with_role(Role::MenuItem)
    } else {
        view.disabled_button_sized(&save_id, "Save", ButtonVariant::Primary, BtnSize::Xs, false)
    };
    column(6.0)
        .with_style(LayoutStyle::column().w_full().p(4.0).gap(6.0).shrink(0.0))
        .child(row(0.0).child(view.field(
            Field::new(field::PRESET_NAME, "Preset name", "Preset name")
                .submit(SettingsAction::SavePreset),
        )))
        .child(
            row(4.0)
                .child(fill(0.0))
                .child(view.button_xs(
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
    Element::row(Role::Badge)
        .with_label("Changed")
        .with_style(
            LayoutStyle::row()
                .h(18.0)
                .px(6.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(tone_soft_bg(Tone::Warning, view.tokens))
        .with_radius(999.0)
        .child(label(
            "Changed",
            11.0,
            FontWeight::Medium,
            view.tokens.warning,
        ))
}
