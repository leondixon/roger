use leptos::prelude::*;

fn inline(text: &str) -> Vec<AnyView> {
    let mut out = Vec::new();
    for (index, part) in text.split('`').enumerate() {
        if part.is_empty() {
            continue;
        }
        if index % 2 == 1 {
            out.push(view! { <code>{part.to_string()}</code> }.into_any());
            continue;
        }
        for (bold, piece) in part.split("**").enumerate() {
            if piece.is_empty() {
                continue;
            }
            if bold % 2 == 1 {
                out.push(view! { <strong>{piece.to_string()}</strong> }.into_any());
            } else {
                out.push(piece.to_string().into_any());
            }
        }
    }
    out
}

fn flush_paragraph(lines: &mut Vec<&str>, out: &mut Vec<AnyView>) {
    if lines.is_empty() {
        return;
    }
    let text = lines.join("\n");
    lines.clear();
    out.push(view! { <p>{inline(&text)}</p> }.into_any());
}

fn flush_list(items: &mut Vec<String>, out: &mut Vec<AnyView>) {
    if items.is_empty() {
        return;
    }
    let rows = items
        .drain(..)
        .map(|item| view! { <li>{inline(&item)}</li> })
        .collect_view();
    out.push(view! { <ul>{rows}</ul> }.into_any());
}

pub fn render(source: &str) -> AnyView {
    let mut out = Vec::new();
    let mut paragraph: Vec<&str> = Vec::new();
    let mut list: Vec<String> = Vec::new();
    let mut code: Option<Vec<&str>> = None;
    for line in source.lines() {
        if line.trim_start().starts_with("```") {
            if let Some(body) = code.take() {
                let text = body.join("\n");
                out.push(view! { <pre><code>{text}</code></pre> }.into_any());
            } else {
                flush_paragraph(&mut paragraph, &mut out);
                flush_list(&mut list, &mut out);
                code = Some(Vec::new());
            }
            continue;
        }
        if let Some(body) = code.as_mut() {
            body.push(line);
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            flush_paragraph(&mut paragraph, &mut out);
            flush_list(&mut list, &mut out);
            continue;
        }
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
            flush_paragraph(&mut paragraph, &mut out);
            flush_list(&mut list, &mut out);
            let text = trimmed[hashes..].trim().to_string();
            out.push(view! { <h4 class=format!("h{hashes}")>{inline(&text)}</h4> }.into_any());
            continue;
        }
        let bullet = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "));
        if let Some(item) = bullet {
            flush_paragraph(&mut paragraph, &mut out);
            list.push(item.to_string());
            continue;
        }
        flush_list(&mut list, &mut out);
        paragraph.push(line);
    }
    if let Some(body) = code {
        let text = body.join("\n");
        out.push(view! { <pre><code>{text}</code></pre> }.into_any());
    }
    flush_paragraph(&mut paragraph, &mut out);
    flush_list(&mut list, &mut out);
    view! { <div class="md">{out}</div> }.into_any()
}
