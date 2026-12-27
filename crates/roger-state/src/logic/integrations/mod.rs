pub mod build_team;
pub mod clipboard_paste;
pub mod colors;
pub mod composer_attachments;
pub mod crash_reports;
pub mod dates;
pub mod engine_setup;
pub mod error_reporter;
pub mod escape_stack;
pub mod file_target;
pub mod file_viewer;
pub mod hold_request;
pub mod legacy_names;
pub mod linear_issue_links;
pub mod linear_mentions;
pub mod linear_pane;
pub mod linear_relations;
pub mod mcp_setup;
pub mod model_presets;
pub mod models;
pub mod permission_modes;
pub mod plain_view;
pub mod provider_limits;
pub mod provider_usage;
pub mod redaction;
pub mod request_origin;
pub mod shortcuts;
pub mod slack;
pub mod slack_mrkdwn;
pub mod slack_threads;
pub mod slash_skills;
pub mod table_view;
pub mod ticket_manager;
pub mod tool_steps;

mod text;

#[cfg(test)]
mod fixtures;
