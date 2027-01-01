use std::process::Output;
#[cfg(feature = "desktop")]
use std::time::Duration;
#[cfg(feature = "desktop")]
use tokio::process::Command;

#[cfg(feature = "desktop")]
const REPO_LOOKUP_TIMEOUT: Duration = Duration::from_secs(20);

pub fn gh_binary() -> String {
    std::env::var("ROGER_GH_BIN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "gh".to_string())
}

pub fn stderr_or_stdout(output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !stderr.is_empty() {
        return stderr;
    }
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

pub fn looks_signed_out(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("not logged in")
        || lower.contains("not logged into")
        || lower.contains("gh auth login")
        || lower.contains("bad credentials")
        || lower.contains("requires authentication")
        || lower.contains("http 401")
}

#[cfg(feature = "desktop")]
#[derive(serde::Deserialize)]
struct RepoView {
    private: bool,
}

#[cfg(feature = "desktop")]
pub(crate) async fn repo_is_private(repo: &str) -> Result<bool, String> {
    let mut command = Command::new(gh_binary());
    command
        .args(["api", &format!("repos/{repo}")])
        .kill_on_drop(true);
    let output = match tokio::time::timeout(REPO_LOOKUP_TIMEOUT, command.output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!(
                "GitHub CLI (gh) is not installed, so Roger can't check {repo}."
            ));
        }
        Ok(Err(e)) => return Err(format!("Roger couldn't run gh to check {repo}: {e}")),
        Err(_) => return Err(format!("GitHub took too long to answer about {repo}.")),
    };
    if !output.status.success() {
        let msg = stderr_or_stdout(&output);
        if looks_signed_out(&msg) {
            return Err(format!(
                "GitHub CLI (gh) is signed out, so Roger can't check {repo}. Run `gh auth login`, then try again."
            ));
        }
        if msg.contains("HTTP 404") || msg.contains("HTTP 403") {
            return Err(format!(
                "Roger can't find {repo} on GitHub, or your GitHub account has no access to it."
            ));
        }
        return Err(format!("Roger couldn't check {repo} on GitHub: {msg}"));
    }
    serde_json::from_slice::<RepoView>(&output.stdout)
        .map(|view| view.private)
        .map_err(|e| format!("Roger couldn't read GitHub's answer about {repo}: {e}"))
}
