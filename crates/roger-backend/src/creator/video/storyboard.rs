use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SceneLayout {
    HeroOverview,
    ArchitectureFlow,
    BeforeAfter,
    KeyChanges,
    ParallelSlices,
    OpenDecisions,
    VerificationSummary,
    SiteShowcase,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShowcaseItem {
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub highlight: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub cue: Option<String>,
    #[serde(default)]
    pub image_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FlowNode {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub sublabel: String,
    #[serde(default)]
    pub cue: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FlowEdge {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompareColumn {
    pub title: String,
    #[serde(default)]
    pub items: Vec<String>,
    #[serde(default)]
    pub tone: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChangeCard {
    pub title: String,
    #[serde(default)]
    pub badge: String,
    pub detail: String,
    #[serde(default)]
    pub cue: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SliceLane {
    pub name: String,
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub items: Vec<String>,
    #[serde(default)]
    pub cue: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DecisionItem {
    pub prompt: String,
    #[serde(default)]
    pub recommendation: String,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub cue: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NarrationSegment {
    #[serde(default)]
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub reveals: Vec<String>,
    #[serde(default)]
    pub active: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InfographicScene {
    pub id: String,
    pub layout: SceneLayout,
    #[serde(default)]
    pub kicker: String,
    pub headline: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub narration: String,
    #[serde(default)]
    pub segments: Vec<NarrationSegment>,
    #[serde(default)]
    pub bullets: Vec<String>,
    #[serde(default)]
    pub nodes: Vec<FlowNode>,
    #[serde(default)]
    pub edges: Vec<FlowEdge>,
    #[serde(default)]
    pub left: Option<CompareColumn>,
    #[serde(default)]
    pub right: Option<CompareColumn>,
    #[serde(default)]
    pub cards: Vec<ChangeCard>,
    #[serde(default)]
    pub lanes: Vec<SliceLane>,
    #[serde(default)]
    pub decisions: Vec<DecisionItem>,
    #[serde(default)]
    pub checks: Vec<String>,
    #[serde(default)]
    pub sites: Vec<ShowcaseItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Storyboard {
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub accent: String,
    pub scenes: Vec<InfographicScene>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedNarration {
    pub plain_text: String,
    pub words: Vec<String>,
    pub cue_word_indices: Vec<(String, usize)>,
}

pub const MAX_TTS_CHUNK_CHARS: usize = 260;

pub fn sanitize_id_token(raw: &str, fallback: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return fallback.to_string();
    }
    let cleaned: String = trimmed
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.chars().all(|c| c == '_') {
        fallback.to_string()
    } else {
        cleaned
    }
}

pub fn parse_narration_cues(raw: &str) -> ParsedNarration {
    let mut plain = String::with_capacity(raw.len());
    let mut words: Vec<String> = Vec::new();
    let mut cue_word_indices: Vec<(String, usize)> = Vec::new();
    let mut pending_cues: Vec<String> = Vec::new();
    let mut cur_word = String::new();
    let mut chars = raw.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '{' {
            if !cur_word.is_empty() {
                words.push(std::mem::take(&mut cur_word));
            }
            let mut name = String::new();
            for next_ch in chars.by_ref() {
                if next_ch == '}' {
                    break;
                }
                name.push(next_ch);
            }
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                pending_cues.push(trimmed.to_string());
            }
            continue;
        }
        if ch.is_whitespace() {
            if !cur_word.is_empty() {
                words.push(std::mem::take(&mut cur_word));
            }
            if !plain.is_empty() && !plain.ends_with(' ') {
                plain.push(' ');
            }
        } else {
            if cur_word.is_empty() && !pending_cues.is_empty() {
                let idx = words.len();
                for cue in pending_cues.drain(..) {
                    cue_word_indices.push((cue, idx));
                }
            }
            cur_word.push(ch);
            plain.push(ch);
        }
    }

    if !cur_word.is_empty() {
        words.push(cur_word);
    }
    for cue in pending_cues.drain(..) {
        cue_word_indices.push((cue, words.len()));
    }

    ParsedNarration {
        plain_text: plain.trim().to_string(),
        words,
        cue_word_indices,
    }
}

pub fn split_for_tts_chunks(text: &str, max_chars: usize) -> Vec<String> {
    let trimmed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if trimmed.is_empty() {
        return Vec::new();
    }
    let limit = max_chars.max(40);
    if trimmed.chars().count() <= limit {
        return vec![trimmed];
    }

    let mut sentences = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = trimmed.chars().collect();
    for (idx, &ch) in chars.iter().enumerate() {
        current.push(ch);
        let next = chars.get(idx + 1).copied();
        let at_sentence_end = matches!(ch, '.' | '?' | '!') && next.is_none_or(char::is_whitespace);
        if at_sentence_end {
            let piece = current.trim();
            if !piece.is_empty() {
                sentences.push(piece.to_string());
            }
            current.clear();
        }
    }
    if !current.trim().is_empty() {
        sentences.push(current.trim().to_string());
    }

    let mut out = Vec::new();
    let mut bucket = String::new();
    for sentence in sentences {
        let s_len = sentence.chars().count();
        if s_len > limit {
            if !bucket.is_empty() {
                out.push(std::mem::take(&mut bucket));
            }
            split_long_sentence(&sentence, limit, &mut out);
            continue;
        }
        let b_len = bucket.chars().count();
        if !bucket.is_empty() && b_len + 1 + s_len > limit {
            out.push(std::mem::take(&mut bucket));
        }
        if !bucket.is_empty() {
            bucket.push(' ');
        }
        bucket.push_str(&sentence);
    }
    if !bucket.is_empty() {
        out.push(bucket);
    }
    out
}

fn split_long_sentence(sentence: &str, limit: usize, out: &mut Vec<String>) {
    let words: Vec<&str> = sentence.split_whitespace().collect();
    if words.is_empty() {
        return;
    }
    let mut cur = String::new();
    for word in words {
        let w_len = word.chars().count();
        let c_len = cur.chars().count();
        if !cur.is_empty() && c_len + 1 + w_len > limit {
            out.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
        let soft_break = (word.ends_with(',') || word.ends_with(';') || word.ends_with(':'))
            && cur.chars().count() >= (limit * 2) / 3;
        if soft_break {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
}

fn split_camel_word(token: &str) -> String {
    let chars: Vec<char> = token.chars().collect();
    if chars.len() < 4 {
        return token.to_string();
    }
    let mut out = String::with_capacity(token.len() + 4);
    for i in 0..chars.len() {
        let ch = chars[i];
        if i > 0 && ch.is_ascii_uppercase() {
            let prev = chars[i - 1];
            let next = chars.get(i + 1).copied();
            let boundary = prev.is_ascii_lowercase()
                || prev.is_ascii_digit()
                || (prev.is_ascii_uppercase() && next.is_some_and(|n| n.is_ascii_lowercase()));
            if boundary {
                out.push(' ');
            }
        }
        out.push(ch);
    }
    out
}

fn expand_dimension_token(token: &str) -> Option<String> {
    let sep_pos = token
        .char_indices()
        .find(|(_, c)| *c == 'x' || *c == 'X' || *c == '×')
        .map(|(i, _)| i)?;
    let sep_len = token[sep_pos..].chars().next()?.len_utf8();
    let left = &token[..sep_pos];
    let right = &token[sep_pos + sep_len..];
    if left.is_empty() || right.is_empty() {
        return None;
    }
    let right_digits: String = right.chars().take_while(|c| c.is_ascii_digit()).collect();
    let suffix = &right[right_digits.len()..];
    if left.chars().all(|c| c.is_ascii_digit())
        && !right_digits.is_empty()
        && suffix.chars().all(|c| !c.is_alphanumeric())
    {
        return Some(format!("{left} by {right_digits}{suffix}"));
    }
    None
}

fn expand_extension_token(token: &str) -> String {
    let punct_end = token
        .rfind(|c: char| c.is_alphanumeric())
        .map(|idx| idx + token[idx..].chars().next().map_or(0, char::len_utf8))
        .unwrap_or(token.len());
    let core = &token[..punct_end];
    let trailing = &token[punct_end..];

    let replacements = [
        (".svelte", " svelte"),
        (".tsx", " t s x"),
        (".jsx", " j s x"),
        (".ts", " typescript"),
        (".mjs", " mjs"),
        (".js", " javascript"),
        (".rs", " rust"),
        (".json", " json"),
        (".html", " html"),
        (".css", " css"),
        (".md", " markdown"),
        (".mp4", " mp4"),
        (".wav", " wav"),
    ];
    let lower = core.to_ascii_lowercase();
    for (ext, spoken) in replacements {
        if lower.ends_with(ext) && core.len() > ext.len() {
            let stem = &core[..core.len() - ext.len()];
            return format!("{stem}{spoken}{trailing}");
        }
    }
    token.to_string()
}

pub fn normalize_spoken_text(raw: &str) -> String {
    let cleaned = raw
        .replace("->", " to ")
        .replace("=>", " to ")
        .replace('→', " to ")
        .replace("::", " ")
        .replace(['`', '{', '}', '*'], " ")
        .replace('—', ", ")
        .replace('–', " to ");

    let mut out_words = Vec::new();
    for raw_word in cleaned.split_whitespace() {
        let with_ext = expand_extension_token(raw_word);
        let sub_parts: Vec<&str> = with_ext.split('/').collect();
        let joined_slash = if sub_parts.len() > 1
            && sub_parts
                .iter()
                .all(|p| !p.is_empty() && p.chars().any(|c| c.is_alphabetic()))
        {
            sub_parts.join(" and ")
        } else {
            with_ext.replace('/', " ")
        };

        for piece in joined_slash.replace('_', " ").split_whitespace() {
            if let Some(dim) = expand_dimension_token(piece) {
                out_words.push(dim);
            } else {
                out_words.push(split_camel_word(piece));
            }
        }
    }

    out_words.join(" ").split_whitespace().collect::<Vec<_>>().join(" ")
}

impl InfographicScene {
    #[cfg(test)]
    pub fn target_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        match self.layout {
            SceneLayout::HeroOverview => {
                for idx in 0..self.bullets.len().min(4) {
                    ids.push(format!("bullet_{idx}"));
                }
            }
            SceneLayout::ArchitectureFlow => {
                for (idx, n) in self.nodes.iter().take(8).enumerate() {
                    let target = n
                        .cue
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| {
                            if n.id.trim().is_empty() {
                                format!("node_{idx}")
                            } else {
                                n.id.trim().to_string()
                            }
                        });
                    ids.push(target);
                }
            }
            SceneLayout::BeforeAfter => {
                if let Some(left) = &self.left {
                    ids.push("left_col".to_string());
                    for idx in 0..left.items.len().min(5) {
                        ids.push(format!("left_{idx}"));
                    }
                }
                if let Some(right) = &self.right {
                    ids.push("right_col".to_string());
                    for idx in 0..right.items.len().min(5) {
                        ids.push(format!("right_{idx}"));
                    }
                }
            }
            SceneLayout::KeyChanges => {
                for (idx, c) in self.cards.iter().take(6).enumerate() {
                    let target = c
                        .cue
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("card_{idx}"));
                    ids.push(target);
                }
            }
            SceneLayout::ParallelSlices => {
                for (idx, l) in self.lanes.iter().take(5).enumerate() {
                    let target = l
                        .cue
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("lane_{idx}"));
                    ids.push(target);
                }
            }
            SceneLayout::OpenDecisions => {
                for (idx, d) in self.decisions.iter().take(4).enumerate() {
                    let target = d
                        .cue
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("dec_{idx}"));
                    ids.push(target);
                }
            }
            SceneLayout::VerificationSummary => {
                for idx in 0..self.checks.len().min(6) {
                    ids.push(format!("check_{idx}"));
                }
                for idx in 0..self.bullets.len().min(6) {
                    ids.push(format!("bullet_{idx}"));
                }
            }
            SceneLayout::SiteShowcase => {
                for (idx, s) in self.sites.iter().take(8).enumerate() {
                    let target = s
                        .cue
                        .as_deref()
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("site_{idx}"));
                    ids.push(target);
                }
            }
        }
        ids
    }

    pub fn normalized_segments(&self) -> Vec<NarrationSegment> {
        let mut out = Vec::new();
        if !self.segments.is_empty() {
            for seg in &self.segments {
                let parsed = parse_narration_cues(&seg.text);
                if parsed.plain_text.is_empty() {
                    continue;
                }
                let mut reveals: Vec<String> = seg
                    .reveals
                    .iter()
                    .map(|r| r.trim().to_string())
                    .filter(|r| !r.is_empty())
                    .collect();
                for (cue, _) in &parsed.cue_word_indices {
                    if !reveals.iter().any(|r| r == cue) {
                        reveals.push(cue.clone());
                    }
                }
                let active = seg
                    .active
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| reveals.first().cloned());

                let chunks = split_for_tts_chunks(&parsed.plain_text, MAX_TTS_CHUNK_CHARS);
                let base_id = sanitize_id_token(&seg.id, &format!("b{}", out.len()));
                for (ci, chunk_text) in chunks.into_iter().enumerate() {
                    let id = if ci == 0 {
                        base_id.clone()
                    } else {
                        format!("{base_id}_{ci}")
                    };
                    out.push(NarrationSegment {
                        id,
                        text: chunk_text,
                        reveals: if ci == 0 { reveals.clone() } else { Vec::new() },
                        active: active.clone(),
                    });
                }
            }
            return out;
        }

        let parsed = parse_narration_cues(&self.narration);
        if parsed.plain_text.is_empty() {
            return out;
        }

        let mut split_points: Vec<(usize, Vec<String>)> = Vec::new();
        for (cue, idx) in &parsed.cue_word_indices {
            if let Some(existing) = split_points.iter_mut().find(|(i, _)| i == idx) {
                if !existing.1.iter().any(|c| c == cue) {
                    existing.1.push(cue.clone());
                }
            } else {
                split_points.push((*idx, vec![cue.clone()]));
            }
        }
        split_points.sort_by_key(|(idx, _)| *idx);

        let mut raw_runs: Vec<(String, Vec<String>)> = Vec::new();
        if split_points.is_empty() {
            raw_runs.push((parsed.plain_text.clone(), Vec::new()));
        } else {
            let mut cursor = 0usize;
            if split_points[0].0 > 0 {
                let prefix = parsed.words[0..split_points[0].0.min(parsed.words.len())].join(" ");
                if !prefix.is_empty() {
                    raw_runs.push((prefix, Vec::new()));
                }
                cursor = split_points[0].0;
            }
            for (pos, (start_idx, cues)) in split_points.iter().enumerate() {
                let start = (*start_idx).max(cursor).min(parsed.words.len());
                let end = split_points
                    .get(pos + 1)
                    .map(|(n, _)| (*n).min(parsed.words.len()))
                    .unwrap_or(parsed.words.len());
                if start < end {
                    let text = parsed.words[start..end].join(" ");
                    raw_runs.push((text, cues.clone()));
                } else if !cues.is_empty() {
                    if let Some(last) = raw_runs.last_mut() {
                        for c in cues {
                            if !last.1.iter().any(|x| x == c) {
                                last.1.push(c.clone());
                            }
                        }
                    }
                }
                cursor = end;
            }
        }

        for (run_text, cues) in raw_runs {
            let active = cues.first().cloned();
            let chunks = split_for_tts_chunks(&run_text, MAX_TTS_CHUNK_CHARS);
            for (ci, chunk_text) in chunks.into_iter().enumerate() {
                let id = format!("b{}", out.len());
                out.push(NarrationSegment {
                    id,
                    text: chunk_text,
                    reveals: if ci == 0 { cues.clone() } else { Vec::new() },
                    active: active.clone(),
                });
            }
        }

        out
    }
}

impl Storyboard {
    pub fn validate(&self) -> Result<(), String> {
        if self.title.trim().is_empty() {
            return Err("Storyboard title is empty".to_string());
        }
        if self.scenes.is_empty() {
            return Err("Storyboard must include at least one scene".to_string());
        }
        if self.scenes.len() > 16 {
            return Err("Storyboard exceeds maximum of 16 scenes".to_string());
        }
        for (idx, scene) in self.scenes.iter().enumerate() {
            if scene.headline.trim().is_empty() {
                return Err(format!("Scene {} is missing a headline", idx + 1));
            }
            if scene.normalized_segments().is_empty() {
                return Err(format!("Scene {} is missing narration text", idx + 1));
            }
        }
        Ok(())
    }

    pub fn sanitize(&mut self) {
        self.title = self.title.trim().to_string();
        self.subtitle = self.subtitle.trim().to_string();
        if self.accent.trim().is_empty() {
            self.accent = "#6366f1".to_string();
        }
        for (idx, scene) in self.scenes.iter_mut().enumerate() {
            let fallback_id = format!("scene_{}", idx + 1);
            scene.id = sanitize_id_token(&scene.id, &fallback_id);
            scene.kicker = scene.kicker.trim().to_string();
            scene.headline = scene.headline.trim().to_string();
            scene.summary = scene.summary.trim().to_string();
            scene.narration = scene.narration.trim().to_string();
            for (seg_idx, seg) in scene.segments.iter_mut().enumerate() {
                seg.id = sanitize_id_token(&seg.id, &format!("b{seg_idx}"));
                seg.text = seg.text.trim().to_string();
                seg.reveals = seg
                    .reveals
                    .iter()
                    .map(|r| r.trim().to_string())
                    .filter(|r| !r.is_empty())
                    .collect();
                seg.active = seg
                    .active
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
            }
            scene.segments.retain(|seg| !seg.text.is_empty());
            if scene.narration.is_empty() && !scene.segments.is_empty() {
                scene.narration = scene
                    .segments
                    .iter()
                    .map(|s| s.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
            }
            for site in &mut scene.sites {
                site.title = site.title.trim().to_string();
                site.subtitle = site.subtitle.trim().to_string();
                site.url = site.url.trim().to_string();
                site.highlight = site.highlight.trim().to_string();
                site.tags = site
                    .tags
                    .iter()
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty())
                    .take(3)
                    .collect();
                site.cue = site
                    .cue
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                site.image_path = site
                    .image_path
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_inline_cues_without_corrupting_narration() {
        let parsed = parse_narration_cues("{intro}First we parse {flow}the plan.");
        assert_eq!(parsed.plain_text, "First we parse the plan.");
        assert_eq!(parsed.words, vec!["First", "we", "parse", "the", "plan."]);
        assert_eq!(
            parsed.cue_word_indices,
            vec![("intro".to_string(), 0), ("flow".to_string(), 3)]
        );
    }

    #[test]
    fn validates_minimal_storyboard() {
        let mut sb = Storyboard {
            title: "Plan Explainer".to_string(),
            subtitle: "Overview".to_string(),
            accent: String::new(),
            scenes: vec![InfographicScene {
                id: String::new(),
                layout: SceneLayout::HeroOverview,
                kicker: "Goal".to_string(),
                headline: "Auto-generate videos".to_string(),
                summary: "Non-blocking explainers".to_string(),
                narration: "{start}Generate videos automatically.".to_string(),
                segments: vec![],
                bullets: vec!["Fast".to_string()],
                nodes: vec![],
                edges: vec![],
                left: None,
                right: None,
                cards: vec![],
                lanes: vec![],
                decisions: vec![],
                checks: vec![],
                sites: vec![],
            }],
        };
        sb.sanitize();
        assert!(sb.validate().is_ok());
        assert_eq!(sb.scenes[0].id, "scene_1");
        assert_eq!(sb.accent, "#6366f1");
    }

    #[test]
    fn normalizes_segments_from_explicit_beats_and_legacy_cues() {
        let explicit = InfographicScene {
            id: "s1".to_string(),
            layout: SceneLayout::BeforeAfter,
            kicker: String::new(),
            headline: "Before vs After".to_string(),
            summary: String::new(),
            narration: String::new(),
            segments: vec![
                NarrationSegment {
                    id: String::new(),
                    text: "Old icons blur at small sizes.".to_string(),
                    reveals: vec!["left_col".to_string(), "left_0".to_string()],
                    active: Some("left_col".to_string()),
                },
                NarrationSegment {
                    id: String::new(),
                    text: "New icons snap cleanly to a 16x16 grid.".to_string(),
                    reveals: vec!["right_col".to_string(), "right_0".to_string()],
                    active: Some("right_col".to_string()),
                },
            ],
            bullets: vec![],
            nodes: vec![],
            edges: vec![],
            left: Some(CompareColumn {
                title: "Before".to_string(),
                items: vec!["Blurry".to_string()],
                tone: "bad".to_string(),
            }),
            right: Some(CompareColumn {
                title: "After".to_string(),
                items: vec!["Crisp".to_string()],
                tone: "good".to_string(),
            }),
            cards: vec![],
            lanes: vec![],
            decisions: vec![],
            checks: vec![],
            sites: vec![],
        };
        let segs = explicit.normalized_segments();
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].reveals, vec!["left_col", "left_0"]);
        assert_eq!(segs[1].reveals, vec!["right_col", "right_0"]);
        assert_eq!(
            explicit.target_ids(),
            vec!["left_col", "left_0", "right_col", "right_0"]
        );

        let legacy = InfographicScene {
            narration: "{a}First card explains routing. {b}Second card covers sync.".to_string(),
            segments: vec![],
            ..explicit
        };
        let legacy_segs = legacy.normalized_segments();
        assert_eq!(legacy_segs.len(), 2);
        assert_eq!(legacy_segs[0].text, "First card explains routing.");
        assert_eq!(legacy_segs[0].reveals, vec!["a"]);
        assert_eq!(legacy_segs[1].text, "Second card covers sync.");
        assert_eq!(legacy_segs[1].reveals, vec!["b"]);
    }

    #[test]
    fn normalizes_spoken_text_and_splits_long_chunks() {
        let spoken = normalize_spoken_text(
            "Update `TicketStatusPill.svelte` from 8x8 -> 16×16 in dark/light mode for {plan_explainer}.",
        );
        assert!(spoken.contains("Ticket Status Pill svelte"));
        assert!(spoken.contains("8 by 8 to 16 by 16"));
        assert!(spoken.contains("dark and light"));
        assert!(!spoken.contains('{'));
        assert!(!spoken.contains('}'));
        assert!(!spoken.contains('`'));

        let long = "This sentence explains how each beat stays short and crisp. ".repeat(12);
        let chunks = split_for_tts_chunks(&long, MAX_TTS_CHUNK_CHARS);
        assert!(chunks.len() >= 3);
        assert!(chunks.iter().all(|c| c.chars().count() <= MAX_TTS_CHUNK_CHARS));
    }

    #[test]
    fn site_showcase_deserializes_targets_and_sanitizes() {
        let raw = r#"{
            "title": "Design Portfolio Research",
            "scenes": [
                {
                    "id": "sites",
                    "layout": "site_showcase",
                    "headline": "Reference portfolios",
                    "narration": "Check out Rauno and Emil.",
                    "sites": [
                        {
                            "title": "  Rauno Freiberg  ",
                            "subtitle": "  Staff Design Engineer  ",
                            "url": "  https://rauno.me  ",
                            "highlight": "  Tactile sound and motion  ",
                            "tags": ["  motion  ", "", "minimal", "sound", "extra"],
                            "cue": "  rauno  "
                        },
                        {
                            "title": "Emil Kowalski",
                            "url": "https://emilkowal.ski",
                            "tags": ["animations"],
                            "cue": "   "
                        }
                    ]
                }
            ]
        }"#;
        let mut sb: Storyboard = serde_json::from_str(raw).unwrap();
        assert_eq!(sb.scenes[0].layout, SceneLayout::SiteShowcase);
        sb.sanitize();
        assert!(sb.validate().is_ok());
        assert_eq!(sb.scenes[0].target_ids(), vec!["rauno", "site_1"]);
        let s0 = &sb.scenes[0].sites[0];
        assert_eq!(s0.title, "Rauno Freiberg");
        assert_eq!(s0.subtitle, "Staff Design Engineer");
        assert_eq!(s0.url, "https://rauno.me");
        assert_eq!(s0.highlight, "Tactile sound and motion");
        assert_eq!(s0.tags, vec!["motion", "minimal", "sound"]);
        assert_eq!(s0.cue.as_deref(), Some("rauno"));
        assert_eq!(sb.scenes[0].sites[1].cue, None);
    }
}
