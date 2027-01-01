use crate::approvals::{ApprovalRule, ApprovalScope};
use crate::client::DEFAULT_BACKEND_URL;
use crate::features::cards::catch_up::CardCatchUpEntry;
use crate::features::FeatureState;
use crate::prefs::UiPrefs;
use crate::{AppState, ConnectionStatus};
use roger_core::{AccentName, CanvasMode, CanvasStyle, TaskFilter, ThemeMode, ViewMode};
use roger_protocol::{
    HubInfo, HubUpdateState, HubUpdateStatus, WorkerMismatchKind,
    builtin_preset_binding, AppSettings, AutonomyMode, BaseSyncOutcome, CatchUpPoint,
    CatchUpSource, Chat, ExternalIntegrationsStatus, IntegrationCheck, IntegrationsStatusResponse,
    LinearAssignedIssue, LinearIssueProject, LinearIssueRef, LinearIssueState, LoadCaps, LoadStage,
    OrchArtifact, OrchDecision, OrchDecisionOption, OrchDecisionQuestion, OrchStandaloneChat,
    OrchStandaloneChatMessage, OrchStandaloneChatStatus, OrchSuggestedAction, ClankProgress, OrchTask,
    OrchTaskBlocker, OrchTaskMessage, OrchTaskStatus, OrchTaskStep, OrchThreadProposal, OriginSync, PermissionOption,
    PermissionRequestEvent, Project, ProjectOriginStatus, ProjectRepoIndex, RepoDomainNode,
    RoutingSlot, SlackConversationKind, SlackMessage, SlackStatus, SlackThread,
    SlackThreadMessage, StepState, ThreadCatchUp, ThreadProposalKind, ThreadProposalStatus,
    ToolCallRecord, WorkerLoad, WorkerNodeStatus, WorkerNodeView, WorkerTelemetry,
};
use serde_json::json;
use std::collections::{BTreeMap, HashMap};

const MODEL_HAIKU: &str = "Claude Haiku 5.5 (Medium)";
/// why: this is 2026-12-26T00:50:00Z.
const DEMO_NOW_MS: i64 = 1_798_246_200_000;
const PROJECT_NAME: &str = "Pixel Fruit Shop";

const PLAN_SPEC_GIFT_WRAPPING: &str = r#"## Data contracts

```js
basket.giftWrap // boolean, saved with the basket
totals(items, { giftWrap }) // adds `wrapping` to the result
```

## Basket

A "Wrap it as a gift" tick box above the totals.

## Price

`totals` in `src/cart.js` adds the fee after any discount.

## Checks

A test for wrapped and unwrapped baskets.

## Risks

- Saved baskets keep the gift choice, so renaming `giftWrap` later needs a migration.
"#;

const REVIEW_DIFF_DISCOUNT_CODES: &str = r#"diff --git a/src/cart.js b/src/cart.js
index 1c90a42..8b44e19 100644
--- a/src/cart.js
+++ b/src/cart.js
@@ -1,14 +1,26 @@
+const DISCOUNT_CODES = {
+  PIXEL10: 0.1,
+  FRUITY25: 0.25,
+};
+
+export function normalizeCode(raw) {
+  return String(raw ?? "").replace(/\s+/g, "").toUpperCase();
+}
+
-export function totals(items) {
+export function totals(items, rawCode = "") {
   const subtotal = items.reduce((sum, item) => sum + item.price * item.qty, 0);
-  const delivery = subtotal >= 15 ? 0 : 2.95;
-  return { subtotal, delivery, total: subtotal + delivery };
+  const rate = DISCOUNT_CODES[normalizeCode(rawCode)] ?? 0;
+  const discount = Math.round(subtotal * rate * 100) / 100;
+  const discounted = Math.max(0, subtotal - discount);
+  const delivery = discounted >= 15 ? 0 : 2.95;
+  return { subtotal, discount, delivery, total: discounted + delivery };
 }
"#;

const DEMO_TEST_RESULTS_V1: &str = r#"{
  "suite": "cart",
  "command": "npm test -- cart.test.js",
  "duration_ms": 1680,
  "passed": 8,
  "failed": 4,
  "skipped": 1,
  "cases": [
    { "name": "normalizeCode trims spaces and uppercases", "suite": "cart / discounts", "status": "passed", "duration_ms": 11 },
    { "name": "applies PIXEL10 10% discount", "suite": "cart / discounts", "status": "passed", "duration_ms": 14 },
    { "name": "applies FRUITY25 25% discount", "suite": "cart / discounts", "status": "passed", "duration_ms": 12 },
    { "name": "ignores unknown discount codes", "suite": "cart / discounts", "status": "passed", "duration_ms": 9 },
    { "name": "handles mixed-case code with spaces", "suite": "cart / discounts", "status": "failed", "duration_ms": 19, "file": "src/cart.js", "line": 6, "message": "expected discount 2.00, got 0.00", "output": "AssertionError: expected 2.00, received 0.00\n  at normalizeCode (src/cart.js:6:12)" },
    { "name": "rounds half-cent discounts cleanly", "suite": "cart / discounts", "status": "failed", "duration_ms": 22, "file": "src/cart.js", "line": 14, "message": "expected 1.33, got 1.335", "output": "AssertionError: expected 1.33, received 1.335\n  at totals (src/cart.js:14:18)" },
    { "name": "free delivery threshold uses discounted subtotal", "suite": "cart / delivery", "status": "failed", "duration_ms": 26, "file": "src/cart.js", "line": 16, "message": "expected delivery 2.95 when discounted subtotal is 13.50, got 0", "output": "AssertionError: expected 2.95, received 0\n  expected: { subtotal: 15, discount: 1.5, delivery: 2.95, total: 16.45 }\n  received: { subtotal: 15, discount: 1.5, delivery: 0, total: 13.5 }\n  at totals (src/cart.js:16:19)" },
    { "name": "empty basket never charges delivery", "suite": "cart / delivery", "status": "failed", "duration_ms": 18, "file": "src/cart.js", "line": 16, "message": "expected delivery 0 for empty basket, got 2.95", "output": "AssertionError: expected 0, received 2.95\n  at totals (src/cart.js:16:19)" },
    { "name": "waives delivery at £15 after discount", "suite": "cart / delivery", "status": "passed", "duration_ms": 15 },
    { "name": "computes subtotal for multi-item basket", "suite": "cart / totals", "status": "passed", "duration_ms": 10 },
    { "name": "clamps negative subtotals to zero", "suite": "cart / totals", "status": "passed", "duration_ms": 8 },
    { "name": "preserves item quantity ordering", "suite": "cart / totals", "status": "passed", "duration_ms": 11 },
    { "name": "combines gift wrapping with seasonal promo", "suite": "cart / totals", "status": "skipped", "message": "Gift wrapping not implemented yet (FRUIT-5)" }
  ]
}"#;

const DEMO_TEST_RESULTS_V2: &str = r#"{
  "suite": "cart",
  "command": "npm test -- cart.test.js",
  "duration_ms": 1420,
  "passed": 10,
  "failed": 2,
  "skipped": 1,
  "cases": [
    { "name": "normalizeCode trims spaces and uppercases", "suite": "cart / discounts", "status": "passed", "duration_ms": 9 },
    { "name": "applies PIXEL10 10% discount", "suite": "cart / discounts", "status": "passed", "duration_ms": 12 },
    { "name": "applies FRUITY25 25% discount", "suite": "cart / discounts", "status": "passed", "duration_ms": 11 },
    { "name": "ignores unknown discount codes", "suite": "cart / discounts", "status": "passed", "duration_ms": 8 },
    { "name": "handles mixed-case code with spaces", "suite": "cart / discounts", "status": "passed", "duration_ms": 14 },
    { "name": "rounds half-cent discounts cleanly", "suite": "cart / discounts", "status": "passed", "duration_ms": 13 },
    { "name": "free delivery threshold uses discounted subtotal", "suite": "cart / delivery", "status": "failed", "duration_ms": 24, "file": "src/cart.js", "line": 16, "message": "expected delivery 2.95 when discounted subtotal is 13.50, got 0", "output": "AssertionError: expected 2.95, received 0\n  expected: { subtotal: 15, discount: 1.5, delivery: 2.95, total: 16.45 }\n  received: { subtotal: 15, discount: 1.5, delivery: 0, total: 13.5 }\n  at totals (src/cart.js:16:19)" },
    { "name": "empty basket never charges delivery", "suite": "cart / delivery", "status": "failed", "duration_ms": 17, "file": "src/cart.js", "line": 16, "message": "expected delivery 0 for empty basket, got 2.95", "output": "AssertionError: expected 0, received 2.95\n  at totals (src/cart.js:16:19)" },
    { "name": "waives delivery at £15 after discount", "suite": "cart / delivery", "status": "passed", "duration_ms": 14 },
    { "name": "computes subtotal for multi-item basket", "suite": "cart / totals", "status": "passed", "duration_ms": 9 },
    { "name": "clamps negative subtotals to zero", "suite": "cart / totals", "status": "passed", "duration_ms": 7 },
    { "name": "preserves item quantity ordering", "suite": "cart / totals", "status": "passed", "duration_ms": 10 },
    { "name": "combines gift wrapping with seasonal promo", "suite": "cart / totals", "status": "skipped", "message": "Gift wrapping not implemented yet (FRUIT-5)" }
  ]
}"#;

pub fn build_demo_state() -> AppState {
    let chat = Chat {
        id: "chat_pixel_fruit_shop".to_string(),
        title: PROJECT_NAME.to_string(),
        project_id: Some(PROJECT_NAME.to_string()),
        agent_id: "claude".to_string(),
        model: MODEL_HAIKU.to_string(),
        updated_at: "2026-12-25T14:20:00Z".to_string(),
        ..Default::default()
    };

    let tasks = vec![
        OrchTask {
            id: "otask_fruit_4".to_string(),
            ticket_number: 4,
            title: "Keep the basket after a reload".to_string(),
            goal: "The basket empties itself when I reload the page. Fix that.".to_string(),
            status: OrchTaskStatus::NeedsDecision,
            project_id: Some(PROJECT_NAME.to_string()),
            branch: Some("roger/keep-basket-reload".to_string()),
            base_branch: Some("main".to_string()),
            worktree_path: Some("/tmp/pixel-fruit-shop/wt-fruit-4".to_string()),
            agent_id: "agy".to_string(),
            model: "gemini-4-neon-high".to_string(),
            work_type: Some("stateful_bug".to_string()),
            routing_slot: Some(RoutingSlot::Hard),
            base_routing_slot: Some(RoutingSlot::Medium),
            slot_escalation_reason: Some("one_way_door".to_string()),
            work_key: Some("FRUIT-4".to_string()),
            latest_summary:
                "The basket only lives in memory. Choose how long it should be remembered."
                    .to_string(),
            current_activity: Some("Waiting for basket persistence storage choice".to_string()),
            error: None,
            suggested_actions: Vec::new(),
            merge_queued: false,
            merge_in_progress: false,
            merged_at: None,
            acknowledged_at: None,
            work_stage: "decision".to_string(),
            blocked_by: Vec::new(),
            block_note: None,
            changed_code: false,
            parent_task_id: None,
            source_task_ids: Vec::new(),
            unfinished_subthreads: 0,
            autonomy_mode: AutonomyMode::Off,
            node_id: None,
            node_name: None,
            created_at: "2026-12-25T11:10:00Z".to_string(),
            updated_at: "2026-12-25T13:45:00Z".to_string(),
..Default::default()
},
        OrchTask {
            id: "otask_fruit_5".to_string(),
            ticket_number: 5,
            title: "Plan gift wrapping".to_string(),
            goal: "Plan a gift wrapping option for the basket before building it.".to_string(),
            status: OrchTaskStatus::NeedsDecision,
            project_id: Some(PROJECT_NAME.to_string()),
            branch: Some("roger/plan-gift-wrapping".to_string()),
            base_branch: Some("main".to_string()),
            worktree_path: Some("/tmp/pixel-fruit-shop/wt-fruit-5".to_string()),
            agent_id: "agy".to_string(),
            model: "gemini-4-neon-high".to_string(),
            work_type: Some("feature_spec".to_string()),
            routing_slot: Some(RoutingSlot::Hard),
            work_key: Some("FRUIT-5".to_string()),
            latest_summary: "A tick box in the cart that adds gift wrapping for a small fee."
                .to_string(),
            current_activity: Some("Waiting for gift wrapping plan approval".to_string()),
            error: None,
            suggested_actions: Vec::new(),
            merge_queued: false,
            merge_in_progress: false,
            merged_at: None,
            acknowledged_at: None,
            work_stage: "plan".to_string(),
            blocked_by: Vec::new(),
            block_note: None,
            changed_code: false,
            parent_task_id: None,
            source_task_ids: Vec::new(),
            unfinished_subthreads: 0,
            autonomy_mode: AutonomyMode::Off,
            node_id: None,
            node_name: None,
            created_at: "2026-12-25T11:20:00Z".to_string(),
            updated_at: "2026-12-25T13:50:00Z".to_string(),
..Default::default()
},
        OrchTask {
            id: "otask_pfs_9".to_string(),
            ticket_number: 9,
            title: "Check the basket tests still pass".to_string(),
            goal: "Run the basket test suite and report any failures.".to_string(),
            status: OrchTaskStatus::NeedsApproval,
            project_id: Some(PROJECT_NAME.to_string()),
            branch: Some("roger/check-basket-tests".to_string()),
            base_branch: Some("main".to_string()),
            worktree_path: Some("/tmp/pixel-fruit-shop/wt-pfs-9".to_string()),
            agent_id: "agy".to_string(),
            model: "gemini-4-neon-medium".to_string(),
            work_type: Some("tests_and_qa".to_string()),
            routing_slot: Some(RoutingSlot::Medium),
            work_key: Some("PFS-9".to_string()),
            latest_summary: "Permission request: Run `npm test`".to_string(),
            current_activity: Some("Waiting for permission: Run `npm test`".to_string()),
            error: None,
            suggested_actions: Vec::new(),
            merge_queued: false,
            merge_in_progress: false,
            merged_at: None,
            acknowledged_at: None,
            work_stage: "approval".to_string(),
            blocked_by: Vec::new(),
            block_note: None,
            changed_code: false,
            parent_task_id: None,
            source_task_ids: Vec::new(),
            unfinished_subthreads: 0,
            autonomy_mode: AutonomyMode::Off,
            node_id: None,
            node_name: None,
            created_at: "2026-12-25T13:30:00Z".to_string(),
            updated_at: "2026-12-25T14:05:00Z".to_string(),
..Default::default()
},
        OrchTask {
            id: "otask_fruit_1".to_string(),
            ticket_number: 1,
            title: "Add discount codes to the basket".to_string(),
            goal: "Let shoppers use PIXEL10 and FRUITY25 to take money off their basket."
                .to_string(),
            status: OrchTaskStatus::ReadyToShip,
            project_id: Some(PROJECT_NAME.to_string()),
            branch: Some("roger/discount-codes-126e37".to_string()),
            base_branch: Some("main".to_string()),
            worktree_path: Some("/tmp/pixel-fruit-shop/wt-fruit-1".to_string()),
            agent_id: "agy".to_string(),
            model: "gemini-4-neon-medium".to_string(),
            work_type: Some("bounded_feature".to_string()),
            routing_slot: Some(RoutingSlot::Medium),
            work_key: Some("FRUIT-1".to_string()),
            latest_summary: "- The basket now takes PIXEL10 and FRUITY25, ignoring case and spaces.\n- Free delivery is judged after the discount.\n- Tests cover all three."
                .to_string(),
            current_activity: Some(
                "Validated PIXEL10 and FRUITY25 discount codes and updated basket tests"
                    .to_string(),
            ),
            error: None,
            suggested_actions: Vec::new(),
            merge_queued: false,
            merge_in_progress: false,
            merged_at: None,
            acknowledged_at: None,
            work_stage: "review".to_string(),
            blocked_by: Vec::new(),
            block_note: None,
            changed_code: true,
            parent_task_id: None,
            source_task_ids: Vec::new(),
            unfinished_subthreads: 0,
            autonomy_mode: AutonomyMode::Off,
            node_id: None,
            node_name: None,
            created_at: "2026-12-25T10:30:00Z".to_string(),
            updated_at: "2026-12-25T13:55:00Z".to_string(),
clank: Some(ClankProgress {
                total: 5,
                merged: 3,
                running: 1,
                retrying: 1,
                ..Default::default()
            }),
            ..Default::default()
},
        OrchTask {
            id: "otask_fruit_2".to_string(),
            ticket_number: 2,
            title: "Put a winter harvest banner on the home page".to_string(),
            goal: "Add a banner above the fruit for winter harvest week.".to_string(),
            status: OrchTaskStatus::ReadyToShip,
            project_id: Some(PROJECT_NAME.to_string()),
            branch: Some("roger/winter-harvest-banner".to_string()),
            base_branch: Some("main".to_string()),
            worktree_path: Some("/tmp/pixel-fruit-shop/wt-fruit-2".to_string()),
            agent_id: "agy".to_string(),
            model: "gemini-4-neon-medium".to_string(),
            work_type: Some("ui_tweak".to_string()),
            routing_slot: Some(RoutingSlot::Medium),
            work_key: Some("FRUIT-2".to_string()),
            latest_summary:
                "A berry-coloured banner now sits under the header and fits on phones.".to_string(),
            current_activity: Some(
                "Styled responsive winter harvest banner below the storefront header".to_string(),
            ),
            error: None,
            suggested_actions: Vec::new(),
            merge_queued: false,
            merge_in_progress: false,
            merged_at: None,
            acknowledged_at: None,
            work_stage: "review".to_string(),
            blocked_by: Vec::new(),
            block_note: None,
            changed_code: true,
            parent_task_id: None,
            source_task_ids: Vec::new(),
            unfinished_subthreads: 0,
            autonomy_mode: AutonomyMode::Off,
            node_id: None,
            node_name: None,
            created_at: "2026-12-25T10:45:00Z".to_string(),
            updated_at: "2026-12-25T13:58:00Z".to_string(),
..Default::default()
},
        OrchTask {
            id: "otask_pfs_10".to_string(),
            ticket_number: 10,
            title: "Find out which fruit sells out first".to_string(),
            goal: "Look at the catalogue and tell me what we are about to run out of.".to_string(),
            status: OrchTaskStatus::Completed,
            project_id: Some(PROJECT_NAME.to_string()),
            branch: None,
            base_branch: Some("main".to_string()),
            worktree_path: None,
            agent_id: "agy".to_string(),
            model: "gemini-helium-medium".to_string(),
            work_type: Some("lookup".to_string()),
            routing_slot: Some(RoutingSlot::Easy),
            work_key: Some("PFS-10".to_string()),
            latest_summary: "Pears are sold out and nothing warns shoppers about low stock."
                .to_string(),
            current_activity: Some("Audited fruit catalogue stock levels read-only".to_string()),
            error: None,
            suggested_actions: vec![OrchSuggestedAction {
                id: "sact_low_stock".to_string(),
                label: "Show \"only a few left\"".to_string(),
                description: Some("Warn shoppers when a fruit is nearly gone.".to_string()),
                prompt: "Add a low-stock badge when fewer than 3 units remain.".to_string(),
                kind: "plan".to_string(),
                work_key: Some("PFS-11".to_string()),
                project_id: None,
            }],
            merge_queued: false,
            merge_in_progress: false,
            merged_at: None,
            acknowledged_at: None,
            work_stage: "done".to_string(),
            blocked_by: Vec::new(),
            block_note: None,
            changed_code: false,
            parent_task_id: None,
            source_task_ids: Vec::new(),
            unfinished_subthreads: 0,
            autonomy_mode: AutonomyMode::Off,
            node_id: None,
            node_name: None,
            created_at: "2026-12-25T09:15:00Z".to_string(),
            updated_at: "2026-12-25T13:40:00Z".to_string(),
..Default::default()
},
        OrchTask {
            id: "otask_pfs_5".to_string(),
            ticket_number: 5,
            title: "Describe each fruit sprite for screen readers".to_string(),
            goal: "Make sure every sprite has a sensible text alternative.".to_string(),
            status: OrchTaskStatus::Running,
            project_id: Some(PROJECT_NAME.to_string()),
            branch: Some("roger/sprite-alt-text".to_string()),
            base_branch: Some("main".to_string()),
            worktree_path: Some("/tmp/pixel-fruit-shop/wt-pfs-5".to_string()),
            agent_id: "agy".to_string(),
            model: "gemini-helium-medium".to_string(),
            work_type: Some("mechanical_edit".to_string()),
            routing_slot: Some(RoutingSlot::Easy),
            work_key: Some("PFS-5".to_string()),
            latest_summary: "Reading through how the sprites are drawn.".to_string(),
            current_activity: Some("Building · Claude Haiku 5.5 (Medium)".to_string()),
            error: None,
            suggested_actions: Vec::new(),
            merge_queued: false,
            merge_in_progress: false,
            merged_at: None,
            acknowledged_at: None,
            work_stage: "implement".to_string(),
            blocked_by: Vec::new(),
            block_note: None,
            changed_code: false,
            parent_task_id: None,
            source_task_ids: Vec::new(),
            unfinished_subthreads: 1,
            autonomy_mode: AutonomyMode::Off,
            node_id: None,
            node_name: None,
            created_at: "2026-12-25T13:15:00Z".to_string(),
            updated_at: "2026-12-25T14:15:00Z".to_string(),
..Default::default()
},
        OrchTask {
            id: "otask_fruit_3".to_string(),
            ticket_number: 3,
            title: "Add a watermelon to the shop".to_string(),
            goal: "Add watermelon to the catalogue with its own 16x16 sprite.".to_string(),
            status: OrchTaskStatus::Running,
            project_id: Some(PROJECT_NAME.to_string()),
            branch: Some("roger/new-watermelon".to_string()),
            base_branch: Some("main".to_string()),
            worktree_path: Some("/tmp/pixel-fruit-shop/wt-fruit-3".to_string()),
            agent_id: "agy".to_string(),
            model: "gemini-4-neon-medium".to_string(),
            work_type: Some("bounded_feature".to_string()),
            routing_slot: Some(RoutingSlot::Medium),
            work_key: Some("FRUIT-3".to_string()),
            latest_summary: "The catalogue entry is in. Drawing the sprite next.".to_string(),
            current_activity: Some("Building · Claude Haiku 5.5 (Medium)".to_string()),
            error: None,
            suggested_actions: Vec::new(),
            merge_queued: false,
            merge_in_progress: false,
            merged_at: None,
            acknowledged_at: None,
            work_stage: "implement".to_string(),
            blocked_by: Vec::new(),
            block_note: None,
            changed_code: true,
            parent_task_id: None,
            source_task_ids: Vec::new(),
            unfinished_subthreads: 1,
            autonomy_mode: AutonomyMode::Off,
            node_id: None,
            node_name: None,
            created_at: "2026-12-25T13:20:00Z".to_string(),
            updated_at: "2026-12-25T14:18:00Z".to_string(),
            steps: demo_watermelon_steps(),
..Default::default()
},
        OrchTask {
            id: "otask_pfs_8".to_string(),
            ticket_number: 8,
            title: "Draw a gift box sprite".to_string(),
            goal: "Draw a little gift box sprite to sit next to the wrapping option.".to_string(),
            status: OrchTaskStatus::Paused,
            project_id: Some(PROJECT_NAME.to_string()),
            branch: Some("roger/gift-box-sprite".to_string()),
            base_branch: Some("main".to_string()),
            worktree_path: None,
            agent_id: "claude".to_string(),
            model: MODEL_HAIKU.to_string(),
            work_key: Some("PFS-8".to_string()),
            latest_summary: "Waiting for Plan gift wrapping".to_string(),
            current_activity: Some(
                "Waiting for Plan gift wrapping before drawing box sprite".to_string(),
            ),
            error: None,
            suggested_actions: Vec::new(),
            merge_queued: false,
            merge_in_progress: false,
            merged_at: None,
            acknowledged_at: None,
            work_stage: "blocked".to_string(),
            blocked_by: vec![OrchTaskBlocker { require_merge: false, ended: None,
                task_id: "otask_fruit_5".to_string(),
                title: "Plan gift wrapping".to_string(),
                kind: "task".to_string(),
                outcome: None,
                created_at: "2026-12-25T13:10:00Z".to_string(),
                resolved_at: None,
            }],
            block_note: Some("The box depends on how gift wrapping is planned.".to_string()),
            changed_code: false,
            parent_task_id: None,
            source_task_ids: Vec::new(),
            unfinished_subthreads: 0,
            autonomy_mode: AutonomyMode::Off,
            node_id: Some("worker_mac_studio".to_string()),
            node_name: Some("Mac Studio".to_string()),
            created_at: "2026-12-25T12:40:00Z".to_string(),
            updated_at: "2026-12-25T13:42:00Z".to_string(),
..Default::default()
},
    ];

    let decision_fruit_4 = OrchDecision {
        id: "odec_fruit_4".to_string(),
        task_id: "otask_fruit_4".to_string(),
        kind: "decision".to_string(),
        title: "Keep the basket after a reload".to_string(),
        question: "How long should the basket be remembered?".to_string(),
        summary: "Where should the shop keep the basket?\nBoth work without a server. They differ in what survives closing the tab."
            .to_string(),
        options: vec![
            OrchDecisionOption {
                id: "opt_local_storage".to_string(),
                label: "Until they empty it".to_string(),
                description: Some("Use localStorage.".to_string()),
                recommended: true,
                terminal_command: None,
                routing: None,
            },
            OrchDecisionOption {
                id: "opt_session_storage".to_string(),
                label: "Until the tab closes".to_string(),
                description: Some("Use sessionStorage.".to_string()),
                recommended: false,
                terminal_command: None,
                routing: None,
            },
        ],
        questions: Vec::new(),
        status: "pending".to_string(),
        answer: None,
        outcome: None,
        created_at: "2026-12-25T13:45:00Z".to_string(),
        resolved_at: None,
    };

    let plan_options = vec![
        OrchDecisionOption {
            id: "opt_per_basket".to_string(),
            label: "£1.50".to_string(),
            description: Some("Covers paper and ribbon.".to_string()),
            recommended: true,
            terminal_command: None,
            routing: None,
        },
        OrchDecisionOption {
            id: "opt_per_item".to_string(),
            label: "Free".to_string(),
            description: Some("A winter week offer.".to_string()),
            recommended: false,
            terminal_command: None,
            routing: None,
        },
    ];

    let decision_plan_fruit_5 = OrchDecision {
        id: "odec_plan_fruit_5".to_string(),
        task_id: "otask_fruit_5".to_string(),
        kind: "plan".to_string(),
        title: "Plan: gift wrapping".to_string(),
        question: "What should wrapping cost?".to_string(),
        summary: "A tick box in the basket, priced in the basket rules and tested there."
            .to_string(),
        options: plan_options.clone(),
        questions: vec![OrchDecisionQuestion {
            id: "q_wrap_scope".to_string(),
            prompt: "What should wrapping cost?".to_string(),
            section_heading: Some("Price".to_string()),
            options: plan_options,
            allow_custom: true,
        }],
        status: "pending".to_string(),
        answer: None,
        outcome: None,
        created_at: "2026-12-25T13:50:00Z".to_string(),
        resolved_at: None,
    };

    let artifacts = vec![
        OrchArtifact {
            id: "oart_spec_fruit_5".to_string(),
            task_id: "otask_fruit_5".to_string(),
            decision_id: Some("odec_plan_fruit_5".to_string()),
            kind: "spec".to_string(),
            title: "Plan: gift wrapping".to_string(),
            path: Some("docs/specs/gift-wrapping.md".to_string()),
            content: Some(PLAN_SPEC_GIFT_WRAPPING.to_string()),
            version: 1,
            updated_at: "2026-12-25T13:50:00Z".to_string(),
            edited_by_user: false,
            metadata: json!({ "format": "markdown", "sections": ["Data contracts", "Basket", "Price", "Checks", "Risks"] }),
            created_at: "2026-12-25T13:50:00Z".to_string(),
        },
        OrchArtifact {
            id: "oart_diff_fruit_1".to_string(),
            task_id: "otask_fruit_1".to_string(),
            decision_id: None,
            kind: "diff".to_string(),
            title: "Add discount codes to the basket".to_string(),
            path: Some("src/cart.js".to_string()),
            content: Some(REVIEW_DIFF_DISCOUNT_CODES.to_string()),
            version: 1,
            updated_at: "2026-12-25T13:55:00Z".to_string(),
            edited_by_user: false,
            metadata: json!({ "files_changed": 2, "insertions": 33, "deletions": 7 }),
            created_at: "2026-12-25T13:55:00Z".to_string(),
        },
        OrchArtifact {
            id: "oart_tests_fruit_1_v1".to_string(),
            task_id: "otask_fruit_1".to_string(),
            decision_id: None,
            kind: "test_results".to_string(),
            title: "Basket test suite".to_string(),
            path: None,
            content: Some(DEMO_TEST_RESULTS_V1.to_string()),
            version: 1,
            updated_at: "2026-12-25T13:51:00Z".to_string(),
            edited_by_user: false,
            metadata: json!({ "format": "json" }),
            created_at: "2026-12-25T13:51:00Z".to_string(),
        },
        OrchArtifact {
            id: "oart_tests_fruit_1".to_string(),
            task_id: "otask_fruit_1".to_string(),
            decision_id: None,
            kind: "test_results".to_string(),
            title: "Basket test suite".to_string(),
            path: None,
            content: Some(DEMO_TEST_RESULTS_V2.to_string()),
            version: 2,
            updated_at: "2026-12-25T13:56:00Z".to_string(),
            edited_by_user: false,
            metadata: json!({ "format": "json" }),
            created_at: "2026-12-25T13:56:00Z".to_string(),
        },
        OrchArtifact {
            id: "oart_audit_pfs_10".to_string(),
            task_id: "otask_pfs_10".to_string(),
            decision_id: None,
            kind: "doc".to_string(),
            title: "Stock check".to_string(),
            path: Some("docs/stock-check.md".to_string()),
            content: Some("## Stock check\n\n- **Pears**: 0 remaining (sold out)\n- **Bananas**: 2 remaining (low stock)\n- **Apples**: 14 remaining\n\n### Recommendation\nShow an \"only a few left\" pill when stock drops below 3.".to_string()),
            version: 1,
            updated_at: "2026-12-25T13:40:00Z".to_string(),
            edited_by_user: false,
            metadata: json!({ "format": "markdown" }),
            created_at: "2026-12-25T13:40:00Z".to_string(),
        },
    ];

    let mut selected_options = HashMap::new();
    selected_options.insert("odec_fruit_4".to_string(), "opt_local_storage".to_string());
    selected_options.insert(
        "odec_plan_fruit_5".to_string(),
        "opt_per_basket".to_string(),
    );

    let mut live_activity = HashMap::new();
    live_activity.insert(
        "otask_pfs_5".to_string(),
        "Running describe_sprites.py…".to_string(),
    );
    live_activity.insert(
        "otask_fruit_3".to_string(),
        "Building · Claude Haiku 5.5 (Medium)".to_string(),
    );

    let history_tasks = vec![
        OrchTask {
            id: "otask_fruit_0".to_string(),
            ticket_number: 0,
            title: "Scaffold fruit basket state".to_string(),
            goal: "Create the initial basket store with item counts and subtotal math.".to_string(),
            status: OrchTaskStatus::Completed,
            project_id: Some(PROJECT_NAME.to_string()),
            branch: Some("roger/fruit-basket-state".to_string()),
            base_branch: Some("main".to_string()),
            worktree_path: None,
            agent_id: "claude".to_string(),
            model: MODEL_HAIKU.to_string(),
            work_key: Some("FRUIT-0".to_string()),
            latest_summary: "Initialized cart state, item quantities, and subtotal calculation."
                .to_string(),
            current_activity: Some("Merged to main".to_string()),
            error: None,
            suggested_actions: Vec::new(),
            merge_queued: false,
            merge_in_progress: false,
            merged_at: Some("2d ago".to_string()),
            acknowledged_at: Some("2d ago".to_string()),
            work_stage: "merged".to_string(),
            blocked_by: Vec::new(),
            block_note: None,
            changed_code: true,
            parent_task_id: None,
            source_task_ids: Vec::new(),
            unfinished_subthreads: 0,
            autonomy_mode: AutonomyMode::Off,
            node_id: None,
            node_name: None,
            created_at: "2026-12-23T10:00:00Z".to_string(),
            updated_at: "2026-12-23T11:30:00Z".to_string(),
            ..Default::default()
        },
        OrchTask {
            id: "otask_pfs_4".to_string(),
            ticket_number: 4,
            title: "Add apple and banana pixel sprites".to_string(),
            goal: "Draw crisp 16x16 apple and banana pixel sprites for the storefront.".to_string(),
            status: OrchTaskStatus::Completed,
            project_id: Some(PROJECT_NAME.to_string()),
            branch: Some("roger/apple-banana-sprites".to_string()),
            base_branch: Some("main".to_string()),
            worktree_path: None,
            agent_id: "claude".to_string(),
            model: MODEL_HAIKU.to_string(),
            work_key: Some("PFS-4".to_string()),
            latest_summary: "Added 16x16 apple and banana pixel sprites with crisp scaling."
                .to_string(),
            current_activity: Some("Merged to main".to_string()),
            error: None,
            suggested_actions: Vec::new(),
            merge_queued: false,
            merge_in_progress: false,
            merged_at: Some("3d ago".to_string()),
            acknowledged_at: Some("3d ago".to_string()),
            work_stage: "merged".to_string(),
            blocked_by: Vec::new(),
            block_note: None,
            changed_code: true,
            parent_task_id: None,
            source_task_ids: Vec::new(),
            unfinished_subthreads: 0,
            autonomy_mode: AutonomyMode::Off,
            node_id: None,
            node_name: None,
            created_at: "2026-12-22T09:15:00Z".to_string(),
            updated_at: "2026-12-22T10:45:00Z".to_string(),
            ..Default::default()
        },
        OrchTask {
            id: "otask_pfs_3".to_string(),
            ticket_number: 3,
            title: "Wire keyboard navigation in cart".to_string(),
            goal: "Support arrow keys, Enter, and Escape inside the basket drawer.".to_string(),
            status: OrchTaskStatus::Completed,
            project_id: Some(PROJECT_NAME.to_string()),
            branch: Some("roger/cart-keyboard-nav".to_string()),
            base_branch: Some("main".to_string()),
            worktree_path: None,
            agent_id: "claude".to_string(),
            model: MODEL_HAIKU.to_string(),
            work_key: Some("PFS-3".to_string()),
            latest_summary: "Added keyboard focus navigation and shortcuts to the cart drawer."
                .to_string(),
            current_activity: Some("Merged to main".to_string()),
            error: None,
            suggested_actions: Vec::new(),
            merge_queued: false,
            merge_in_progress: false,
            merged_at: Some("4d ago".to_string()),
            acknowledged_at: Some("4d ago".to_string()),
            work_stage: "merged".to_string(),
            blocked_by: Vec::new(),
            block_note: None,
            changed_code: true,
            parent_task_id: None,
            source_task_ids: Vec::new(),
            unfinished_subthreads: 0,
            autonomy_mode: AutonomyMode::Off,
            node_id: None,
            node_name: None,
            created_at: "2026-12-21T14:00:00Z".to_string(),
            updated_at: "2026-12-21T15:20:00Z".to_string(),
            ..Default::default()
        },
    ];

    let failed_tasks = vec![
        OrchTask {
            id: "otask_pfs_11_failed".to_string(),
            ticket_number: 11,
            title: "Host product photos on a CDN".to_string(),
            goal: "Upload storefront fruit sprites to the CDN bucket.".to_string(),
            status: OrchTaskStatus::Failed,
            project_id: Some(PROJECT_NAME.to_string()),
            branch: Some("roger/cdn-product-photos".to_string()),
            base_branch: Some("main".to_string()),
            worktree_path: None,
            agent_id: "claude".to_string(),
            model: MODEL_HAIKU.to_string(),
            work_key: Some("PFS-11".to_string()),
            latest_summary: "The CDN refused the upload token.".to_string(),
            current_activity: None,
            error: Some("The CDN refused the upload token.".to_string()),
            suggested_actions: Vec::new(),
            merge_queued: false,
            merge_in_progress: false,
            merged_at: None,
            acknowledged_at: Some("1d ago".to_string()),
            work_stage: "failed".to_string(),
            blocked_by: Vec::new(),
            block_note: None,
            changed_code: false,
            parent_task_id: None,
            source_task_ids: Vec::new(),
            unfinished_subthreads: 0,
            autonomy_mode: AutonomyMode::Off,
            node_id: None,
            node_name: None,
            created_at: "2026-12-24T10:00:00Z".to_string(),
            updated_at: "2026-12-24T10:15:00Z".to_string(),
            ..Default::default()
        },
        OrchTask {
            id: "otask_pfs_12_cancelled".to_string(),
            ticket_number: 12,
            title: "Try a dark theme".to_string(),
            goal: "Prototype an alternate dark palette for the storefront.".to_string(),
            status: OrchTaskStatus::Cancelled,
            project_id: Some(PROJECT_NAME.to_string()),
            branch: Some("roger/dark-theme".to_string()),
            base_branch: Some("main".to_string()),
            worktree_path: None,
            agent_id: "claude".to_string(),
            model: MODEL_HAIKU.to_string(),
            work_key: Some("PFS-12".to_string()),
            latest_summary: "Cancelled by user.".to_string(),
            current_activity: None,
            error: None,
            suggested_actions: Vec::new(),
            merge_queued: false,
            merge_in_progress: false,
            merged_at: None,
            acknowledged_at: Some("1d ago".to_string()),
            work_stage: "cancelled".to_string(),
            blocked_by: Vec::new(),
            block_note: None,
            changed_code: false,
            parent_task_id: None,
            source_task_ids: Vec::new(),
            unfinished_subthreads: 0,
            autonomy_mode: AutonomyMode::Off,
            node_id: None,
            node_name: None,
            created_at: "2026-12-24T09:00:00Z".to_string(),
            updated_at: "2026-12-24T09:10:00Z".to_string(),
            ..Default::default()
        },
    ];

    AppState {
        connection: ConnectionStatus::Demo,
        backend_url: DEFAULT_BACKEND_URL.to_string(),
        theme: ThemeMode::Dark,
        accent: AccentName::Indigo,
        view_mode: ViewMode::Main,
        chat: Some(chat),
        projects: vec![demo_project()],
        project_origin_statuses: demo_project_origin_statuses(),
        repo_indexes: vec![demo_repo_index()],
        slack_threads: demo_slack_threads(),
        features: demo_features(),
        tasks,
        decisions: vec![decision_fruit_4, decision_plan_fruit_5],
        artifacts,
        task_messages: demo_task_messages(),
        selected_task_id: Some("otask_fruit_5".to_string()),
        selected_deck_index: 1,
        selected_options,
        sidebar_filter: TaskFilter::All,
        autonomous_mode: false,
        turbo_mode: false,
        composer_text: String::new(),
        status_toast: None,
        live_activity,
        live_activity_at: HashMap::new(),
        dispatched_messages: Vec::new(),
        plan_step: 0,
        plan_note: String::new(),
        canvas_mode: CanvasMode::Orbit25,
        canvas_style: CanvasStyle::Orbit25,
        threads_dock_expanded: true,
        perf_cpu_pct: 19,
        perf_gpu_pct: None,
        perf_ram_pct: 61,
        perf_slots_used: 3,
        perf_slots_total: 4,
        linear_issues: demo_linear_issues(),
        failed_count: failed_tasks.len(),
        history_count: history_tasks.len(),
        claude_agent_enabled: true,
        history_tasks,
        failed_tasks,
        now_ms: DEMO_NOW_MS,
        prefs: UiPrefs {
            approvals: vec![
                demo_rule("npm-test-pfs", "npm test", PROJECT_NAME),
                demo_rule("git-status-stock", "git status", "Stock Counter"),
            ],
            thread_last_seen_ms: BTreeMap::from([
                ("otask_fruit_5".to_string(), DEMO_NOW_MS - 3 * 3_600_000),
                ("otask_fruit_4".to_string(), DEMO_NOW_MS - 2 * 3_600_000),
                ("otask_fruit_1".to_string(), DEMO_NOW_MS - 4 * 3_600_000),
            ]),
            ..UiPrefs::default()
        },
        pending_permissions: vec![demo_permission()],
        standalone_chats: demo_standalone_chats(),
        active_standalone_chat_id: Some("schat_demo_fruit_shop".to_string()),
        settings: Some(demo_settings()),
        workers: demo_workers(),
        this_machine: HubInfo::default(),
        ..AppState::default()
    }
}

fn demo_watermelon_steps() -> Vec<OrchTaskStep> {
    let steps = [
        ("read", "Read how the catalogue is laid out", StepState::Completed, "omsg_fruit_3_read"),
        ("entry", "Add the watermelon catalogue entry", StepState::Completed, "omsg_fruit_3_entry"),
        ("palette", "Pick colours that match the other fruit", StepState::Completed, "omsg_fruit_3_palette"),
        ("sprite", "Draw the 16x16 watermelon sprite", StepState::InProgress, "omsg_fruit_3_sprite"),
        ("basket", "Show the watermelon in the basket and cart", StepState::Pending, "omsg_fruit_3_sprite"),
        ("tests", "Add tests for the new catalogue entry", StepState::Pending, "omsg_fruit_3_sprite"),
        ("check", "Run the full suite and check the screenshots", StepState::Pending, "omsg_fruit_3_sprite"),
    ];
    steps
        .into_iter()
        .map(|(id, label, state, anchor)| OrchTaskStep {
            id: id.to_string(),
            label: label.to_string(),
            state,
            anchor_message_id: Some(anchor.to_string()),
            ..Default::default()
        })
        .collect()
}

fn demo_task_messages() -> HashMap<String, Vec<OrchTaskMessage>> {
    let message = |id: &str, role: &str, at: &str, content: &str| OrchTaskMessage {
        id: id.to_string(),
        task_id: "otask_fruit_3".to_string(),
        role: role.to_string(),
        content: content.to_string(),
        created_at: at.to_string(),
        ..Default::default()
    };
    HashMap::from([(
        "otask_fruit_3".to_string(),
        vec![
            message(
                "omsg_fruit_3_goal",
                "user",
                "2026-12-25T13:20:00Z",
                "Add watermelon to the catalogue with its own 16x16 sprite.",
            ),
            message(
                "omsg_fruit_3_read",
                "assistant",
                "2026-12-25T13:30:00Z",
                "The catalogue is one list in `src/catalogue.js` and each fruit points at a sprite.",
            ),
            message(
                "omsg_fruit_3_entry",
                "assistant",
                "2026-12-25T13:45:00Z",
                "Added the watermelon entry with a price and a sprite reference.",
            ),
            message(
                "omsg_fruit_3_palette",
                "assistant",
                "2026-12-25T14:00:00Z",
                "Using the same five-colour palette as the other fruit.",
            ),
            message(
                "omsg_fruit_3_sprite",
                "assistant",
                "2026-12-25T14:15:00Z",
                "The catalogue entry is in. Drawing the sprite next.",
            ),
        ],
    )])
}

fn demo_standalone_chats() -> Vec<OrchStandaloneChat> {
    let chat_id = "schat_demo_fruit_shop".to_string();
    let assistant_msg_id = "smsg_demo_assistant_1".to_string();
    vec![OrchStandaloneChat {
        id: chat_id.clone(),
        scope: "standalone".to_string(),
        project_id: Some(PROJECT_NAME.to_string()),
        title: "Basket follow-ups".to_string(),
        status: OrchStandaloneChatStatus::Open,
        position: 0,
        created_at: "2026-12-25T14:00:00Z".to_string(),
        updated_at: "2026-12-25T14:04:00Z".to_string(),
        messages: vec![
            OrchStandaloneChatMessage {
                id: "smsg_demo_user_1".to_string(),
                chat_id: chat_id.clone(),
                role: "user".to_string(),
                content: "What quick follow-ups should we spin up after the discount code changes?"
                    .to_string(),
                created_at: "2026-12-25T14:00:00Z".to_string(),
                ..Default::default()
            },
            OrchStandaloneChatMessage {
                id: assistant_msg_id.clone(),
                chat_id: chat_id.clone(),
                role: "assistant".to_string(),
                content: "Two clean follow-ups make sense right now: tighten the checkout skill prompt with the new promo rules, and add edge-case tests for free delivery right below £15."
                    .to_string(),
                thread_proposals: vec![
                    OrchThreadProposal {
                        id: "tprop_demo_1".to_string(),
                        chat_kind: "standalone".to_string(),
                        chat_id: chat_id.clone(),
                        message_id: assistant_msg_id.clone(),
                        kind: ThreadProposalKind::NewThread,
                        title: "Tighten checkout skill prompt".to_string(),
                        prompt: "Update the checkout skill instructions to document PIXEL10 and FRUITY25 promo code normalization and the post-discount free delivery rule."
                            .to_string(),
                        project_id: Some(PROJECT_NAME.to_string()),
                        work_type: "skill_or_prompt_edit".to_string(),
                        work_key: None,
                        status: ThreadProposalStatus::Pending,
                        spawned_task_id: None,
                        position: 0,
                        created_at: "2026-12-25T14:04:00Z".to_string(),
                        updated_at: "2026-12-25T14:04:00Z".to_string(),
                        ..Default::default()
                    },
                    OrchThreadProposal {
                        id: "tprop_demo_2".to_string(),
                        chat_kind: "standalone".to_string(),
                        chat_id: chat_id.clone(),
                        message_id: assistant_msg_id.clone(),
                        kind: ThreadProposalKind::NewThread,
                        title: "Add basket delivery edge-case tests".to_string(),
                        prompt: "Add unit tests in cart.test.js covering empty baskets and discounted subtotals right below the £15 free delivery threshold."
                            .to_string(),
                        project_id: Some(PROJECT_NAME.to_string()),
                        work_type: "tests_and_qa".to_string(),
                        work_key: None,
                        status: ThreadProposalStatus::Pending,
                        spawned_task_id: None,
                        position: 1,
                        created_at: "2026-12-25T14:04:00Z".to_string(),
                        updated_at: "2026-12-25T14:04:00Z".to_string(),
                        ..Default::default()
                    },
                    OrchThreadProposal {
                        id: "tprop_demo_send_1".to_string(),
                        chat_kind: "standalone".to_string(),
                        chat_id: chat_id.clone(),
                        message_id: assistant_msg_id,
                        kind: ThreadProposalKind::SendMessage,
                        title: "Ask checkout thread to handle empty promo codes".to_string(),
                        prompt: "Please also guard against blank/whitespace promo codes in checkout validation and add a regression test."
                            .to_string(),
                        target_task_id: Some("otask_fruit_3".to_string()),
                        status: ThreadProposalStatus::Pending,
                        position: 2,
                        created_at: "2026-12-25T14:04:00Z".to_string(),
                        updated_at: "2026-12-25T14:04:00Z".to_string(),
                        ..Default::default()
                    },
                ],
                created_at: "2026-12-25T14:04:00Z".to_string(),
                ..Default::default()
            },
        ],
        ..Default::default()
    }]
}

fn demo_settings() -> AppSettings {
    let bind = |slot| builtin_preset_binding("builtin:hybrid", slot);
    let dispatch = bind(RoutingSlot::Dispatch);
    let easy = bind(RoutingSlot::Easy);
    let medium = bind(RoutingSlot::Medium);
    let hard = bind(RoutingSlot::Hard);
    let hardest = bind(RoutingSlot::Hardest);
    let build_3d = bind(RoutingSlot::Build3d);
    let design_3d = bind(RoutingSlot::Design3d);
    let chat = bind(RoutingSlot::Chat);
    let chat_fast = bind(RoutingSlot::ChatFast);
    let define = bind(RoutingSlot::Define);
    AppSettings {
        orchestration_dispatch_agent: dispatch.agent.to_string(),
        orchestration_dispatch_model: dispatch.model.to_string(),
        orchestration_easy_agent: easy.agent.to_string(),
        orchestration_easy_model: easy.model.to_string(),
        orchestration_medium_agent: medium.agent.to_string(),
        orchestration_medium_model: medium.model.to_string(),
        orchestration_hard_agent: hard.agent.to_string(),
        orchestration_hard_model: hard.model.to_string(),
        orchestration_hardest_agent: hardest.agent.to_string(),
        orchestration_hardest_model: hardest.model.to_string(),
        orchestration_3d_build_agent: build_3d.agent.to_string(),
        orchestration_3d_build_model: build_3d.model.to_string(),
        orchestration_3d_design_agent: design_3d.agent.to_string(),
        orchestration_3d_design_model: design_3d.model.to_string(),
        orchestration_chat_agent: chat.agent.to_string(),
        orchestration_chat_model: chat.model.to_string(),
        orchestration_chat_fast_agent: chat_fast.agent.to_string(),
        orchestration_chat_fast_model: chat_fast.model.to_string(),
        orchestration_define_agent: define.agent.to_string(),
        orchestration_define_model: define.model.to_string(),
        ..AppSettings::default()
    }
}

fn demo_project() -> Project {
    Project {
        id: PROJECT_NAME.to_string(),
        name: PROJECT_NAME.to_string(),
        ticket_prefix: "PFS".to_string(),
        color: "#e5484d".to_string(),
        ..Default::default()
    }
}

fn demo_project_origin_statuses() -> HashMap<String, ProjectOriginStatus> {
    HashMap::from([
        (
            PROJECT_NAME.to_string(),
            ProjectOriginStatus {
                project_id: PROJECT_NAME.to_string(),
                origin_url: Some("git@github.com:acme/pixel-fruit-shop.git".to_string()),
                hub: BaseSyncOutcome::UpToDate,
                workers: vec![(
                    "worker_mac_mini".to_string(),
                    OriginSync::AuthFailed {
                        error: "Permission denied (publickey)".to_string(),
                    },
                )],
            },
        ),
        (
            "stock-counter".to_string(),
            ProjectOriginStatus {
                project_id: "stock-counter".to_string(),
                origin_url: Some("git@github.com:acme/stock-counter.git".to_string()),
                hub: BaseSyncOutcome::SkippedDirty { behind: 2 },
                workers: vec![(
                    "worker_mac_mini".to_string(),
                    OriginSync::UpToDate {
                        sha: "a1b2c3d".to_string(),
                    },
                )],
            },
        ),
    ])
}

fn demo_repo_index() -> ProjectRepoIndex {
    let domains = ["Basket", "Catalogue", "Checkout", "Sprites", "Tests"]
        .map(|label| RepoDomainNode {
            id: label.to_lowercase(),
            label: label.to_string(),
            ..Default::default()
        })
        .to_vec();
    ProjectRepoIndex {
        project_id: PROJECT_NAME.to_string(),
        repo_name: PROJECT_NAME.to_string(),
        total_files: 42,
        domains,
        ..Default::default()
    }
}

fn demo_slack_threads() -> Vec<SlackThread> {
    let thread = |id: &str, channel: &str, work_key: &str, subject: &str, unread| SlackThread {
        id: id.to_string(),
        channel_label: channel.to_string(),
        channel_kind: SlackConversationKind::Channel,
        work_key: Some(work_key.to_string()),
        subject: subject.to_string(),
        last_read_ts: Some("1798240000.000100".to_string()),
        last_reply_at: Some("2026-12-25T23:30:00Z".to_string()),
        updated_at: "2026-12-25T23:30:00Z".to_string(),
        unread_count: unread,
        ..Default::default()
    };
    vec![
        thread(
            "slack_basket",
            "shop-floor",
            "FRUIT-4",
            "The basket empties itself on reload",
            1,
        ),
        thread(
            "slack_banner",
            "marketing",
            "FRUIT-2",
            "Winter harvest banner copy",
            0,
        ),
    ]
}

fn demo_features() -> FeatureState {
    let mut features = FeatureState::default();
    let demo_catch_up = |since_hours: i64, purpose: &str, points: &[&str]| CardCatchUpEntry {
        open: false,
        loading: false,
        since_ms: Some(DEMO_NOW_MS - since_hours * 3_600_000),
        updated_since: false,
        content: Some(ThreadCatchUp {
            purpose: purpose.to_string(),
            points: points
                .iter()
                .map(|text| CatchUpPoint {
                    text: (*text).to_string(),
                })
                .collect(),
            generated_at: "2026-12-26T00:50:00.000Z".to_string(),
            model: Some(MODEL_HAIKU.to_string()),
            source: CatchUpSource::Model,
        }),
        requested_at_ms: None,
    };
    features.cards.catch_up.entries.insert(
        "otask_fruit_5".to_string(),
        demo_catch_up(
            3,
            "Plan an optional gift wrapping toggle and fee for the fruit shop basket.",
            &[
                "Drafted the Basket, Price, and Checks sections in the plan.",
                "Fee applies in cart totals after any discount code.",
                "No code has been edited yet while the plan awaits your call.",
            ],
        ),
    );
    features.cards.catch_up.entries.insert(
        "otask_fruit_4".to_string(),
        demo_catch_up(
            2,
            "Stop the basket from emptying whenever a shopper reloads the page.",
            &[
                "Traced the reset to in-memory-only cart state.",
                "Prepared browser storage options before changing cart code.",
            ],
        ),
    );
    features.cards.catch_up.entries.insert(
        "otask_fruit_1".to_string(),
        demo_catch_up(
            4,
            "Support PIXEL10 and FRUITY25 promo codes in the basket totals.",
            &[
                "Codes are normalised for case and spaces before matching.",
                "Free delivery threshold is checked after the discount.",
                "Added basket unit tests covering codes and delivery.",
            ],
        ),
    );
    let message = |ts: &str, author: &str, text: &str| SlackThreadMessage {
        message: SlackMessage {
            ts: ts.to_string(),
            author: author.to_string(),
            text: text.to_string(),
            ..Default::default()
        },
        ..Default::default()
    };
    features.slack.conversations.insert(
        "slack_basket".to_string(),
        vec![
            message(
                "1798239600.000100",
                "Robin",
                "A customer says the basket is empty after a reload.",
            ),
            message(
                "1798241400.000200",
                "Sam",
                "Happens to me too, on the second reload.",
            ),
        ],
    );
    features.slack.loaded = true;
    features.settings.hub.update = Some(HubUpdateStatus {
        hub_name: "Orchard Pi".to_string(),
        state: HubUpdateState::WaitingForIdle,
        running_commit: Some("9d5c1aa313f007530069d8f1019d2214d9c7e6ca".to_string()),
        target_commit: Some("4be21f07c9a1d35e8f6b0a2c7d91e4f5a6b8c0d2".to_string()),
        last_checked_at: Some("2026-12-26T00:48:00Z".to_string()),
        waiting_since: Some("2026-12-26T00:48:00Z".to_string()),
        detail: Some("1 thread is still running on Mac Studio.".to_string()),
        ..Default::default()
    });
    features.settings.integrations = Some(IntegrationsStatusResponse {
        antigravity: IntegrationCheck {
            id: "antigravity".to_string(),
            name: "Antigravity".to_string(),
            available: true,
            active_transport: "acp".to_string(),
            detail: "Antigravity ACP ready".to_string(),
            ..Default::default()
        },
        claude_code: IntegrationCheck {
            id: "claude_code".to_string(),
            name: "Claude Code".to_string(),
            available: true,
            active_transport: "cli".to_string(),
            detail: "Claude Code ready".to_string(),
            ..Default::default()
        },
    });
    features.settings.external = Some(ExternalIntegrationsStatus {
        slack: SlackStatus {
            configured: true,
            ..Default::default()
        },
        ..Default::default()
    });
    features.inspector.tool_calls.insert(
        "otask_pfs_5".to_string(),
        vec![
            ToolCallRecord {
                id: "tc_pfs_5_1".to_string(),
                title: "Read sprites.rs".to_string(),
                kind: "read".to_string(),
                status: "completed".to_string(),
                input: Some(json!({ "path": "src/sprites.rs" })),
                ..Default::default()
            },
            ToolCallRecord {
                id: "tc_pfs_5_2".to_string(),
                title: "grep".to_string(),
                kind: "search".to_string(),
                status: "completed".to_string(),
                input: Some(json!({ "pattern": "alt_text" })),
                ..Default::default()
            },
            ToolCallRecord {
                id: "tc_pfs_5_3".to_string(),
                title: "edit_file".to_string(),
                kind: "edit".to_string(),
                status: "completed".to_string(),
                input: Some(json!({ "path": "src/sprites.rs" })),
                ..Default::default()
            },
            ToolCallRecord {
                id: "tc_pfs_5_4".to_string(),
                title: "run_command".to_string(),
                kind: "execute".to_string(),
                status: "in_progress".to_string(),
                input: Some(json!({ "CommandLine": "python3 scripts/describe_sprites.py" })),
                ..Default::default()
            },
        ],
    );
    features
}

fn demo_rule(id: &str, command: &str, project: &str) -> ApprovalRule {
    ApprovalRule {
        id: id.to_string(),
        project_id: project.to_string(),
        project_name: project.to_string(),
        tool_key: format!("execute:{command}"),
        label: format!("Allow {command}"),
        scope: ApprovalScope::Always,
        created_at: "2026-12-24T09:00:00Z".to_string(),
    }
}

fn demo_permission() -> PermissionRequestEvent {
    let option = |id: &str, name: &str, kind: &str| PermissionOption {
        option_id: id.to_string(),
        name: name.to_string(),
        kind: kind.to_string(),
    };
    PermissionRequestEvent {
        id: "perm_pfs_9".to_string(),
        chat_id: "otask_pfs_9".to_string(),
        agent_id: "claude".to_string(),
        title: "Run npm test".to_string(),
        kind: "execute".to_string(),
        options: vec![
            option("allow_once", "Allow once", "allow_once"),
            option("allow_session", "Allow for this session", "allow_always"),
            option("allow_always", "Always allow", "allow_always"),
            option("reject_once", "Deny", "reject_once"),
        ],
        ..Default::default()
    }
}

fn demo_linear_issues() -> Vec<LinearAssignedIssue> {
    let project = LinearIssueProject {
        id: "winter-shop".to_string(),
        name: "Winter shop".to_string(),
        initiatives: vec![LinearIssueRef {
            id: "sell-more-fruit".to_string(),
            name: "Sell more fruit".to_string(),
        }],
    };
    let issue = |key: &str, title: &str, state: (&str, &str), priority: (u8, &str)| {
        LinearAssignedIssue {
            id: key.to_ascii_lowercase(),
            identifier: key.to_string(),
            title: title.to_string(),
            state: LinearIssueState {
                name: state.0.to_string(),
                state_type: state.1.to_string(),
                ..Default::default()
            },
            priority: priority.0,
            priority_label: priority.1.to_string(),
            project: Some(project.clone()),
            ..Default::default()
        }
    };
    let review = ("In Review", "started");
    vec![
        issue("FRUIT-1", "Discount codes at checkout", review, (2, "High")),
        issue("FRUIT-2", "Seasonal banner on the home page", review, (3, "Medium")),
        issue(
            "FRUIT-4",
            "Cart forgets items after a reload",
            ("Todo", "unstarted"),
            (1, "Urgent"),
        ),
    ]
}

fn demo_workers() -> Vec<WorkerNodeView> {
    vec![
        WorkerNodeView {
            id: "worker_mac_mini".to_string(),
            name: "Mac Mini".to_string(),
            tailscale_url: "http://100.64.0.12:47822".to_string(),
            enabled: true,
            auto_sync_configs: true,
            max_slots_override: None,
            status: WorkerNodeStatus::Online,
            config_in_sync: true,
            telemetry: WorkerTelemetry {
                cpu_pct: 38.0,
                gpu_pct: Some(24.0),
                ram_pct: 52.0,
                ram_used_gb: 16.6,
                ram_total_gb: 32.0,
                gpu_mem_used_mb: Some(3072),
                gpu_mem_total_mb: Some(16384),
                active_slots: 1,
                max_slots: 4,
                load: Some(WorkerLoad {
                    stage: LoadStage::Open,
                    reason: None,
                    since: None,
                    caps: LoadCaps {
                        cpu_pct: 90,
                        gpu_pct: 85,
                        ram_pct: 85,
                    },
                }),
                ..Default::default()
            },
            ..Default::default()
        },
        WorkerNodeView {
            id: "worker_linux_box".to_string(),
            name: "Linux Builder".to_string(),
            tailscale_url: "http://100.64.0.18:47822".to_string(),
            enabled: true,
            auto_sync_configs: true,
            max_slots_override: Some(4),
            status: WorkerNodeStatus::Online,
            config_in_sync: true,
            telemetry: WorkerTelemetry {
                cpu_pct: 88.0,
                gpu_pct: None,
                ram_pct: 64.0,
                ram_used_gb: 20.5,
                ram_total_gb: 32.0,
                gpu_mem_used_mb: None,
                gpu_mem_total_mb: None,
                active_slots: 2,
                max_slots: 4,
                load: Some(WorkerLoad {
                    stage: LoadStage::Holding,
                    reason: Some("CPU at 88% (cap 85%)".to_string()),
                    since: Some("2026-12-26T00:48:00Z".to_string()),
                    caps: LoadCaps {
                        cpu_pct: 85,
                        gpu_pct: 85,
                        ram_pct: 85,
                    },
                }),
                ..Default::default()
            },
            ..Default::default()
        },
        WorkerNodeView {
            id: "worker_mac_studio".to_string(),
            name: "Mac Studio".to_string(),
            mismatch: Some(WorkerMismatchKind::BuildMismatch),
            update_available: true,
            tailscale_url: "http://100.64.0.21:47822".to_string(),
            enabled: true,
            auto_sync_configs: true,
            max_slots_override: None,
            status: WorkerNodeStatus::Online,
            config_in_sync: true,
            telemetry: WorkerTelemetry {
                cpu_pct: 94.0,
                gpu_pct: Some(91.0),
                ram_pct: 89.0,
                ram_used_gb: 57.0,
                ram_total_gb: 64.0,
                gpu_mem_used_mb: Some(18432),
                gpu_mem_total_mb: Some(24576),
                active_slots: 1,
                max_slots: 6,
                load: Some(WorkerLoad {
                    stage: LoadStage::Pausing,
                    reason: Some("RAM at 89% (cap 85%)".to_string()),
                    since: Some("2026-12-26T00:47:00Z".to_string()),
                    caps: LoadCaps {
                        cpu_pct: 90,
                        gpu_pct: 85,
                        ram_pct: 85,
                    },
                }),
                ..Default::default()
            },
            ..Default::default()
        },
    ]
}
