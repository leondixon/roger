use crate::models::AppSettings;
use crate::runtime::acp_transport::strip_integration_credentials;
use crate::runtime::providers;
use serde_json::json;
use std::env;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::mpsc;

#[cfg_attr(test, allow(dead_code))]
const ACTIVITY_SUMMARY_TIMEOUT_SECS: u64 = 20;

fn env_non_empty(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[cfg_attr(test, allow(dead_code))]
pub(crate) async fn run_helium_quick_prompt(
    workspace: &Path,
    system_prompt: &str,
    user_prompt: &str,
    settings: &AppSettings,
    timeout_secs: u64,
) -> Result<String, String> {
    let model =
        env_non_empty("ROGER_ACTIVITY_SUMMARY_MODEL").unwrap_or_else(|| "helium-low".to_string());
    run_antigravity_oneshot(
        workspace,
        system_prompt,
        user_prompt,
        &model,
        settings,
        timeout_secs,
    )
    .await
}

#[cfg_attr(test, allow(dead_code))]
pub(crate) async fn run_antigravity_oneshot(
    workspace: &Path,
    system_prompt: &str,
    user_prompt: &str,
    model: &str,
    settings: &AppSettings,
    timeout_secs: u64,
) -> Result<String, String> {
    if providers::resolve_antigravity_cli(settings).is_none() {
        return Err("Antigravity CLI not found".to_string());
    }
    let (tx, mut rx) = mpsc::channel::<Result<String, String>>(32);
    let working_dir = workspace.to_string_lossy().to_string();
    let sys = system_prompt.to_string();
    let prompt = user_prompt.to_string();
    let model_for_spawn = model.to_string();
    let mut settings_clone = settings.clone();
    settings_clone.execution_mode = "Off".to_string();
    settings_clone.antigravity_permission_mode = "default".to_string();
    settings_clone.antigravity_minimal_customizations = true;

    let mut driver = tokio::spawn(async move {
        providers::stream_antigravity_acp_with_session(
            &sys,
            &prompt,
            Some(&model_for_spawn),
            Some(&working_dir),
            &[],
            &settings_clone,
            None,
            &tx,
        )
        .await
    });

    let timed = tokio::time::timeout(Duration::from_secs(timeout_secs.max(1)), async {
        let mut out = String::new();
        while let Some(item) = rx.recv().await {
            match item {
                Ok(chunk) => out.push_str(&chunk),
                Err(e) => return Err(e),
            }
        }
        match (&mut driver).await {
            Ok(Ok(())) => Ok(out),
            Ok(Err(e)) => {
                if out.trim().is_empty() {
                    Err(e)
                } else {
                    Ok(out)
                }
            }
            Err(e) => Err(format!("Antigravity prompt join error: {e}")),
        }
    })
    .await;

    let collected = match timed {
        Ok(res) => res?,
        Err(_) => {
            driver.abort();
            return Err(format!("Antigravity prompt timed out after {timeout_secs}s"));
        }
    };

    let trimmed = collected.trim().to_string();
    if trimmed.is_empty() {
        Err("Antigravity returned empty response".to_string())
    } else {
        Ok(trimmed)
    }
}

#[cfg_attr(test, allow(dead_code))]
async fn run_helium_oneshot(
    workspace: &Path,
    system_prompt: &str,
    user_prompt: &str,
    settings: &AppSettings,
) -> Result<(String, String), String> {
    if providers::resolve_antigravity_cli(settings).is_none() {
        return Err("Antigravity CLI not found".to_string());
    }
    let desired_model =
        env_non_empty("ROGER_ACTIVITY_SUMMARY_MODEL").unwrap_or_else(|| "helium-low".to_string());
    let (tx, mut rx) = mpsc::channel::<Result<String, String>>(64);
    let working_dir = workspace.to_string_lossy().to_string();
    let sys = system_prompt.to_string();
    let prompt = user_prompt.to_string();
    let model_for_spawn = desired_model.clone();
    let mut settings_clone = settings.clone();
    settings_clone.execution_mode = "Off".to_string();
    settings_clone.antigravity_permission_mode = "default".to_string();
    settings_clone.antigravity_minimal_customizations = true;

    let mut driver = tokio::spawn(async move {
        providers::stream_antigravity_acp_with_session(
            &sys,
            &prompt,
            Some(&model_for_spawn),
            Some(&working_dir),
            &[],
            &settings_clone,
            None,
            &tx,
        )
        .await
    });

    let timed = tokio::time::timeout(Duration::from_secs(ACTIVITY_SUMMARY_TIMEOUT_SECS), async {
        let mut out = String::new();
        while let Some(item) = rx.recv().await {
            match item {
                Ok(chunk) => out.push_str(&chunk),
                Err(e) => return Err(e),
            }
        }
        match (&mut driver).await {
            Ok(Ok(())) => Ok(out),
            Ok(Err(e)) => {
                if out.trim().is_empty() {
                    Err(e)
                } else {
                    Ok(out)
                }
            }
            Err(e) => Err(format!("Helium summarizer task join error: {e}")),
        }
    })
    .await;

    let collected = match timed {
        Ok(res) => res?,
        Err(_) => {
            driver.abort();
            return Err(format!(
                "Helium activity summary timed out after {ACTIVITY_SUMMARY_TIMEOUT_SECS}s"
            ));
        }
    };

    let trimmed = collected.trim().to_string();
    if trimmed.is_empty() {
        Err("Helium returned empty activity summary".to_string())
    } else {
        Ok((trimmed, "Gemini 4 Helium".to_string()))
    }
}

#[cfg_attr(test, allow(dead_code))]
async fn call_gemini_flash_api(
    api_key: &str,
    system_prompt: &str,
    prompt: &str,
) -> Option<(String, String)> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(ACTIVITY_SUMMARY_TIMEOUT_SECS))
        .build()
        .ok()?;
    let model = env_non_empty("ROGER_ACTIVITY_GEMINI_MODEL")
        .unwrap_or_else(|| "gemini-2.5-flash".to_string());
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent"
    );
    let body = json!({
        "systemInstruction": { "parts": [{ "text": system_prompt }] },
        "contents": [{ "role": "user", "parts": [{ "text": prompt }] }],
        "generationConfig": {
            "temperature": 0.2,
            "maxOutputTokens": 600,
            "responseMimeType": "application/json"
        }
    });
    let resp = http
        .post(&url)
        .header("x-goog-api-key", api_key)
        .json(&body)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let val: serde_json::Value = resp.json().await.ok()?;
    let text = val
        .pointer("/candidates/0/content/parts/0/text")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    Some((text, model))
}

#[cfg_attr(test, allow(dead_code))]
pub(crate) async fn run_claude_oneshot(
    bin: &Path,
    workspace: &Path,
    system_prompt: &str,
    prompt: &str,
    extra_args: &[String],
    timeout: Duration,
) -> Result<String, String> {
    let mut cmd = Command::new(bin);
    strip_integration_credentials(cmd.as_std_mut());
    cmd.env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN");
    cmd.args([
        "-p",
        "--output-format",
        "text",
        "--no-session-persistence",
        "--tools",
        "",
        "--max-turns",
        "1",
        "--system-prompt",
        system_prompt,
    ])
    .args(extra_args)
    .current_dir(workspace)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn claude CLI: {e}"))?;
    let stdin_opt = child.stdin.take();
    let prompt_bytes = prompt.as_bytes().to_vec();

    let output = tokio::time::timeout(timeout, async move {
        let write_fut = async {
            if let Some(mut stdin) = stdin_opt {
                let res = stdin.write_all(&prompt_bytes).await;
                let _ = stdin.shutdown().await;
                res.map_err(|e| format!("Failed to write prompt to claude stdin: {e}"))
            } else {
                Ok(())
            }
        };
        let wait_fut = async {
            child
                .wait_with_output()
                .await
                .map_err(|e| format!("Claude CLI wait failed: {e}"))
        };
        let (write_res, wait_res) = tokio::join!(write_fut, wait_fut);
        match wait_res {
            Ok(out) => {
                if let Err(e) = write_res {
                    if out.status.success() {
                        Ok(out)
                    } else {
                        Err(e)
                    }
                } else {
                    Ok(out)
                }
            }
            Err(e) => Err(e),
        }
    })
    .await
    .map_err(|_| format!("Claude CLI timed out after {}s", timeout.as_secs()))??;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("Claude CLI exited with {}", output.status)
        } else {
            stderr
        });
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        Err("Claude CLI returned empty response".to_string())
    } else {
        Ok(text)
    }
}

#[cfg_attr(test, allow(dead_code))]
pub(crate) async fn run_fast_summarizer(
    workspace: &Path,
    system_prompt: &str,
    user_prompt: &str,
    settings: &AppSettings,
) -> Option<(String, &'static str, String)> {
    // 1. Primary: Helium via local Antigravity CLI (`agy acp`)
    if providers::resolve_antigravity_cli(settings).is_some() {
        match run_helium_oneshot(workspace, system_prompt, user_prompt, settings).await {
            Ok((raw, model_label)) => return Some((raw, "helium", model_label)),
            Err(err) => {
                eprintln!("[activity_summary] Helium summary failed ({err}); checking fallbacks");
            }
        }
    }

    // 2. Fallback: Direct Gemini Flash API key if configured
    if let Some(key) = env_non_empty("GEMINI_API_KEY") {
        if let Some((raw, model_label)) =
            call_gemini_flash_api(&key, system_prompt, user_prompt).await
        {
            return Some((raw, "gemini_flash", model_label));
        }
    }

    // 3. Fallback: Local Claude CLI with Haiku
    if let Some(bin) = providers::resolve_claude_cli(settings) {
        let haiku = ["--model".to_string(), "haiku".to_string()];
        if let Ok(raw) = run_claude_oneshot(
            &bin,
            workspace,
            system_prompt,
            user_prompt,
            &haiku,
            Duration::from_secs(ACTIVITY_SUMMARY_TIMEOUT_SECS),
        )
        .await
        {
            return Some((raw, "claude_haiku", "Claude Haiku".to_string()));
        }
    }

    None
}
