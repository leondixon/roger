use std::io::Read;
use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() != Some("pre-push") {
        eprintln!("usage: roger-gate pre-push <remote> <url>");
        return ExitCode::from(2);
    }
    match check().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("\n[roger-gate] Push to main blocked: {reason}\n");
            eprintln!("Fix the cause and push again. In an emergency a person may use `git push --no-verify`. Agents must not.");
            ExitCode::FAILURE
        }
    }
}

async fn check() -> Result<(), String> {
    let mut refs = String::new();
    std::io::stdin()
        .read_to_string(&mut refs)
        .map_err(|e| format!("could not read what git is pushing: {e}"))?;
    let dir = std::env::current_dir().map_err(|e| format!("could not find this folder: {e}"))?;
    roger_workspace::push_gate::pre_push(&dir, &refs).await
}
