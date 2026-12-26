use super::deck_card::DeckCardRef;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationTarget {
    Card { card_key: String },
    Thread { task_id: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotificationCard<'a> {
    pub card: DeckCardRef<'a>,
    pub decision_id: Option<&'a str>,
    /// Chat whose permission or approval request this card shows.
    pub request_chat_id: Option<&'a str>,
}

/// What a clicked notification should show: the request that raised it, then the thread's Card,
/// then the thread itself. None means there is nothing left to open.
pub fn resolve_notification_target(
    chat_id: &str,
    cards: &[NotificationCard],
    task_id: Option<&str>,
) -> Option<NotificationTarget> {
    let task_id = task_id.filter(|id| !id.is_empty());
    let asks = |entry: &&NotificationCard| {
        let decision = chat_id.strip_prefix("dchat_").zip(entry.decision_id);
        decision
            .and_then(|(rest, id)| rest.strip_prefix(id))
            .is_some_and(|rest| rest.starts_with("__"))
    };
    let is_about_task = |entry: &&NotificationCard| {
        task_id.is_some_and(|id| {
            entry.card.task_id == Some(id) || entry.card.ask_task_ids.iter().any(|ask| ask == id)
        })
    };
    let card = cards
        .iter()
        .find(|entry| entry.request_chat_id == Some(chat_id))
        .or_else(|| cards.iter().find(asks))
        .or_else(|| cards.iter().find(is_about_task));
    match card {
        Some(entry) => Some(NotificationTarget::Card {
            card_key: entry.card.key.to_owned(),
        }),
        None => task_id.map(|id| NotificationTarget::Thread {
            task_id: id.to_owned(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::super::deck_card::DeckCardType;
    use super::*;

    fn card<'a>(
        key: &'a str,
        kind: DeckCardType,
        task_id: Option<&'a str>,
    ) -> NotificationCard<'a> {
        NotificationCard {
            card: DeckCardRef {
                key,
                kind,
                task_id,
                ask_task_ids: &[],
            },
            decision_id: None,
            request_chat_id: None,
        }
    }

    fn decision(key: &str) -> NotificationCard<'_> {
        NotificationCard {
            decision_id: key.strip_prefix("decision:"),
            ..card(key, DeckCardType::Decision, Some("t2"))
        }
    }

    fn resolve(chat_id: &str, task_id: Option<&str>) -> Option<NotificationTarget> {
        let cards = [
            card("review:t1", DeckCardType::Review, Some("t1")),
            NotificationCard {
                request_chat_id: Some("otask_t1"),
                ..card("permission:p1", DeckCardType::Permission, Some("t1"))
            },
            NotificationCard {
                request_chat_id: Some("launcher"),
                ..card("approval:a1", DeckCardType::Approval, None)
            },
            decision("decision:odec_1"),
        ];
        resolve_notification_target(chat_id, &cards, task_id)
    }

    fn shows(card_key: &str) -> Option<NotificationTarget> {
        let card_key = card_key.into();
        Some(NotificationTarget::Card { card_key })
    }

    #[test]
    fn prefers_the_request_over_other_cards_of_the_thread() {
        assert_eq!(resolve("otask_t1", Some("t1")), shows("permission:p1"));
        assert_eq!(resolve("elsewhere", Some("t1")), shows("review:t1"));
    }

    #[test]
    fn finds_requests_made_outside_a_thread() {
        assert_eq!(resolve("launcher", None), shows("approval:a1"));
    }

    #[test]
    fn a_question_chat_leads_back_to_its_question() {
        assert_eq!(
            resolve("dchat_odec_1__root", None),
            shows("decision:odec_1")
        );
        assert_eq!(resolve("dchat_odec_12__root", None), None);
    }

    #[test]
    fn opens_the_thread_when_it_has_no_card() {
        let task_id = "t9".to_owned();
        assert_eq!(
            resolve("otask_t9", Some("t9")),
            Some(NotificationTarget::Thread { task_id })
        );
    }

    #[test]
    fn a_stuck_subthread_leads_to_the_card_it_shares() {
        let asks = ["t2".to_owned(), "t3".to_owned()];
        let mut shared = decision("decision:odec_2");
        shared.card.ask_task_ids = &asks;
        assert_eq!(
            resolve_notification_target("otask_t3", &[shared], Some("t3")),
            shows("decision:odec_2")
        );
    }

    #[test]
    fn is_none_when_nothing_is_left_to_open() {
        assert_eq!(resolve("dchat_gone__root", None), None);
        assert_eq!(resolve("dchat_gone__root", Some("")), None);
    }
}
