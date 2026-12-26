use super::search::Search;
use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, Border, Color, CursorKind, FontKind, FontWeight, IconKind, ResolvedTokens, RichText,
    Role, Secrecy, SettingsAction, SpanChip, TextAlign, TextSpan, TextStyle, UiAction, UiCommand,
};
use roger_kit::{
    badge, button, label, menu, paragraph, spacer, switch_sm, text_field, ButtonVariant,
    FieldProps, MenuItem, Tone,
};
use roger_layout::{Align, Element, Justify, LayoutStyle, Placement};
use roger_state::AppState;

pub(crate) struct View<'a> {
    pub ctx: &'a RenderCtx<'a>,
    pub state: &'a AppState,
    pub tokens: &'a ResolvedTokens,
    pub search: Search,
}

pub(crate) struct Field<'a> {
    pub id: &'a str,
    pub label: &'a str,
    pub placeholder: &'a str,
    pub secrecy: Secrecy,
    pub rows: usize,
    pub submit: Option<UiAction>,
    pub value: Option<String>,
}

impl<'a> Field<'a> {
    pub fn new(id: &'a str, label: &'a str, placeholder: &'a str) -> Self {
        Self {
            id,
            label,
            placeholder,
            secrecy: Secrecy::Open,
            rows: 1,
            submit: None,
            value: None,
        }
    }

    pub fn value(mut self, value: String) -> Self {
        self.value = Some(value);
        self
    }

    pub fn secrecy(mut self, secrecy: Secrecy) -> Self {
        self.secrecy = secrecy;
        self
    }

    pub fn rows(mut self, rows: usize) -> Self {
        self.rows = rows;
        self
    }

    pub fn submit(mut self, action: impl Into<UiAction>) -> Self {
        self.submit = Some(action.into());
        self
    }
}

pub(crate) fn column(gap: f32) -> Element {
    Element::column(Role::Region).with_style(LayoutStyle::column().gap(gap).shrink(0.0))
}

pub(crate) fn row(gap: f32) -> Element {
    Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .gap(gap)
            .align(Align::Center)
            .shrink(0.0),
    )
}

pub(crate) fn fill(gap: f32) -> Element {
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().gap(gap).grow(1.0).shrink(1.0).min_w(0.0))
}

impl View<'_> {
    pub fn show(&self, entry: &str) -> bool {
        self.search.shows(entry)
    }

    pub fn text(&self, text: &str, size: f32, weight: FontWeight, color: Color) -> Element {
        let style = TextStyle {
            font: FontKind::Sans,
            size,
            weight,
            line_height: 1.4,
            color,
            align: TextAlign::Left,
            wrap: true,
        };
        let parts = self.search.parts(text);
        if parts.iter().all(|(_, hit)| !hit) {
            return Element::text(text, style);
        }
        let spans = parts
            .into_iter()
            .map(|(part, hit)| {
                let mut span = TextSpan::new(part, &style);
                span.chip = hit.then_some(SpanChip {
                    fill: self.tokens.accent_soft,
                    border: None,
                    radius: 3.0,
                    pad_x: 0.0,
                });
                span
            })
            .collect();
        Element::rich_text(RichText::new(&style, spans))
    }

    pub fn title(&self, text: &str) -> Element {
        self.text(text, 13.0, FontWeight::Medium, self.tokens.text_strong)
    }

    pub fn detail(&self, text: &str) -> Element {
        self.text(text, 12.0, FontWeight::Regular, self.tokens.text_secondary)
    }

    pub fn muted(&self, text: &str) -> Element {
        paragraph(text, 11.5, self.tokens.text_muted, 1.4)
    }

    pub fn mono(&self, text: &str) -> Element {
        let mut line = paragraph(text, 11.5, self.tokens.text_secondary, 1.45);
        if let roger_layout::ElementKind::Text { style, .. } = &mut line.kind {
            style.font = FontKind::Mono;
        }
        line
    }

    pub fn status(&self, text: &str, color: Color) -> Element {
        paragraph(text, 12.0, color, 1.4)
            .with_role(Role::Alert)
            .with_label(text)
    }

    pub fn error(&self, text: &str) -> Element {
        self.status(text, self.tokens.danger)
    }

    pub fn badge(&self, text: impl Into<String>, tone: Tone) -> Element {
        badge(text, tone, self.tokens)
    }

    pub fn button(
        &self,
        id: &str,
        text: &str,
        variant: ButtonVariant,
        icon: Option<IconKind>,
        action: impl Into<UiAction>,
    ) -> Element {
        button(
            id,
            text,
            variant,
            icon,
            action.into(),
            self.ctx.ui.is_hovered(id),
            self.ctx.ui.is_focused(id),
            self.tokens,
        )
    }

    pub fn disabled_button(&self, id: &str, text: &str, variant: ButtonVariant) -> Element {
        let unused = UiAction::CloseSettings;
        let mut button = button(id, text, variant, None, unused, false, false, self.tokens);
        button.action = None;
        button
            .with_disabled(true)
            .with_focusable(false)
            .with_cursor(CursorKind::Default)
            .with_effects(0.5, 0.0, 0.0)
    }

    pub fn submit_button(
        &self,
        id: &str,
        text: &str,
        busy_text: &str,
        busy: bool,
        action: impl Into<UiAction>,
    ) -> Element {
        if busy {
            self.disabled_button(id, busy_text, ButtonVariant::Primary)
        } else {
            self.button(id, text, ButtonVariant::Primary, None, action)
        }
    }

    pub fn icon_button(
        &self,
        id: &str,
        name: &str,
        icon: IconKind,
        action: impl Into<UiAction>,
    ) -> Element {
        let hovered = self.ctx.ui.is_hovered(id);
        let ink = if hovered {
            self.tokens.text_strong
        } else {
            self.tokens.text_secondary
        };
        let mut element = Element::row(Role::Button)
            .with_test_id(id)
            .with_label(name)
            .with_style(
                LayoutStyle::row()
                    .w(28.0)
                    .h(28.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_radius(self.tokens.radius_sm)
            .with_action(action.into())
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_tooltip(name)
            .child(Element::icon(icon, ink, 13.0));
        if hovered {
            element = element.with_background(self.tokens.bg_surface_hover);
        }
        self.ringed(element, id)
    }

    fn ringed(&self, element: Element, id: &str) -> Element {
        if self.ctx.ui.is_focused(id) {
            element.with_border(Border::new(1.5, self.tokens.focus_ring))
        } else {
            element
        }
    }

    pub fn switch(
        &self,
        id: &str,
        name: &str,
        checked: bool,
        action: impl Into<UiAction>,
    ) -> Element {
        let element = Element::row(Role::Switch)
            .with_test_id(id)
            .with_label(name)
            .with_style(LayoutStyle::row().p(2.0).shrink(0.0))
            .with_radius(10.0)
            .with_action(action.into())
            .with_focusable(true)
            .with_checked(Some(checked))
            .with_cursor(CursorKind::Pointer)
            .child(switch_sm(checked, self.tokens));
        self.ringed(element, id)
    }

    pub fn disabled_switch(&self, id: &str, name: &str, checked: bool) -> Element {
        let mut switch = self.switch(id, name, checked, UiAction::CloseSettings);
        switch.action = None;
        switch
            .with_disabled(true)
            .with_focusable(false)
            .with_effects(0.5, 0.0, 0.0)
    }

    pub fn checkbox(
        &self,
        id: &str,
        name: &str,
        checked: bool,
        action: impl Into<UiAction>,
    ) -> Element {
        let mut tick = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w(15.0)
                    .h(15.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_radius(4.0)
            .with_border(Border::new(1.0, self.tokens.border_medium));
        if checked {
            tick = tick
                .with_background(self.tokens.accent_color)
                .child(Element::icon(IconKind::Check, self.tokens.text_on_accent, 11.0));
        }
        let element = row(8.0)
            .with_role(Role::Switch)
            .with_test_id(id)
            .with_label(name)
            .with_radius(4.0)
            .with_action(action.into())
            .with_focusable(true)
            .with_checked(Some(checked))
            .with_cursor(CursorKind::Pointer)
            .child(tick)
            .child(label(name, 12.0, FontWeight::Regular, self.tokens.text_primary));
        self.ringed(element, id)
    }

    pub fn segmented<V: PartialEq>(
        &self,
        id: &str,
        name: &str,
        options: Vec<(&str, V, UiAction)>,
        selected: &V,
    ) -> Element {
        let mut group = row(2.0)
            .with_test_id(id)
            .with_label(name)
            .with_background(self.tokens.bg_surface)
            .with_radius(self.tokens.radius_md)
            .with_style(LayoutStyle::row().gap(2.0).p(2.0).shrink(0.0))
            .arrow_navigation(true);
        for (text, value, action) in options {
            let short = text.split(',').next().unwrap_or(text);
            let option = format!("{id}-{}", short.to_lowercase().replace(' ', "-"));
            let on = value == *selected;
            let ink = if on || self.ctx.ui.is_hovered(&option) {
                self.tokens.text_strong
            } else {
                self.tokens.text_secondary
            };
            let mut choice = row(0.0)
                .with_role(Role::Button)
                .with_test_id(option.clone())
                .with_label(text)
                .with_style(LayoutStyle::row().h(24.0).px(10.0).align(Align::Center))
                .with_radius(self.tokens.radius_sm)
                .with_action(action)
                .with_focusable(true)
                .with_selected(on)
                .with_checked(Some(on))
                .with_cursor(CursorKind::Pointer)
                .child(label(text, 12.0, FontWeight::Medium, ink));
            if on {
                choice = choice.with_background(self.tokens.bg_surface_active);
            }
            group = group.child(self.ringed(choice, &option));
        }
        group
    }

    pub fn select(
        &self,
        id: &str,
        name: &str,
        shown: &str,
        items: impl FnOnce() -> Vec<MenuItem>,
    ) -> Element {
        let list = format!("{id}-menu");
        let open = UiAction::Ui(UiCommand::TogglePopover {
            id: list.clone(),
            anchor: AnchorTo::Node(id.to_string()),
        });
        let trigger = row(6.0)
            .with_role(Role::Button)
            .with_test_id(id)
            .with_label(name)
            .with_value(shown)
            .with_style(
                LayoutStyle::row()
                    .h(30.0)
                    .px(10.0)
                    .gap(6.0)
                    .max_w(280.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(self.tokens.bg_elevated)
            .with_border(Border::new(1.0, self.tokens.border_medium))
            .with_radius(self.tokens.radius_md)
            .with_action(open)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .child(label(shown, 12.0, FontWeight::Regular, self.tokens.text_primary))
            .child(Element::icon(IconKind::ChevronDown, self.tokens.text_muted, 11.0));
        // why: the list is only worth building while it is open.
        let open = self.ctx.ui.popovers.anchor(&list).is_some();
        let panel = open.then(items).and_then(|items| {
            menu(
                self.ctx.ui,
                &list,
                Placement::default(),
                items,
                self.tokens,
            )
        });
        column(0.0)
            .child(self.ringed(trigger, id))
            .children(panel)
    }

    pub fn field(&self, field: Field<'_>) -> Element {
        let focused = self.ctx.ui.is_focused(field.id);
        let border = if focused {
            Border::new(1.5, self.tokens.focus_ring)
        } else {
            Border::new(1.0, self.tokens.border_medium)
        };
        let input = text_field(
            self.ctx.ui,
            field.id,
            FieldProps {
                value: Some(match &field.value {
                    Some(value) => value,
                    None => self.state.settings_field(field.id),
                }),
                placeholder: field.placeholder,
                size: 12.5,
                lines: field.rows..=if field.rows > 1 { field.rows * 2 } else { 1 },
                on_submit: field.submit,
                secrecy: field.secrecy,
                ..FieldProps::default()
            },
            self.tokens,
        )
        .with_label(field.label);
        Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .px(10.0)
                    .py(6.0)
                    .min_w(0.0)
                    .grow(1.0)
                    .shrink(1.0),
            )
            .with_background(self.tokens.bg_elevated)
            .with_border(border)
            .with_radius(self.tokens.radius_md)
            .child(input)
    }

    pub fn form_row(&self, name: &str, control: Element) -> Element {
        row(10.0)
            .child(
                column(0.0)
                    .with_style(LayoutStyle::column().w(112.0).shrink(0.0))
                    .child(self.detail(name)),
            )
            .child(control)
    }

    pub fn setting(&self, entry: &str, control: Element) -> Element {
        let entry = super::search::entry(entry);
        row(16.0)
            .with_style(LayoutStyle::row().gap(16.0).py(6.0).align(Align::Center).shrink(0.0))
            .child(
                fill(2.0)
                    .child(self.title(entry.label))
                    .child(self.detail(entry.description)),
            )
            .child(control)
    }

    pub fn card(&self, id: &str) -> Element {
        column(10.0)
            .with_test_id(id)
            .with_style(LayoutStyle::column().p(13.0).gap(10.0).shrink(0.0))
            .with_background(self.tokens.bg_surface)
            .with_radius(10.0)
    }

    pub fn card_header(&self, icon: IconKind, title: &str, actions: Vec<Element>) -> Element {
        row(7.0)
            .child(Element::icon(icon, self.tokens.text_secondary, 14.0))
            .child(fill(0.0).child(self.text(
                title,
                13.5,
                FontWeight::Medium,
                self.tokens.text_strong,
            )))
            .children(actions)
    }

    pub fn empty(&self, id: &str, title: &str, text: Option<&str>) -> Element {
        let mut empty = column(4.0)
            .with_test_id(id)
            .with_label(title)
            .with_style(
                LayoutStyle::column()
                    .gap(4.0)
                    .py(16.0)
                    .px(16.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .child(paragraph(title, 13.0, self.tokens.text_strong, 1.4));
        if let Some(text) = text {
            empty = empty.child(paragraph(text, 12.0, self.tokens.text_secondary, 1.4));
        }
        empty
    }

    pub fn confirming(&self, key: &str) -> bool {
        self.state.features.settings.draft.confirming.as_deref() == Some(key)
    }

    pub fn confirm_bar(
        &self,
        id: &str,
        question: &str,
        confirm: &str,
        action: impl Into<UiAction>,
    ) -> Element {
        column(8.0)
            .with_role(Role::Alert)
            .with_test_id(id)
            .with_label(question)
            .with_style(LayoutStyle::column().gap(8.0).p(10.0).shrink(0.0))
            .with_background(self.tokens.danger.with_alpha(0.12))
            .with_radius(self.tokens.radius_md)
            .child(self.detail(question))
            .child(
                row(8.0)
                    .child(spacer())
                    .child(self.button(
                        &format!("{id}-cancel"),
                        "Cancel",
                        ButtonVariant::Secondary,
                        None,
                        SettingsAction::Confirm(None),
                    ))
                    .child(self.button(
                        &format!("{id}-confirm"),
                        confirm,
                        ButtonVariant::Danger,
                        None,
                        action,
                    )),
            )
    }
}
