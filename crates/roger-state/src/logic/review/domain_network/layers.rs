use super::model::DomainView;
use crate::logic::review::text::compare_labels;
use roger_protocol::RepoDomainEdge;
use std::cmp::{Ordering, Reverse};
use std::collections::HashMap;

pub fn layer_label(layer: &str) -> Option<&'static str> {
    Some(match layer {
        "ui" => "Interface",
        "api" => "API & Integrations",
        "core" => "Core",
        "data" => "Data & State",
        "infra" => "Infra & Shell",
        "tools" => "Tests & Tooling",
        "docs" => "Docs",
        _ => return None,
    })
}

pub(super) fn layer_rank(layer: &str) -> usize {
    ["ui", "api", "core", "data", "infra", "tools", "docs"]
        .iter()
        .position(|known| *known == layer)
        .unwrap_or(3)
}

pub(super) fn short_layer_label(layer: &str) -> String {
    match layer {
        "ui" => "Interface",
        "api" => "API",
        "core" => "Core",
        "data" => "Data",
        "infra" => "Infra",
        "tools" => "Tooling",
        "docs" => "Docs",
        other => return other.to_uppercase(),
    }
    .to_string()
}

/// Orders domains by layer, then how connected and large they are. Ignores activity, so layouts stay
/// put while agents work.
pub(super) struct StructuralOrder<'a> {
    degrees: HashMap<&'a str, usize>,
}

impl<'a> StructuralOrder<'a> {
    pub fn new(edges: &'a [RepoDomainEdge]) -> Self {
        let mut degrees: HashMap<&'a str, usize> = HashMap::new();
        for edge in edges {
            *degrees.entry(&edge.from).or_default() += 1;
            *degrees.entry(&edge.to).or_default() += 1;
        }
        Self { degrees }
    }

    pub fn degree(&self, view: &DomainView) -> usize {
        self.degrees
            .get(view.node.id.as_str())
            .copied()
            .unwrap_or(0)
    }

    pub fn compare(&self, a: &DomainView, b: &DomainView) -> Ordering {
        let rank = |view: &DomainView| {
            (
                layer_rank(&view.node.layer),
                Reverse(self.degree(view)),
                Reverse(view.node.file_count),
            )
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| compare_labels(&a.node.id, &b.node.id))
    }
}
