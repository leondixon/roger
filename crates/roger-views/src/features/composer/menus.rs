use super::Composer;
use crate::main_view::RenderCtx;
use roger_core::{
    Anchor, Border, ComposerAction, FontWeight, IconKind, LayerKind, LinearAction, Role,
    SettingsSection, UiAction, UiCommand,
};
use roger_kit::{completions, label, paragraph, MenuItem};
use roger_layout::{Align, Element, LayerSpec, LayoutStyle, Placement, Side};
use roger_state::logic::integrations::linear_mentions::truncate_preview_text;
use roger_protocol::{LinearCommand, LinearErrorCode, LinearIssue};
use roger_state::logic::integrations::slash_skills::filter_slash_skills;

const MENTION_LIMIT: usize = 8;

const PLACEMENT: Placement = Placement {
    side: Side::Top,
    align: Align::Start,
    offset: 8.0,
};

fn note(field: &str, key: &str, text: impl Into<String>) -> MenuItem {
    let dismiss = UiAction::Ui(UiCommand::DismissTrigger { id: field.into() });
    MenuItem::new(format!("{field}-menu-{key}"), text, dismiss).disabled(true)
}

fn short(text: &str, max: usize) -> String {
    let mut chars = text.chars();
    let mut out: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

fn counted(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

pub fn menus(ctx: &RenderCtx<'_>, props: &Composer<'_>) -> Vec<Element> {
    let Some(menu) = menu(ctx, props) else {
        return Vec::new();
    };
    let preview = ctx.ui.editors.get(props.field).and_then(|editor| {
        let query = editor.trigger('@')?.query;
        mention_preview(ctx, props.field, query)
    });
    std::iter::once(menu).chain(preview).collect()
}

fn mention_preview(ctx: &RenderCtx<'_>, field: &str, query: &str) -> Option<Element> {
    let tokens = ctx.tokens;
    let found = found_issues(ctx, query);
    let highlighted = ctx.ui.popovers.highlighted();
    let issue = found
        .iter()
        .find(|issue| highlighted == Some(format!("{field}-issue-{}", issue.code).as_str()))
        .or_else(|| found.first())?;
    let searched = &ctx.state.features.linear.search_results;
    let description = searched
        .iter()
        .find(|known| known.id == issue.id)
        .map(|known| truncate_preview_text(&known.description, 400).text)
        .filter(|text| !text.is_empty());
    let mut card = Element::column(Role::Tooltip)
        .with_test_id(format!("{field}-mention-preview"))
        .with_label(format!("Preview of {}", issue.code))
        .with_style(LayoutStyle::column().w(280.0).p(11.0).gap(8.0))
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(tokens.radius_lg)
        .with_layer(LayerSpec {
            kind: LayerKind::Tooltip,
            anchor: Some(Anchor::Node(format!("{field}-linear-menu"))),
            placement: Placement {
                side: Side::Top,
                align: Align::End,
                offset: 6.0,
            },
            dismiss: None,
            takes_focus: false,
            autofocus: None,
            inert: true,
        })
        .child(label(
            format!("{} · {}", issue.code, issue.status),
            tokens.size_xs,
            FontWeight::Medium,
            tokens.text_muted,
        ))
        .child(paragraph(issue.title, 12.5, tokens.text_primary, 1.35));
    if let Some(description) = description {
        card = card.child(paragraph(description, 11.5, tokens.text_secondary, 1.4));
    }
    Some(card.child(label(
        "Enter or click to mention & attach",
        11.0,
        FontWeight::Regular,
        tokens.text_muted,
    )))
}

fn menu(ctx: &RenderCtx<'_>, props: &Composer<'_>) -> Option<Element> {
    let editor = ctx.ui.editors.get(props.field)?;
    let (name, items) = if let Some(trigger) = editor.trigger('/') {
        (
            "skills",
            skill_items(ctx, props.field, trigger.range, trigger.query),
        )
    } else {
        let trigger = editor.trigger('@')?;
        (
            "linear",
            issue_items(ctx, props, trigger.range, trigger.query),
        )
    };
    let id = format!("{}-{name}-menu", props.field);
    completions(ctx.ui, &id, props.field, PLACEMENT, items, ctx.tokens)
}

fn skill_items(
    ctx: &RenderCtx<'_>,
    field: &str,
    range: (usize, usize),
    query: &str,
) -> Vec<MenuItem> {
    let skills = &ctx.state.features.chats.skills;
    let loading = skills.is_empty()
        && ctx.state.chat.as_ref().is_some_and(|chat| {
            ctx.state.is_loading(roger_protocol::ChatCommand::Skills {
                chat_id: Some(chat.id.clone()),
                project_id: ctx.state.launcher_project_id(),
                agent_id: Some(chat.agent_id.clone()).filter(|id| !id.is_empty()),
            })
        });
    let found = filter_slash_skills(skills, query);
    let count = if loading {
        "Loading…".to_string()
    } else {
        counted(found.len(), "skill")
    };
    let mut items = vec![note(field, "header", format!("Skills · {count}"))];
    if found.is_empty() {
        let empty = if loading {
            "Loading skills…".to_string()
        } else if query.is_empty() {
            "No skills loaded".to_string()
        } else {
            format!("No matching skills for \"/{query}\"")
        };
        items.push(note(field, "empty", empty));
    }
    items.extend(found.into_iter().map(|skill| {
        let insert = UiCommand::InsertText {
            id: field.to_string(),
            text: format!("/{} ", skill.name),
            range: Some(range),
        };
        let mut label = format!("/{}", skill.name);
        if let Some(argument) = skill.argument_hint.as_deref() {
            label.push_str(&format!(" {argument}"));
        }
        if !skill.description.is_empty() {
            label.push_str(&format!(" · {}", short(&skill.description, 40)));
        }
        let badge = if skill.source == "builtin" {
            "roger"
        } else {
            skill.source.as_str()
        };
        MenuItem::new(
            format!("{field}-skill-{}", skill.name),
            label,
            UiAction::Ui(insert),
        )
        .hint(badge)
    }));
    items
}

struct Found<'a> {
    id: &'a str,
    code: &'a str,
    title: &'a str,
    status: &'a str,
}

fn found_issues<'a>(ctx: &RenderCtx<'a>, query: &str) -> Vec<Found<'a>> {
    let query = query.to_lowercase();
    let matches = |code: &str, title: &str| {
        code.to_lowercase().contains(&query) || title.to_lowercase().contains(&query)
    };
    let assigned = ctx.state.linear_issues.iter().map(|issue| Found {
        id: &issue.id,
        code: &issue.identifier,
        title: &issue.title,
        status: &issue.state.name,
    });
    let searched: &[LinearIssue] = if query.is_empty() {
        &[]
    } else {
        &ctx.state.features.linear.search_results
    };
    let mut found: Vec<Found<'a>> = assigned
        .filter(|issue| matches(issue.code, issue.title))
        .take(MENTION_LIMIT)
        .collect();
    for issue in searched {
        if found.len() >= MENTION_LIMIT {
            break;
        }
        if found.iter().all(|known| known.id != issue.id) {
            found.push(Found {
                id: &issue.id,
                code: &issue.identifier,
                title: &issue.title,
                status: &issue.status,
            });
        }
    }
    found
}

fn issue_items(
    ctx: &RenderCtx<'_>,
    props: &Composer<'_>,
    range: (usize, usize),
    query: &str,
) -> Vec<MenuItem> {
    let field = props.field;
    let settings = |key: &str, text: &str| {
        let open = UiAction::OpenSettings(SettingsSection::Integrations);
        MenuItem::new(format!("{field}-menu-{key}"), text, open).icon(IconKind::Settings)
    };
    let refresh = |key: &str, text: &str| {
        let action = LinearAction::Refresh.into();
        MenuItem::new(format!("{field}-menu-{key}"), text, action).icon(IconKind::Refresh)
    };
    let error = ctx.state.features.linear.error.as_ref();
    if error.is_some_and(|error| error.code == LinearErrorCode::NotConfigured) {
        return vec![
            note(field, "header", "Linear is not connected yet"),
            note(
                field,
                "setup",
                "Add your Linear API key in Settings to mention and attach issues with @.",
            ),
            settings("connect", "Connect Linear"),
        ];
    }
    let found = found_issues(ctx, query);
    let loading = ctx.state.is_loading(LinearCommand::Assigned {
        assignee: ctx.state.linear_scope(),
    });
    let searching = !query.is_empty()
        && ctx.state.is_loading(LinearCommand::Search {
            q: Some(query.to_string()),
            status: None,
        });
    let count = if searching {
        "Searching…".to_string()
    } else if loading {
        "Loading…".to_string()
    } else {
        counted(found.len(), "issue")
    };
    let mut items = vec![note(field, "header", format!("Linear issues · {count}"))];
    if found.is_empty() {
        if error.is_some() {
            items.push(note(field, "error", "Couldn't load Linear issues"));
            items.push(refresh("retry", "Retry"));
            items.push(settings("key", "Check API Key"));
            return items;
        }
        let empty = if searching {
            format!("Searching Linear for \"@{query}\"…")
        } else if loading {
            "Loading Linear issues…".to_string()
        } else if query.is_empty() {
            "No Linear issues found".to_string()
        } else {
            format!("No matching Linear issues for \"@{query}\"")
        };
        items.push(note(field, "empty", empty));
        return items;
    }
    items.extend(found.into_iter().map(|issue| {
        let mention = ComposerAction::Mention {
            field: field.to_string(),
            draft: props.draft.to_string(),
            range,
            issue_id: issue.id.to_string(),
        };
        MenuItem::new(
            format!("{field}-issue-{}", issue.code),
            format!("{}  {}", issue.code, short(issue.title, 34)),
            mention.into(),
        )
        .hint(issue.status)
    }));
    items.push(refresh("refresh", "Refresh Linear issues"));
    items
}
