pub const SANDBOX_MODEL: &str = "haiku";
pub const MISSING_ADAPTER_COMMAND: &str = "claude-agent-acp-not-installed";

pub fn sandbox_enabled() -> bool {
    std::env::var("ROGER_SANDBOX").as_deref() == Ok("1")
}

pub fn sandbox_model_override() -> Option<&'static str> {
    sandbox_enabled().then_some(SANDBOX_MODEL)
}
