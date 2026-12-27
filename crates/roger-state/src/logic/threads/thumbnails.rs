use roger_protocol::{artifact_media_path, artifact_still_path, OrchArtifact};

pub fn artifact_thumbnail_source(artifact: &OrchArtifact) -> Option<String> {
    let has_content = artifact
        .content
        .as_deref()
        .is_some_and(|c| !c.trim().is_empty());
    let has_path = artifact
        .path
        .as_deref()
        .is_some_and(|p| !p.trim().is_empty());
    match artifact.kind.as_str() {
        "image" => {
            if let Some(inline) = artifact
                .content
                .as_deref()
                .map(str::trim)
                .filter(|c| c.starts_with("data:"))
            {
                Some(inline.to_string())
            } else if has_path {
                Some(artifact_media_path(&artifact.id))
            } else {
                None
            }
        }
        "design" | "mockup" if has_content || has_path => Some(format!(
            "{}?v={}",
            artifact_still_path(&artifact.id),
            artifact.version.max(1)
        )),
        _ => None,
    }
}

pub fn visual_card_thumbnails<'a>(
    artifacts: &[&'a OrchArtifact],
    max: usize,
) -> Vec<(&'a OrchArtifact, String)> {
    artifacts
        .iter()
        .copied()
        .filter_map(|artifact| {
            let source = artifact_thumbnail_source(artifact)?;
            Some((artifact, source))
        })
        .take(max)
        .collect()
}
