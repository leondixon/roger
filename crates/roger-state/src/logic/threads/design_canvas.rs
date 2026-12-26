use super::artifact_save::file_extension;
use super::text::non_empty;
use crate::logic::integrations::composer_attachments::format_files_line;
use roger_protocol::{Attachment, OrchArtifact, OrchArtifactAnnotation};
use serde_json::Value;
use std::collections::HashSet;
use std::fmt::Write;

pub fn is_design_kind(kind: &str) -> bool {
    matches!(kind, "design" | "mockup")
}

pub fn is_editable_kind(kind: &str) -> bool {
    matches!(kind, "spec" | "doc" | "mermaid" | "script")
}

pub fn is_versioned_kind(kind: &str) -> bool {
    is_design_kind(kind) || is_editable_kind(kind)
}

pub fn artifact_kind_label(kind: &str) -> &'static str {
    match kind {
        "spec" => "Spec",
        "design" => "Design canvas",
        "mockup" => "Visual mockup",
        "mermaid" => "Diagram",
        "script" => "Script",
        "image" => "Screenshot",
        "video" => "Video",
        "diff" => "Diff",
        "review_guide" => "Review guide",
        "url" => "Link",
        _ => "Doc",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesignVariant {
    pub id: String,
    pub label: String,
}

fn slug(label: &str, fallback: String) -> String {
    let lower = label.to_lowercase();
    let slug = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if slug.is_empty() {
        fallback
    } else {
        slug
    }
}

fn text_of<'a>(entry: &'a Value, key: &str) -> Option<&'a str> {
    non_empty(entry.get(key).and_then(Value::as_str).map(str::trim))
}

fn bundle(raw: &str) -> Option<Value> {
    let text = raw.trim();
    if !text.starts_with('{') {
        return None;
    }
    let parsed: Value = serde_json::from_str(text).ok()?;
    let has_variants = parsed
        .get("variants")
        .and_then(Value::as_array)
        .is_some_and(|variants| !variants.is_empty());
    has_variants.then_some(parsed)
}

fn variant_of(entry: &Value, index: usize) -> DesignVariant {
    let label = text_of(entry, "label")
        .map_or_else(|| format!("Variant {}", index + 1), str::to_string);
    let id = text_of(entry, "id").map_or_else(
        || slug(&label, format!("variant-{}", index + 1)),
        str::to_string,
    );
    DesignVariant { id, label }
}

fn attribute<'a>(attributes: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = attributes;
    loop {
        let at = rest.find(name)?;
        let before = rest[..at].chars().next_back();
        rest = &rest[at + name.len()..];
        if before.is_some_and(|c| !c.is_whitespace()) {
            continue;
        }
        let Some(value) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        let value = value.trim_start();
        let quoted = value
            .chars()
            .next()
            .filter(|quote| matches!(quote, '"' | '\''));
        let value = match quoted {
            Some(quote) => value[1..].split(quote).next()?,
            None => value.split(|c: char| c.is_whitespace() || c == '>').next()?,
        };
        return non_empty(Some(value.trim()));
    }
}

pub fn design_variants(raw: &str) -> Vec<DesignVariant> {
    if let Some(parsed) = bundle(raw) {
        return parsed["variants"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .filter(|(_, entry)| entry.is_object())
            .map(|(index, entry)| variant_of(entry, index))
            .collect();
    }
    let mut variants: Vec<DesignVariant> = Vec::new();
    let mut seen = HashSet::new();
    for tail in raw.split("<template").skip(1) {
        let Some(attributes) = tail.split('>').next() else {
            continue;
        };
        if attribute(attributes, "data-variant").is_none() {
            continue;
        }
        let index = variants.len();
        let label = attribute(attributes, "data-variant")
            .map_or_else(|| format!("Variant {}", index + 1), str::to_string);
        let mut id = attribute(attributes, "data-variant-id").map_or_else(
            || slug(&label, format!("variant-{}", index + 1)),
            str::to_string,
        );
        if !seen.insert(id.clone()) {
            id = format!("{id}-{}", index + 1);
        }
        variants.push(DesignVariant { id, label });
    }
    variants
}

fn escape_attribute(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub fn compile_design_bundle(raw: &str) -> Option<String> {
    let parsed = bundle(raw)?;
    let title = text_of(&parsed, "title").unwrap_or("Design Prototype");
    let shared = parsed.get("css").and_then(Value::as_str).unwrap_or("");
    let mut templates = Vec::new();
    for (index, entry) in parsed["variants"].as_array()?.iter().enumerate() {
        if !entry.is_object() {
            return None;
        }
        let variant = variant_of(entry, index);
        let html = entry.get("html").and_then(Value::as_str).unwrap_or("");
        let css = entry.get("css").and_then(Value::as_str).unwrap_or("");
        let style = if css.is_empty() {
            String::new()
        } else {
            format!("<style>{css}</style>")
        };
        templates.push(format!(
            "<template data-variant=\"{}\" data-variant-id=\"{}\">{style}{html}</template>",
            escape_attribute(&variant.label),
            escape_attribute(&variant.id)
        ));
    }
    Some(format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"UTF-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1.0\"><title>{}</title><style>:root{{color-scheme:dark;font-family:-apple-system,BlinkMacSystemFont,'Inter',sans-serif}}body{{margin:0;background:#101012;color:#eef0f2;min-height:100vh}}{shared}</style></head><body><div id=\"roger-variant-mount\"></div>{}</body></html>",
        escape_attribute(title),
        templates.join("\n")
    ))
}

pub fn script_language(artifact: &OrchArtifact, content: &str) -> String {
    let named = artifact
        .metadata
        .get("language")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|language| !language.is_empty());
    if let Some(language) = named {
        return language.to_lowercase();
    }
    let by_path = |path: &str| {
        let language = match file_extension(path).as_str() {
            "py" => "python",
            "js" | "mjs" | "cjs" => "javascript",
            "ts" => "typescript",
            "rs" => "rust",
            "rb" => "ruby",
            "go" => "go",
            "sh" | "bash" | "zsh" => "bash",
            _ => return None,
        };
        Some(language.to_string())
    };
    if let Some(language) = artifact.path.as_deref().and_then(by_path) {
        return language;
    }
    if let Some(language) = by_path(&artifact.title) {
        return language;
    }
    let first = content.lines().next().unwrap_or("").trim().to_lowercase();
    if first.starts_with("#!") {
        if first.contains("python") {
            return "python".into();
        }
        if ["node", "bun", "deno"].iter().any(|n| first.contains(n)) {
            return "javascript".into();
        }
    }
    "bash".into()
}

pub fn annotation_files(annotations: &[&OrchArtifactAnnotation]) -> Vec<Attachment> {
    let mut seen = HashSet::new();
    annotations
        .iter()
        .flat_map(|annotation| &annotation.attachments)
        .filter(|file| seen.insert(file.id.clone()))
        .cloned()
        .collect()
}

fn line_range(annotation: &OrchArtifactAnnotation) -> Option<String> {
    let start = annotation.line_start?;
    Some(match annotation.line_end {
        Some(end) if end != 0 && end != start => format!("L{start}-{end}"),
        _ => format!("L{start}"),
    })
}

fn files_line(files: &[Attachment]) -> String {
    format_files_line(&files.iter().collect::<Vec<_>>())
}

pub fn annotations_prompt(
    artifact: &OrchArtifact,
    annotations: &[&OrchArtifactAnnotation],
) -> String {
    let version = artifact.version.max(1);
    let mut out = format!(
        "Feedback on {} artifact **\"{}\"** (`{}`, v{version}):\n\n",
        artifact.kind, artifact.title, artifact.id
    );
    if artifact.edited_by_user {
        let _ = write!(
            out,
            "- Note: I saved direct edits to v{version}. Build on that saved version.\n\n"
        );
    }
    let said = |body: &str| {
        let body = body.trim();
        if body.is_empty() {
            "See attached files".to_string()
        } else {
            body.to_string()
        }
    };
    let pins: Vec<_> = annotations.iter().filter(|a| a.kind == "pin").collect();
    let mut variants: Vec<&str> = Vec::new();
    let variant = |a: &&OrchArtifactAnnotation| {
        non_empty(a.variant_id.as_deref().map(str::trim))
            .unwrap_or("default")
            .to_string()
    };
    let names: Vec<String> = pins.iter().map(|pin| variant(pin)).collect();
    for name in &names {
        if !variants.contains(&name.as_str()) {
            variants.push(name);
        }
    }
    let mut ordinal = 1;
    for name in variants {
        let title = if name == "default" { "Main view" } else { name };
        let _ = writeln!(out, "### Spatial pins ({title})");
        for (pin, _) in pins.iter().zip(&names).filter(|(_, n)| *n == name) {
            let mut bits = Vec::new();
            if let Some(label) = non_empty(pin.element_label.as_deref()) {
                bits.push(label.to_string());
            }
            if let Some(selector) = non_empty(pin.selector.as_deref()) {
                bits.push(format!("`{selector}`"));
            }
            if let (Some(x), Some(y)) = (pin.x_pct, pin.y_pct) {
                bits.push(format!("({}%, {}%)", x.round(), y.round()));
            }
            if let Some(viewport) = non_empty(pin.viewport.as_deref()) {
                bits.push(viewport.to_string());
            }
            let header = if bits.is_empty() {
                "Canvas area".to_string()
            } else {
                bits.join(" · ")
            };
            let _ = writeln!(out, "{ordinal}. **{header}** — {}", said(&pin.body));
            if !pin.attachments.is_empty() {
                let _ = writeln!(out, "   {}", files_line(&pin.attachments));
            }
            ordinal += 1;
        }
        out.push('\n');
    }
    let notes: Vec<_> = annotations.iter().filter(|a| a.kind != "pin").collect();
    if !notes.is_empty() {
        out.push_str("### Inline document comments\n");
        for note in notes {
            let mut bits = Vec::new();
            if let Some(heading) = non_empty(note.heading.as_deref()) {
                bits.push(format!("§ {heading}"));
            }
            bits.extend(line_range(note));
            let location = if bits.is_empty() {
                String::new()
            } else {
                format!(" ({})", bits.join(" · "))
            };
            let _ = writeln!(out, "{ordinal}.{location} {}", said(&note.body));
            if !note.attachments.is_empty() {
                let _ = writeln!(out, "   {}", files_line(&note.attachments));
            }
            if let Some(quote) = non_empty(note.quote.as_deref().map(str::trim)) {
                let joined: Vec<&str> = quote.split('\n').filter(|l| !l.is_empty()).collect();
                let _ = writeln!(out, "   > {}", joined.join(" "));
            }
            ordinal += 1;
        }
        out.push('\n');
    }
    let _ = write!(
        out,
        "Please address these updates and publish the revised artifact in-place using `task_publish_artifact` with `artifact_id: \"{}\"`.",
        artifact.id
    );
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn annotation(value: Value) -> OrchArtifactAnnotation {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn variants_come_from_bundles_and_templates() {
        let bundle = r#"{"variants":[{"label":"Dense list","html":"<p>a</p>"},{"id":"cards","label":"Cards","html":"b","css":"p{}"}]}"#;
        let ids: Vec<_> = design_variants(bundle).into_iter().map(|v| v.id).collect();
        assert_eq!(ids, ["dense-list", "cards"]);
        let html = compile_design_bundle(bundle).unwrap();
        assert!(html.contains("data-variant-id=\"cards\"><style>p{}</style>b</template>"));
        let page = "<template data-variant=\"A\"></template><template class='x' data-variant='A'></template><template id=\"t\"></template>";
        let ids: Vec<_> = design_variants(page).into_iter().map(|v| v.id).collect();
        assert_eq!(ids, ["a", "a-2"]);
        assert!(design_variants("<p>plain</p>").is_empty());
        assert!(compile_design_bundle("<p>plain</p>").is_none());
    }

    #[test]
    fn the_prompt_lists_pins_by_variant_then_notes() {
        let artifact: OrchArtifact = serde_json::from_value(json!({
            "id": "oart_1", "kind": "mockup", "title": "Sign in", "version": 3,
            "edited_by_user": true
        }))
        .unwrap();
        let pin = annotation(json!({
            "id": "p", "kind": "pin", "body": "Bigger", "element_label": "Button",
            "selector": "button.go", "x_pct": 12.4, "y_pct": 80.6, "viewport": "mobile"
        }));
        let note = annotation(json!({
            "id": "n", "kind": "text", "body": " ", "heading": "Flow",
            "line_start": 3, "line_end": 5, "quote": "one\ntwo"
        }));
        let prompt = annotations_prompt(&artifact, &[&note, &pin]);
        assert_eq!(
            prompt,
            "Feedback on mockup artifact **\"Sign in\"** (`oart_1`, v3):\n\n- Note: I saved direct edits to v3. Build on that saved version.\n\n### Spatial pins (Main view)\n1. **Button · `button.go` · (12%, 81%) · mobile** — Bigger\n\n### Inline document comments\n2. (§ Flow · L3-5) See attached files\n   > one two\n\nPlease address these updates and publish the revised artifact in-place using `task_publish_artifact` with `artifact_id: \"oart_1\"`."
        );
    }
}
