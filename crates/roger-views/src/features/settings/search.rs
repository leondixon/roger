use roger_core::SettingsSection;
use roger_state::AppState;

pub(super) struct Entry {
    pub id: &'static str,
    pub section: SettingsSection,
    pub label: &'static str,
    pub description: &'static str,
    keywords: &'static str,
}

macro_rules! entry {
    ($id:literal, $section:ident, $label:expr, $description:literal, $keywords:literal) => {
        Entry {
            id: $id,
            section: SettingsSection::$section,
            label: $label,
            description: $description,
            keywords: $keywords,
        }
    };
}

pub(super) const SEND_LABEL: &str = if cfg!(target_os = "macos") {
    "Send with ⌘ + Enter"
} else {
    "Send with Ctrl + Enter"
};

const ENTRIES: &[Entry] = &[
    entry!("theme", General, "Theme", "Follow your system appearance, or pin light or dark.", "appearance dark light mode colour color scheme system"),
    entry!("accent", General, "Accent color", "Used for primary buttons, focus rings, and selection.", "appearance colour indigo blue graphite amber highlight"),
    entry!("orchestrator-canvas", General, "Orchestrator canvas", "Show your repos as planets in 2.5D, full or light.", "orchestrator canvas orbit 2.5d light quiet calm planets solar system ambient map visualization"),
    entry!("auto-resume-threads", General, "Resume threads after a restart", "Threads that were working when Roger closed or restarted carry on by themselves.", "orchestrator automatic continue crash quit reopen paused interrupted backend"),
    entry!("auto-plan-explainer-video", General, "Auto-generate plan explainer videos", "Automatically render a short narrated infographic video in the background whenever an initial Plan Card is returned.", "explainer video plan infographic helium narration"),
    entry!("setup-updates", General, "Setup & updates", "Check the tools Roger needs on this computer, and look for a new version of Roger.", "install prerequisites dependencies git node claude antigravity gh version upgrade release"),
    entry!("send-shortcut", General, SEND_LABEL, "When on, Enter adds a new line and the shortcut sends.", "composer keyboard enter return submit message cmd ctrl newline"),
    entry!("auto-fix-errors", General, "Automatically fix errors", "Start a fix thread when Roger hits an error. Nothing merges without you.", "dev mode developer errors crash bugs self healing autofix fix threads"),
    entry!("quick-entry", General, "Quick-entry window", "A floating prompt you can summon from any app with a global shortcut.", "global shortcut hotkey floating spotlight popup open now keyboard"),
    entry!("shortcuts-custom", Shortcuts, "Custom shortcuts", "Trigger app actions from the keyboard.", "keyboard shortcuts hotkeys keybindings actions rebind"),
    entry!("shortcuts-builtin", Shortcuts, "Built-in shortcuts", "Shortcuts that come with Roger.", "keyboard shortcuts built-in default cmd+n cmd+k launcher search threads linear settings"),
    entry!("saved-approvals", Approvals, "Saved approvals", "“Always allow” rules, kept per workspace. Revoke one to be asked again.", "permissions always allow revoke rules trust tools workspace project"),
    entry!("session-approvals", Approvals, "This session", "“Allow for this session” rules. They clear when Roger restarts.", "permissions session allow revoke rules temporary"),
    entry!("agents-list", Agents, "Coding agents", "Enable, disable, or remove agents. Built-in agents can only be disabled.", "acp cli enable disable delete remove agents.json"),
    entry!("agents-add", Agents, "Add custom ACP agent", "Register any ACP-compatible agent by command and arguments.", "new create acp agent command arguments transport default model"),
    entry!("mcp-sign-in", McpServers, "Sign in to MCP servers", "For MCP servers declared in the chosen workspace or in Claude’s own config: find the ones that need a sign-in, and sign in from your browser. Agents pick it up on their next message.", "mcp sign in login oauth authenticate auth reconnect needs authentication linear vercel"),
    entry!("mcp-list", McpServers, "Configured MCP servers", "Enabled servers are passed to Roger and every thread.", "mcp model context protocol tools servers stdio http sse enable disable toggle"),
    entry!("mcp-add", McpServers, "Add MCP server", "Add a stdio, HTTP, or SSE server—or paste a standard mcpServers JSON block.", "mcp add create import json command url headers env stdio http sse card"),
    entry!("mcp-discover", McpServers, "Import from local configs", "Bring in MCP servers already set up in Claude Code, Claude Desktop, Claude plugins, Antigravity, and Antigravity plugins.", "mcp discover import claude desktop plugin antigravity local config scan"),
    entry!("mcp-trust", McpServers, "Trusted folders", "Folders whose own MCP servers (.mcp.json, .agents/plugins) agents may run. Forget one to be asked again next time you open it.", "mcp trust trusted folder workspace project repo mcp.json agents plugins security forget"),
    entry!("provider-antigravity", Providers, "Antigravity", "CLI path, default model, effort, and permission mode for agy.", "agy gemini acp cli path default model effort reasoning permission mode turbo quota usage install"),
    entry!("provider-claude", Providers, "Claude Code", "CLI path, default model, effort, and permission mode for claude.", "claude cli path default model effort reasoning permission mode bypass sonnet opus install login"),
    entry!("provider-orchestration", Providers, "Orchestration", "Model routing tiers and learned routing refinements for Roger dispatcher, complex specs/plans, fast queries/scouting, and chat writing.", "orchestrator orchestration build builder opus sonnet dispatcher roger model routing classification tier helium neon sub-agent fast flag wrong model feedback refinements rules auto switch auto-switch fallback credit credits limit quota runs out overage backup preset presets hybrid chat slack writing messages gemini"),
    entry!("provider-compute", Providers, "Compute Caps & Ticket Manager", "Hardware ceilings, auto-pause, queue throttling, performance strip style, and Linear ticket auto-pilot controls.", "compute caps cpu gpu ram memory builds tests heavy commands sleep idle agents concurrent threads queue pause auto-pause auto pause throttle performance strip compact chips ticket manager autopilot auto-pilot linear started in progress wave"),
    entry!("workers-hub", Workers, "Hub", "Keeps this Mac's threads in step with a Roger that is always on. Each thread still runs on the Mac it was started on.", "machines hub sync remote tailscale address token connect disconnect status follow main phone app"),
    entry!("workers-routing", Workers, "Node routing", "How Auto spreads new threads across this Mac and paired workers.", "machines routing balanced load distribution workers overflow prefer auto threads nodes instructions rules prompt gpu machine linux preference suggest defaults fallback"),
    entry!("workers-list", Workers, "Machines", "This Mac, the hub, and paired workers. Expand any machine to manage it.", "machines workers hub client remote tailscale distributed nodes mac mini slots sync config mcp drain resume test remove"),
    entry!("workers-pair", Workers, "Pair a worker node", "Connect another Mac running roger-backend over Tailscale using its pairing token.", "machines workers pair add connect tailscale url token pairing remote node auto sync"),
    entry!("workers-install", Workers, "Quick install on macOS (Tailscale)", "Install roger-backend on a remote Apple Silicon Mac with one command and initialize it as a worker.", "machines workers install curl script macos apple silicon arm64 tailscale init"),
    entry!("linear-key", Integrations, "Linear API key", "Lets agents search, comment on, and update issues (approval gated).", "linear api key token credentials secret"),
    entry!("slack-token", Integrations, "Slack user token", "Lets agents read your channels and DMs, and post as you (approval gated).", "slack user bot token xoxp xoxb credentials secret"),
    entry!("vault-token", Integrations, "Bitwarden access token", "Machine account access token for Bitwarden Secrets Manager (bws). Stored locally and never exposed to agents.", "bitwarden vault bws access token secret credentials"),
    entry!("vault-project", Integrations, "Default Bitwarden project ID", "Default Bitwarden Secrets Manager project UUID used when storing new secrets.", "bitwarden vault bws project id uuid default"),
    entry!("integration-status", Integrations, "Integration status", "Whether Linear, Slack, and the browser tool are ready to use.", "linear slack browser playwright configured connected screenshot"),
];

pub(super) fn entry(id: &str) -> &'static Entry {
    ENTRIES
        .iter()
        .find(|entry| entry.id == id)
        .unwrap_or(&ENTRIES[0])
}

pub(super) fn description(section: SettingsSection) -> &'static str {
    match section {
        SettingsSection::General => "Appearance, input, and how threads recover.",
        SettingsSection::Shortcuts => "Give app actions your own keyboard shortcuts.",
        SettingsSection::Approvals => {
            "Rules that let agents run trusted tools without asking each time."
        }
        SettingsSection::Agents => "ACP and CLI coding agents configured in agents.json.",
        SettingsSection::McpServers => {
            "Configure MCP servers once and pass them to Claude, Antigravity, and custom ACP agents."
        }
        SettingsSection::Providers => {
            "Models are discovered from your local Antigravity and Claude CLIs."
        }
        SettingsSection::Workers => "This Mac, the hub, and paired workers.",
        SettingsSection::Integrations => {
            "External tools available to agents via the Roger CLI and approval gate."
        }
    }
}

fn listed_names(state: &AppState, id: &str) -> String {
    let names: Vec<&str> = match id {
        "agents-list" => state
            .agents
            .iter()
            .flat_map(|a| [a.id.as_str(), a.name.as_str()])
            .collect(),
        "mcp-list" => state
            .mcp_servers
            .iter()
            .flat_map(|s| [s.id.as_str(), s.name.as_str(), s.transport.as_str()])
            .collect(),
        _ => Vec::new(),
    };
    names.join(" ")
}

#[derive(Default)]
pub(crate) struct Search {
    pub terms: Vec<String>,
    pub(super) matched: Vec<&'static Entry>,
    section: SettingsSection,
}

impl Search {
    pub fn new(state: &AppState) -> Self {
        let terms: Vec<String> = state
            .settings_search_text
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        let found = |entry: &&Entry| {
            // why: its row only renders in dev mode, so it must not count as a match elsewhere.
            if entry.id == "auto-fix-errors" && !state.dev_backend_status.enabled {
                return false;
            }
            let haystack = format!(
                "{} {} {} {} {}",
                entry.label,
                entry.description,
                entry.keywords,
                listed_names(state, entry.id),
                entry.section.label()
            )
            .to_lowercase();
            terms.iter().all(|term| haystack.contains(term.as_str()))
        };
        let matched = if terms.is_empty() {
            Vec::new()
        } else {
            ENTRIES.iter().filter(found).collect()
        };
        Self {
            terms,
            matched,
            section: state.settings_section,
        }
    }

    pub fn searching(&self) -> bool {
        !self.terms.is_empty()
    }

    pub fn shows(&self, id: &str) -> bool {
        if self.searching() {
            self.matched.iter().any(|entry| entry.id == id)
        } else {
            entry(id).section == self.section
        }
    }

    pub fn count(&self, section: SettingsSection) -> usize {
        self.matched
            .iter()
            .filter(|entry| entry.section == section)
            .count()
    }

    pub fn parts<'t>(&self, text: &'t str) -> Vec<(&'t str, bool)> {
        let lower = text.to_lowercase();
        // why: offsets in the lowered text only fit the original when lowering kept lengths.
        if self.terms.is_empty() || lower.len() != text.len() {
            return vec![(text, false)];
        }
        let mut hit = vec![false; text.len()];
        for term in &self.terms {
            for (at, found) in lower.match_indices(term.as_str()) {
                hit[at..at + found.len()].fill(true);
            }
        }
        let mut parts = Vec::new();
        let mut start = 0;
        for at in 1..=text.len() {
            let turns = at == text.len() || hit[at] != hit[start];
            if turns && text.is_char_boundary(at) {
                parts.push((&text[start..at], hit[start]));
                start = at;
            }
        }
        parts
    }
}
