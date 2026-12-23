//! External integrations and human-in-the-loop approval domain:
//! - `external`: Linear and Playwright browser capture clients, plus context prefetch
//! - `slack`: Slack client, names, DM gate and post preparation
//! - `approval_gate`: pending external action approval queue

pub mod approval_gate;
pub mod external;
pub mod slack;
