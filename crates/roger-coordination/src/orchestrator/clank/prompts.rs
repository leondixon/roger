use super::ClankSlice;
use crate::orchestrator::types::OrchTask;

pub fn lead_contract() -> &'static str {
    ""
}

pub fn dispatcher_rule() -> &'static str {
    ""
}

pub fn slice_brief(_slice: &ClankSlice, _retry_note: Option<&str>) -> String {
    String::new()
}

pub fn lead_resume_prompt(_lead: &OrchTask, _slices: &[ClankSlice]) -> String {
    String::new()
}
