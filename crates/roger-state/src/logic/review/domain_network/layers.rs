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
