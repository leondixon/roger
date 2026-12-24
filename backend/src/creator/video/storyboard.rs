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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InfographicScene {
    pub id: String,
    pub layout: SceneLayout,
    #[serde(default)]
    pub kicker: String,
    pub headline: String,
    #[serde(default)]
    pub summary: String,
    pub narration: String,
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
            let parsed = parse_narration_cues(&scene.narration);
            if parsed.plain_text.is_empty() {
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
            if scene.id.trim().is_empty() {
                scene.id = format!("scene_{}", idx + 1);
            } else {
                scene.id = scene
                    .id
                    .chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                            c.to_ascii_lowercase()
                        } else {
                            '_'
                        }
                    })
                    .collect();
            }
            scene.kicker = scene.kicker.trim().to_string();
            scene.headline = scene.headline.trim().to_string();
            scene.summary = scene.summary.trim().to_string();
            scene.narration = scene.narration.trim().to_string();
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
                bullets: vec!["Fast".to_string()],
                nodes: vec![],
                edges: vec![],
                left: None,
                right: None,
                cards: vec![],
                lanes: vec![],
                decisions: vec![],
                checks: vec![],
            }],
        };
        sb.sanitize();
        assert!(sb.validate().is_ok());
        assert_eq!(sb.scenes[0].id, "scene_1");
        assert_eq!(sb.accent, "#6366f1");
    }
}
