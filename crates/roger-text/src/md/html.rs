//! Serialises the tree to the Svelte renderer's HTML so its test tables carry over unchanged.

use super::{Block, CellAlign, Inline, LinkTarget, ListItem, Slide};
use crate::AlertKind;

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn attr(s: &str) -> String {
    escape(s).replace('\'', "&#39;").replace('\n', "&#10;")
}

pub fn inlines(content: &[Inline]) -> String {
    content.iter().map(inline).collect()
}

fn inline(node: &Inline) -> String {
    match node {
        Inline::Text(t) => escape(t),
        Inline::Break => "<br>".into(),
        Inline::Code(c) => format!("<code>{}</code>", escape(c)),
        Inline::Strong(c) => format!("<strong>{}</strong>", inlines(c)),
        Inline::Emphasis(c) => format!("<em>{}</em>", inlines(c)),
        Inline::Strike(c) => format!("<del>{}</del>", inlines(c)),
        Inline::Image { src, alt } => {
            format!(r#"<img class="md-img" src="{}" alt="{}">"#, attr(src), attr(alt))
        }
        Inline::Mention { text, everyone } => format!(
            r#"<span class="mention-pill{}">{}</span>"#,
            if *everyone { " mention-all" } else { "" },
            escape(text)
        ),
        Inline::Link { target, content } => link(target, content),
    }
}

fn link(target: &LinkTarget, content: &[Inline]) -> String {
    let body = inlines(content);
    match target {
        LinkTarget::Url(href) => format!(
            r#"<a href="{}" target="_blank" rel="noopener noreferrer" data-md-link="true">{body}</a>"#,
            attr(href)
        ),
        LinkTarget::DomainChip(href) => {
            format!(r#"<a href="{}" class="md-domain-chip">{body}</a>"#, attr(href))
        }
        LinkTarget::Anchor(id) => {
            format!(r##"<a href="#{}" data-md-anchor="true">{body}</a>"##, attr(id))
        }
        LinkTarget::File(f) => {
            let is_code = matches!(content, [Inline::Code(_)]);
            let line = |name: &str, n: Option<u32>| {
                n.map_or(String::new(), |n| format!(r#" data-line-{name}="{n}""#))
            };
            format!(
                r#"<a href="{}" class="md-file-link{}" data-md-file="true" data-file-path="{}"{}{} title="{}"><svg class="md-file-link-ico"></svg><span class="md-file-link-label">{body}</span></a>"#,
                attr(&f.href),
                if is_code { " md-file-link--code" } else { "" },
                attr(&f.path),
                line("start", f.line_start),
                line("end", f.line_end),
                attr(&f.title()),
            )
        }
        LinkTarget::Action { name, arg } => format!(
            r#"<button type="button" class="md-action-btn" data-md-action="{}" data-md-action-arg="{}">{body}</button>"#,
            attr(name),
            attr(arg)
        ),
        LinkTarget::Status(r) => {
            format!(r#"<span class="status-ref" data-status-ref="{}">{body}</span>"#, attr(r))
        }
        LinkTarget::Artifact(r) => {
            format!(r#"<span class="artifact-ref" data-artifact-ref="{}">{body}</span>"#, attr(r))
        }
        LinkTarget::Issue { key, href } => format!(
            r#"<span class="status-ref" data-status-ref="{key}"><a href="{}" class="issue-link">{body}</a></span>"#,
            attr(href)
        ),
    }
}

pub fn blocks(list: &[Block]) -> String {
    list.iter().map(block).collect()
}

fn container(body: &[Block]) -> String {
    let tight = super::is_tight(body);
    body.iter()
        .map(|b| match b {
            Block::Paragraph(content) if tight => inlines(content),
            b => block(b),
        })
        .collect()
}

fn item(item: &ListItem) -> String {
    let Some(checked) = item.task else {
        return format!("<li>{}</li>", container(&item.body));
    };
    let first = match item.body.first() {
        Some(Block::Paragraph(content)) => inlines(content),
        Some(b) => block(b),
        None => String::new(),
    };
    format!(
        r#"<li class="task-list-item"><input type="checkbox" class="task-checkbox" disabled{}><span>{first}</span>{}</li>"#,
        if checked { " checked" } else { "" },
        blocks(item.body.get(1..).unwrap_or_default())
    )
}

fn block(b: &Block) -> String {
    match b {
        Block::Paragraph(content) => format!("<p>{}</p>", inlines(content)),
        Block::Heading { level, id, content } => {
            let id = id.as_ref().map_or(String::new(), |id| format!(r#" id="{id}""#));
            format!("<h{level}{id}>{}</h{level}>", inlines(content))
        }
        Block::Rule => "<hr>".into(),
        Block::Code { code, .. } => format!("<pre>{}</pre>", escape(code)),
        Block::Mermaid { source, closed } => {
            format!(r#"<pre class="mermaid" data-closed="{closed}">{}</pre>"#, escape(source))
        }
        Block::Carousel(slides) => slides
            .iter()
            .map(|s| match s {
                Slide::Image { src, alt } => inline(&Inline::Image {
                    src: src.clone(),
                    alt: alt.clone(),
                }),
                Slide::Blocks(b) => blocks(b),
            })
            .collect(),
        Block::Table { align, head, rows } => {
            let cells = |tag: &str, scope: &str, row: &[Vec<Inline>]| -> String {
                row.iter()
                    .zip(align)
                    .map(|(cell, align)| {
                        let style = match align {
                            CellAlign::Left => "",
                            CellAlign::Center => r#" style="text-align:center""#,
                            CellAlign::Right => r#" style="text-align:right""#,
                        };
                        format!("<{tag}{scope}{style}>{}</{tag}>", inlines(cell))
                    })
                    .collect()
            };
            let rows: String = rows
                .iter()
                .map(|r| format!("<tr>{}</tr>", cells("td", "", r)))
                .collect();
            format!(
                "<table><thead><tr>{}</tr></thead><tbody>{rows}</tbody></table>",
                cells("th", r#" scope="col""#, head)
            )
        }
        Block::Quote(body) => format!("<blockquote>{}</blockquote>", container(body)),
        Block::Alert { kind, body } => {
            let name = match kind {
                AlertKind::Note => "note",
                AlertKind::Tip => "tip",
                AlertKind::Important => "important",
                AlertKind::Warning => "warning",
                AlertKind::Caution => "caution",
            };
            format!(r#"<div class="md-alert md-alert-{name}">{}</div>"#, container(body))
        }
        Block::List {
            ordered,
            start,
            items,
        } => {
            let tag = if *ordered { "ol" } else { "ul" };
            let class = if items.first().is_some_and(|i| i.task.is_some()) {
                r#" class="task-list""#
            } else {
                ""
            };
            let start = if *ordered && *start != 1 {
                format!(r#" start="{start}""#)
            } else {
                String::new()
            };
            let items: String = items.iter().map(item).collect();
            format!("<{tag}{class}{start}>{items}</{tag}>")
        }
    }
}
