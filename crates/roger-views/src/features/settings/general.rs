use super::widgets::{column, fill, row, wrapping_row, Segment, View};
use super::Section;
use roger_core::{
    AccentName, AppUpdateState, Border, CanvasStyle, Color, CursorKind, Edges, FontWeight,
    NativeAction, QuickEntryStatus, RecordTarget, Role, SettingsAction, SetupStep, ThemeMode,
    UiAction,
};
use roger_kit::{divider, label, split_wrapping_row, ButtonVariant};
use roger_layout::{Align, Element, LayoutStyle};
use roger_state::logic::integrations::shortcuts::format_accelerator;
use serde_json::json;

const CHANGE: &str = "quick-entry-change";

fn toggle(view: &View<'_>, entry: &str, key: &str, checked: bool) -> Element {
    let name = super::search::entry(entry).label;
    let mut patch = serde_json::Map::new();
    patch.insert(key.to_string(), json!(!checked));
    let switch = view.switch(
        &format!("setting-{entry}"),
        name,
        checked,
        SettingsAction::Patch(patch.into()),
    );
    view.setting(entry, switch)
}

pub(super) fn build(view: &View<'_>) -> Section {
    let state = view.state;
    let mut items = Vec::new();

    if view.show("theme") {
        let selected = (!state.theme_system).then_some(state.theme);
        let options = vec![
            ("System", None, UiAction::SetThemeSystem),
            (
                "Light",
                Some(ThemeMode::Light),
                UiAction::SetTheme(ThemeMode::Light),
            ),
            (
                "Dark",
                Some(ThemeMode::Dark),
                UiAction::SetTheme(ThemeMode::Dark),
            ),
        ];
        let control = view.segmented("setting-theme", "Theme", options, &selected);
        items.push(view.setting("theme", control));
    }
    if view.show("accent") {
        let options = [
            (
                "Indigo",
                AccentName::Indigo,
                Color::from_rgba8(0x5e, 0x6a, 0xd2, 0xff),
            ),
            (
                "Blue",
                AccentName::Blue,
                Color::from_rgba8(0x1a, 0x73, 0xe8, 0xff),
            ),
            (
                "Graphite",
                AccentName::Graphite,
                Color::from_rgba8(0x8e, 0x8e, 0x93, 0xff),
            ),
            (
                "Amber",
                AccentName::Amber,
                Color::from_rgba8(0xd9, 0x9b, 0x52, 0xff),
            ),
        ]
        .into_iter()
        .map(|(name, accent, swatch)| {
            Segment::new(name, accent, UiAction::SetAccent(accent)).swatch(swatch)
        })
        .collect();
        let control = view.segmented_rich(
            "setting-accent",
            "Accent color",
            options,
            &state.accent,
            false,
        );
        items.push(view.setting("accent", control));
    }
    if view.show("orchestrator-canvas") {
        let selected = match state.canvas_style {
            CanvasStyle::Orbit25Light => CanvasStyle::Orbit25Light,
            _ => CanvasStyle::Orbit25,
        };
        let options = [
            (
                "2.5D",
                "2.5D isometric orbit workspace",
                CanvasStyle::Orbit25,
            ),
            (
                "2.5D Light",
                "Minimalist light orbit workspace",
                CanvasStyle::Orbit25Light,
            ),
        ]
        .into_iter()
        .map(|(name, tip, style)| {
            Segment::new(name, style, UiAction::SetCanvasStyle(style)).aria_label(tip)
        })
        .collect();
        let control = view.segmented_rich(
            "setting-canvas",
            "Orchestrator canvas",
            options,
            &selected,
            false,
        );
        items.push(view.setting("orchestrator-canvas", control));
    }
    let default_settings = roger_protocol::AppSettings::default();
    let settings = state.settings.as_ref().unwrap_or(&default_settings);
    if view.show("auto-resume-threads") {
        items.push(toggle(
            view,
            "auto-resume-threads",
            "auto_resume_threads",
            settings.auto_resume_threads,
        ));
    }
    if view.show("auto-plan-explainer-video") {
        items.push(toggle(
            view,
            "auto-plan-explainer-video",
            "auto_generate_plan_explainer_video",
            settings.auto_generate_plan_explainer_video,
        ));
    }
    if view.show("setup-updates") {
        items.push(view.setting("setup-updates", setup_and_updates(view)));
    }
    if view.show("send-shortcut") {
        items.push(toggle(
            view,
            "send-shortcut",
            "send_with_cmd_enter",
            settings.send_with_cmd_enter,
        ));
    }
    if state.dev_backend_status.enabled && view.show("auto-fix-errors") {
        items.push(toggle(
            view,
            "auto-fix-errors",
            "dev_auto_fix_errors",
            settings.dev_auto_fix_errors,
        ));
    }
    if view.show("quick-entry") {
        items.push(quick_entry(view));
    }
    let blocks = items
        .into_iter()
        .enumerate()
        .map(|(i, item)| {
            if i == 0 {
                item
            } else {
                column(0.0)
                    .with_style(LayoutStyle::column().w_full().shrink(0.0))
                    .child(divider(view.tokens))
                    .child(item)
            }
        })
        .collect();
    Section {
        actions: Vec::new(),
        blocks,
    }
}

fn setup_and_updates(view: &View<'_>) -> Element {
    let mut buttons = wrapping_row(8.0);
    let update = view.state.native.app_update.as_ref();
    if let Some(update) = update.filter(|update| update.enabled) {
        let id = "settings-check-updates";
        buttons = buttons.child(if update.state == AppUpdateState::Checking {
            view.disabled_button(id, "Checking…", ButtonVariant::Secondary)
        } else {
            view.button(
                id,
                "Check for updates",
                ButtonVariant::Secondary,
                None,
                SettingsAction::CheckForUpdate,
            )
        });
    }
    buttons.child(view.button(
        "settings-open-setup",
        "Open setup",
        ButtonVariant::Secondary,
        None,
        UiAction::OpenSetup(SetupStep::Engines),
    ))
}

fn quick_entry(view: &View<'_>) -> Element {
    let entry = super::search::entry("quick-entry");
    let text = fill(2.0)
        .child(view.title(entry.label))
        .child(view.detail(entry.description));
    let mut head = row(16.0)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(16.0)
                .align(Align::Center)
                .min_w(0.0),
        )
        .child(text);
    let wrap = column(16.0).with_style(
        LayoutStyle::column()
            .w_full()
            .py(12.0)
            .gap(16.0)
            .shrink(0.0),
    );
    let Some(status) = &view.state.native.quick_entry else {
        return wrap
            .child(head)
            .child(view.muted("Available in the Roger desktop app."));
    };
    head = head.child(view.switch(
        "setting-quick-entry",
        entry.label,
        status.enabled,
        UiAction::Native(NativeAction::SetQuickEntry {
            enabled: Some(!status.enabled),
            shortcut: None,
        }),
    ));
    let extra = column(6.0)
        .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0))
        .child(shortcut_row(view, status))
        .children(note(view, status));
    wrap.child(head).child(extra)
}

fn shortcut_row(view: &View<'_>, status: &QuickEntryStatus) -> Element {
    let tokens = view.tokens;
    let draft = &view.state.features.settings.draft;
    let shown = format_accelerator(&status.shortcut, cfg!(target_os = "macos"));
    let mut left = wrapping_row(8.0).child(label(
        "Shortcut",
        12.0,
        FontWeight::Regular,
        tokens.text_secondary,
    ));
    let record = SettingsAction::Record(RecordTarget::QuickEntry);
    left = if draft.recording == Some(RecordTarget::QuickEntry) {
        left.child(
            row(8.0)
                .with_role(Role::Button)
                .with_test_id(CHANGE)
                .with_label("Record a new quick-entry shortcut")
                .with_style(
                    LayoutStyle::row()
                        .h(28.0)
                        .padding(Edges::xy(10.0, 0.0))
                        .gap(8.0)
                        .align(Align::Center)
                        .min_w(0.0)
                        .max_w_full()
                        .shrink(0.0),
                )
                .with_background(tokens.accent_soft)
                .with_border(Border::new(1.0, tokens.accent_border))
                .with_radius(tokens.radius_sm)
                .with_action(record.into())
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .capture_keys()
                .child(
                    label(
                        "Press new shortcut…",
                        12.0,
                        FontWeight::Regular,
                        tokens.text_strong,
                    )
                    .ellipsis(),
                )
                .child(
                    row(4.0)
                        .child(view.kbd("Esc", true))
                        .child(label("to cancel", 11.0, FontWeight::Regular, tokens.text_muted)),
                ),
        )
    } else {
        left
            .child(view.kbd(&shown, false).with_label(format!("Shortcut {shown}")))
            .child(
                view.button(CHANGE, "Change", ButtonVariant::Ghost, None, record)
                    .with_label("Change quick-entry shortcut"),
            )
    };
    split_wrapping_row(8.0)
        .child(left)
        .child(view.button(
            "quick-entry-open",
            "Open now",
            ButtonVariant::Secondary,
            None,
            UiAction::ToggleQuickEntry,
        ))
}

fn note(view: &View<'_>, status: &QuickEntryStatus) -> Option<Element> {
    let draft = &view.state.features.settings.draft;
    let recording = draft.recording == Some(RecordTarget::QuickEntry);
    let hint = draft.record_error.as_deref().filter(|_| recording);
    let warning = view.tokens.warning;
    let shown = format_accelerator(&status.shortcut, cfg!(target_os = "macos"));
    let element = if let Some(hint) = hint {
        view.status(hint, warning)
    } else if let Some(error) = &status.error {
        view.status(&format!("{error} Try a different shortcut."), warning)
    } else if status.enabled && status.registered {
        view.muted(&format!("Press {shown} from any app to open it."))
    } else if !status.enabled {
        view.muted("The global shortcut is off. Open now still works.")
    } else {
        return None;
    };
    Some(element.with_role(Role::Text))
}
