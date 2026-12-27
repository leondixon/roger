use super::OnSuccess;
use crate::features::review::review_field;
use crate::fields::note_field;
use crate::logic::integrations::hold_request::{hold_toast, HoldOffer};
use crate::{AppState, BackendEffect, DeckCard, DeckCardKind, PlanStage};
use roger_core::{AnchorTo, HoldAction, UiCommand};
use roger_protocol::{BlockTaskBody, OrchTask, TaskCommand};

pub const HOLD_PICKER: &str = "hold-picker";
pub const HOLD_ADD: &str = "hold-add";
pub const HOLD_SEARCH: &str = "hold-search";

impl AppState {
    fn hold_field(&self, card: &DeckCard) -> Option<String> {
        match card.kind {
            DeckCardKind::Plan | DeckCardKind::Decision => {
                let decision = self.decision_by_id(card.decision_id.as_deref()?)?;
                let asking = card.kind == DeckCardKind::Plan
                    && matches!(self.plan_stage(decision), PlanStage::Question { .. });
                (!asking).then(|| note_field(&decision.id))
            }
            DeckCardKind::Review | DeckCardKind::Audit => {
                let task = self.task_by_id(&card.task_id)?;
                (!self.review_facts(task).push_failed).then(|| review_field(&task.id))
            }
            _ => None,
        }
    }

    fn hold_note(&self, card: &DeckCard) -> &str {
        match (card.kind, &card.decision_id) {
            (DeckCardKind::Plan | DeckCardKind::Decision, Some(id)) => self.decision_note(id),
            _ => self.field_text(&review_field(&card.task_id)),
        }
    }

    fn offer_from<'a>(&self, card: &DeckCard, tasks: &'a [OrchTask]) -> Option<HoldOffer<'a>> {
        let field = self.hold_field(card)?;
        let acknowledged: Vec<&str> = self
            .prefs
            .acknowledged_task_ids
            .iter()
            .map(String::as_str)
            .collect();
        let request = self.features.cards.holds.get(&field);
        let offer = request.cloned().unwrap_or_default().offer(
            self.task_by_id(&card.task_id),
            self.hold_note(card),
            tasks,
            &acknowledged,
            self.now_ms,
        );
        offer.is_active.then_some(offer)
    }
    pub fn hold_offer(&self, card: &DeckCard) -> Option<HoldOffer<'_>> {
        self.offer_from(card, &self.tasks)
    }

    pub(crate) fn apply_hold(&mut self, action: HoldAction) -> Option<BackendEffect> {
        let (HoldAction::Toggle { card_id, .. }
        | HoldAction::Dismiss(card_id)
        | HoldAction::Hold(card_id)) = &action;
        let card = self.deck_cards().into_iter().find(|c| &c.id == card_id)?;
        let field = self.hold_field(&card)?;
        let tasks = self.tasks.clone();
        let offer = self.offer_from(&card, &tasks)?;
        let request = self.features.cards.holds.entry(field.clone()).or_default();
        match action {
            HoldAction::Toggle { thread_id, .. } => request.toggle(&thread_id, &offer),
            HoldAction::Dismiss(_) => request.dismiss(),
            HoldAction::Hold(_) => {
                let Some(blocker_task_ids) = request.begin_hold(&offer) else {
                    return Some(BackendEffect::Ui(UiCommand::OpenPopover {
                        id: HOLD_PICKER.to_string(),
                        anchor: AnchorTo::Node(HOLD_ADD.to_string()),
                    }));
                };
                // why: the request itself says it is in flight.
                request.finish_hold();
                let note = self.hold_note(&card).trim().to_string();
                let then = OnSuccess::notice(hold_toast(&offer.picks)).clearing_field(field);
                return self.request_then(
                    TaskCommand::Block {
                        task_id: card.task_id.clone(),
                        body: BlockTaskBody {
                            blocker_task_ids,
                            note: Some(note),
                        },
                    },
                    then,
                );
            }
        }
        None
    }
}
