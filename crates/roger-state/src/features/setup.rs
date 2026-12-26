use crate::logic::integrations::engine_setup::{
    decide_setup_launch, engine_catalog, initial_selections, recommended_selections,
    remember_build_writer, saved_tier_choices, tier_settings_patch, BuildWriters, PerTier,
    SetupLaunchAction, SetupLaunchInput, TierId, TierSelection, TierSelections,
};
use crate::logic::integrations::model_presets::{
    builtin_model_presets, custom_model_presets, ResolvedPreset,
};
use crate::{AppState, BackendEffect};
use roger_core::{SetupAction, SetupStep};
use roger_protocol::{SettingsCommand, SetupEngine, SetupEngineState, SetupStatus, TierChoice};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const INSTALLING_POLL_MS: i64 = 2_000;
const OPEN_POLL_MS: i64 = 5_000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SetupState {
    pub status: Option<SetupStatus>,
    /// Setup closes once these choices are saved.
    pub(crate) finishing: bool,
    /// Whether to open setup, once the state of this Mac is known.
    deciding: bool,
    checked_first_run: bool,
    /// The models picked in setup and not saved yet.
    draft: Option<TierSelections>,
    writers: Option<BuildWriters>,
    pub save_failed: bool,
    pub show_other_tools: bool,
}

impl AppState {
    pub(crate) fn apply_setup(&mut self, action: SetupAction) -> Option<BackendEffect> {
        match action {
            SetupAction::Refresh => self.request(SettingsCommand::SetupStatus { refresh: true }),
            SetupAction::Finish(mut patch) => {
                if let (Some(done), Some(patch)) =
                    (self.onboarding_completion(), patch.as_object_mut())
                {
                    patch.insert("onboarding_completed_at".to_string(), done);
                }
                let effect = self.patch_settings(patch);
                self.features.setup.finishing = effect.is_some();
                if self.connection.is_demo() {
                    self.setup_open = false;
                }
                effect
            }
            SetupAction::ChooseModels => {
                self.features.setup.draft = self.setup_selections();
                self.features.setup.save_failed = false;
                self.setup_step = SetupStep::Models;
                None
            }
            SetupAction::UseRecommended => {
                self.use_recommended();
                None
            }
            SetupAction::ApplyPreset(id) => {
                self.apply_setup_preset(&id);
                None
            }
            SetupAction::Pick {
                tier,
                agent,
                model,
                writers,
            } => {
                self.pick_setup_model(&tier, TierChoice { agent, model }, writers);
                None
            }
            SetupAction::Save => self.save_setup(),
            SetupAction::ShowOtherTools(show) => {
                self.features.setup.show_other_tools = show;
                None
            }
        }
    }

    /// Starts a fresh draft each time setup opens.
    pub(crate) fn open_setup_draft(&mut self) {
        let setup = &mut self.features.setup;
        setup.draft = None;
        setup.writers = None;
        setup.save_failed = false;
        self.enqueue(SettingsCommand::SetupStatus { refresh: true });
        self.enqueue(SettingsCommand::Models { refresh: false });
    }

    pub(crate) fn setup_save_failed(&mut self) {
        let setup = &mut self.features.setup;
        setup.save_failed |= std::mem::take(&mut setup.finishing);
    }

    fn setup_engines(&self) -> &[SetupEngine] {
        let status = self.features.setup.status.as_ref();
        status.map_or(&[], |status| &status.engines)
    }

    /// The model for each tier as setup shows it, or `None` while no engine can run.
    pub fn setup_selections(&self) -> Option<TierSelections> {
        let saved = saved_tier_choices(self.settings.as_ref()?);
        initial_selections(&saved, self.setup_engines(), self.features.setup.draft.as_ref())
    }

    pub fn setup_writers(&self) -> BuildWriters {
        match &self.features.setup.writers {
            Some(writers) => writers.clone(),
            None => self
                .settings
                .as_ref()
                .map(|s| s.orchestration_build_writers.clone())
                .unwrap_or_default(),
        }
    }

    /// Built-in presets first, then saved ones. `current` fills the tiers an old preset left out.
    pub fn model_presets(&self, current: &TierSelections) -> Vec<ResolvedPreset> {
        let engines = self.features.setup.status.as_ref();
        let engines = engines.map(|status| status.engines.as_slice());
        let models = self.features.settings.models.as_ref();
        let mut presets = builtin_model_presets(engines, models);
        if let Some(settings) = &self.settings {
            presets.extend(custom_model_presets(
                &settings.model_presets,
                &current.get(TierId::Chat).choice,
                &current.get(TierId::Modeling3d).choice,
                models,
            ));
        }
        presets
    }

    fn remember_setup_writer(&mut self, build: &TierChoice) {
        let catalog = engine_catalog(self.setup_engines());
        let writers = remember_build_writer(build, &self.setup_writers(), Some(&catalog));
        self.features.setup.writers = Some(writers);
    }

    fn use_recommended(&mut self) {
        let Some(settings) = &self.settings else {
            return;
        };
        let saved = saved_tier_choices(settings);
        let Some(draft) = recommended_selections(&saved, self.setup_engines()) else {
            return;
        };
        self.remember_setup_writer(&draft.get(TierId::Build).choice.clone());
        self.features.setup.draft = Some(draft);
    }

    fn apply_setup_preset(&mut self, id: &str) {
        let Some(current) = self.setup_selections() else {
            return;
        };
        let presets = self.model_presets(&current);
        let Some(preset) = presets.into_iter().find(|p| p.id == id) else {
            return;
        };
        self.remember_setup_writer(&preset.choices.build);
        self.features.setup.draft = Some(PerTier::new(|tier| TierSelection {
            choice: tier.choice(&preset.choices).clone(),
            changed: false,
        }));
    }

    fn pick_setup_model(&mut self, tier: &str, choice: TierChoice, writers: Option<Value>) {
        let Some(current) = self.setup_selections() else {
            return;
        };
        if let Some(writers) = writers.and_then(|w| serde_json::from_value(w).ok()) {
            self.features.setup.writers = Some(writers);
        }
        self.features.setup.draft = Some(PerTier::new(|each| {
            let mut row = current.get(each).clone();
            if each.as_str() == tier {
                row.choice = choice.clone();
            }
            row
        }));
    }

    fn save_setup(&mut self) -> Option<BackendEffect> {
        let selections = self.setup_selections()?;
        let build = selections.get(TierId::Build).choice.clone();
        self.remember_setup_writer(&build);
        let mut patch = serde_json::Map::new();
        for (tier, row) in selections.iter() {
            patch.extend(tier_settings_patch(tier, &row.choice));
        }
        patch.insert(
            "orchestration_build_writers".to_string(),
            json!(self.setup_writers()),
        );
        self.features.setup.save_failed = false;
        self.apply_setup(SetupAction::Finish(Value::Object(patch)))
    }

    /// The completion time to save, unless setup was completed before.
    fn onboarding_completion(&self) -> Option<Value> {
        let settings = self.settings.as_ref()?;
        settings
            .onboarding_completed_at
            .is_empty()
            .then(|| json!(crate::clock::iso(self.now_ms)))
    }

    pub(crate) fn complete_onboarding(&mut self) -> Option<BackendEffect> {
        let done = self.onboarding_completion()?;
        if self.read_only {
            return None;
        }
        self.patch_settings(json!({ "onboarding_completed_at": done }))
    }

    /// Shows setup to someone new, right after the first load.
    pub(crate) fn check_first_run(&mut self) {
        let checked = std::mem::replace(&mut self.features.setup.checked_first_run, true);
        if checked || self.read_only || self.onboarding_completion().is_none() {
            return;
        }
        if self.prefs.setup_seen || self.has_history() {
            self.features.setup.deciding = true;
        } else {
            self.setup_open = true;
        }
        self.enqueue(SettingsCommand::SetupStatus { refresh: true });
    }

    fn has_history(&self) -> bool {
        !self.tasks.is_empty() || !self.history_tasks.is_empty() || !self.projects.is_empty()
    }

    pub(crate) fn receive_setup_status(&mut self, status: SetupStatus) {
        self.features.setup.status = Some(status);
        if !std::mem::take(&mut self.features.setup.deciding) {
            return;
        }
        let Some(settings) = &self.settings else {
            return;
        };
        let action = decide_setup_launch(&SetupLaunchInput {
            completed_at: &settings.onboarding_completed_at,
            seen_flag: self.prefs.setup_seen,
            has_history: self.has_history(),
            status: self.features.setup.status.as_ref(),
            saved: &saved_tier_choices(settings),
        });
        match action {
            SetupLaunchAction::None => {}
            SetupLaunchAction::Complete => {
                let effect = self.complete_onboarding();
                self.pending_effects.extend(effect);
            }
            SetupLaunchAction::Open => self.setup_open = true,
        }
    }

    pub(crate) fn poll_setup(&mut self) {
        let status = self.features.setup.status.as_ref();
        let installing = status.is_some_and(|status| {
            status.tools.iter().any(|tool| tool.installing)
                || status.engines.iter().any(|engine| engine.installing)
        });
        let all_ready = status.is_some_and(|status| {
            status
                .engines
                .iter()
                .all(|engine| engine.state == SetupEngineState::Ready)
                && status.tools.iter().any(|t| t.id == "git" && t.ready)
        });
        // why: signing in happens in Terminal, so an open window has to look for the result.
        let every_ms = match (installing, self.setup_open && !all_ready) {
            (true, _) => INSTALLING_POLL_MS,
            (false, true) => OPEN_POLL_MS,
            (false, false) => return,
        };
        if self.poll_due("setup", every_ms) {
            self.enqueue(SettingsCommand::SetupStatus { refresh: false });
        }
    }
}
