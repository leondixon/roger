use roger_protocol::{LoopMode, OrchLoopConfig, Project, NO_REPO_PROJECT_ID};

const NO_REPO_LINE: &str = "[Repo-less research: omit project_id]\n";

/// The project selected in the launcher.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LauncherProject<'a> {
    Unset,
    NoRepo,
    Project(&'a Project),
}

/// Tells Roger which project the launcher had selected.
pub fn with_target_project(text: &str, project: LauncherProject) -> String {
    let project = match project {
        LauncherProject::Unset => return text.to_owned(),
        LauncherProject::Project(project) if project.id != NO_REPO_PROJECT_ID => project,
        LauncherProject::NoRepo | LauncherProject::Project(_) => {
            let trimmed = text.trim();
            return if trimmed.is_empty() {
                text.to_owned()
            } else {
                format!("{NO_REPO_LINE}{trimmed}")
            };
        }
    };
    let line = format!(
        "[Target project: {} (project_id: {})]",
        project.name, project.id
    );
    if text.is_empty() {
        line
    } else {
        format!("{line}\n\n{text}")
    }
}

fn target_project_len(prompt: &str) -> Option<usize> {
    const ID_LABEL: &str = "(project_id: ";
    let line = prompt.lines().next()?;
    if !line.starts_with("[Target project: ") {
        return None;
    }
    // why: a project's name may itself hold brackets, so the id nearest the end of the line wins.
    line.rmatch_indices(ID_LABEL).find_map(|(at, _)| {
        let id_start = at + ID_LABEL.len();
        let id_end = id_start + line[id_start..].find(')')?;
        line[id_end..].starts_with(")]").then_some(id_end + 2)
    })
}

/// The text as it was typed, for putting a prompt that could not be sent back in the launcher.
pub fn without_target_project(prompt: &str) -> &str {
    let rest = match target_project_len(prompt) {
        Some(len) => {
            let rest = &prompt[len..];
            rest.strip_prefix("\n\n").unwrap_or(rest)
        }
        None => prompt,
    };
    rest.strip_prefix(NO_REPO_LINE).unwrap_or(rest)
}

pub fn with_loop_config(content: &str, config: Option<&OrchLoopConfig>) -> String {
    match config.filter(|config| config.mode != LoopMode::Off) {
        Some(config) => {
            let json = serde_json::to_string(config).expect("a loop config has only plain fields");
            format!("[Loop config: {json}]\n{content}")
        }
        None => content.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn project(id: &str) -> Project {
        serde_json::from_value(json!({ "id": id, "name": "Demo [app] (v2)" })).unwrap()
    }

    #[test]
    fn the_project_line_is_added_and_can_be_taken_off_again() {
        let project = project("proj-1");
        let typed = "Fix the login\n\nand the logout";
        let prompt = with_target_project(typed, LauncherProject::Project(&project));
        assert_eq!(
            prompt,
            "[Target project: Demo [app] (v2) (project_id: proj-1)]\n\nFix the login\n\nand the logout"
        );
        assert_eq!(without_target_project(&prompt), typed);
        let empty = with_target_project("", LauncherProject::Project(&project));
        assert_eq!(without_target_project(&empty), "");
    }

    #[test]
    fn text_without_a_project_is_left_alone() {
        assert_eq!(
            with_target_project("Hello", LauncherProject::Unset),
            "Hello"
        );
        for text in ["[Target] do this", "[Target project: x]", "", "é"] {
            assert_eq!(without_target_project(text), text);
        }
    }

    #[test]
    fn repo_less_research_says_so() {
        let expected = "[Repo-less research: omit project_id]\nCompare auth options";
        let typed = "  Compare auth options  ";
        let prompt = with_target_project(typed, LauncherProject::NoRepo);
        assert_eq!(prompt, expected);
        assert_eq!(without_target_project(&prompt), "Compare auth options");
        let sentinel = project(NO_REPO_PROJECT_ID);
        assert_eq!(
            with_target_project(typed, LauncherProject::Project(&sentinel)),
            expected
        );
        assert_eq!(with_target_project("   ", LauncherProject::NoRepo), "   ");
        assert_eq!(with_target_project("", LauncherProject::NoRepo), "");
    }

    #[test]
    fn a_loop_config_is_added_unless_it_is_off() {
        let config = |mode: &str| -> OrchLoopConfig {
            serde_json::from_value(json!({ "mode": mode, "max_iterations": 5 })).unwrap()
        };
        assert_eq!(with_loop_config("Go", None), "Go");
        assert_eq!(with_loop_config("Go", Some(&config("off"))), "Go");
        let prompt = with_loop_config("Go", Some(&config("shell_check")));
        let (line, rest) = prompt.split_once('\n').unwrap();
        assert!(line.starts_with("[Loop config: {\"mode\":"), "{line}");
        assert!(line.contains("\"max_iterations\":5") && line.ends_with("}]"));
        assert_eq!(rest, "Go");
    }
}
