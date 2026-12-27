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
        "design" | "mockup" if has_content || has_path => Some(artifact_still_path(&artifact.id)),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn art(id: &str, kind: &str, path: Option<&str>, content: Option<&str>) -> OrchArtifact {
        OrchArtifact {
            id: id.to_string(),
            kind: kind.to_string(),
            title: format!("Title {id}"),
            path: path.map(str::to_string),
            content: content.map(str::to_string),
            ..OrchArtifact::default()
        }
    }

    #[test]
    fn resolves_media_and_still_paths_and_ignores_non_visual_kinds() {
        let inline_img = art("a1", "image", None, Some("data:image/png;base64,abc"));
        assert_eq!(
            artifact_thumbnail_source(&inline_img).as_deref(),
            Some("data:image/png;base64,abc")
        );

        let file_img = art("a2", "image", Some("shot.png"), None);
        assert_eq!(
            artifact_thumbnail_source(&file_img).as_deref(),
            Some("/api/orchestrator/artifacts/a2/media")
        );

        let empty_img = art("a3", "image", None, None);
        assert_eq!(artifact_thumbnail_source(&empty_img), None);

        let design = art("a4", "design", None, Some("<html></html>"));
        assert_eq!(
            artifact_thumbnail_source(&design).as_deref(),
            Some("/api/orchestrator/artifacts/a4/still")
        );

        let mockup = art("a5", "mockup", Some("mock.html"), None);
        assert_eq!(
            artifact_thumbnail_source(&mockup).as_deref(),
            Some("/api/orchestrator/artifacts/a5/still")
        );

        let doc = art("a6", "doc", None, Some("# Notes"));
        assert_eq!(artifact_thumbnail_source(&doc), None);

        let script = art("a7", "script", None, Some("echo hi"));
        assert_eq!(artifact_thumbnail_source(&script), None);
    }

    #[test]
    fn visual_card_thumbnails_caps_at_limit() {
        let a1 = art("a1", "image", Some("1.png"), None);
        let a2 = art("a2", "doc", None, Some("# Doc"));
        let a3 = art("a3", "design", None, Some("<div>hi</div>"));
        let a4 = art("a4", "image", Some("2.png"), None);
        let a5 = art("a5", "mockup", None, Some("<div>2</div>"));
        let list = [&a1, &a2, &a3, &a4, &a5];
        let picked = visual_card_thumbnails(&list, 3);
        let ids: Vec<&str> = picked.iter().map(|(a, _)| a.id.as_str()).collect();
        assert_eq!(ids, vec!["a1", "a3", "a4"]);
    }
}
