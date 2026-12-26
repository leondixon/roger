use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ArtifactStageAction {
    GenerateExplainer(String),
    RetryPlanExplainer(String),
}
