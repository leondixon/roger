use roger_protocol::{AttachedContextItem, Attachment};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedMessage {
    pub id: String,
    pub chat_id: String,
    pub content: String,
    pub draft: String,
    pub attachments: Vec<Attachment>,
    pub context_items: Vec<AttachedContextItem>,
    pub turn_id: Option<String>,
}

/// Messages waiting for each chat's current turn to end, oldest first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MessageQueues {
    chats: BTreeMap<String, VecDeque<QueuedMessage>>,
}

impl MessageQueues {
    pub fn for_chat(&self, chat_id: &str) -> impl ExactSizeIterator<Item = &QueuedMessage> {
        self.chats
            .get(chat_id)
            .map(VecDeque::iter)
            .unwrap_or_default()
    }

    pub fn enqueue(&mut self, message: QueuedMessage) {
        self.chats
            .entry(message.chat_id.clone())
            .or_default()
            .push_back(message);
    }

    pub fn dequeue(&mut self, chat_id: &str) -> Option<QueuedMessage> {
        let queue = self.chats.get_mut(chat_id)?;
        let next = queue.pop_front();
        if queue.is_empty() {
            self.chats.remove(chat_id);
        }
        next
    }

    pub fn clear(&mut self, chat_id: &str) {
        self.chats.remove(chat_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queued(id: &str, chat_id: &str) -> QueuedMessage {
        QueuedMessage {
            id: id.into(),
            chat_id: chat_id.into(),
            ..Default::default()
        }
    }

    fn ids<'a>(queues: &'a MessageQueues, chat_id: &str) -> Vec<&'a str> {
        queues.for_chat(chat_id).map(|m| m.id.as_str()).collect()
    }

    #[test]
    fn each_chat_sends_its_messages_in_order() {
        let mut queues = MessageQueues::default();
        queues.enqueue(queued("q-1", "chat-a"));
        queues.enqueue(queued("q-2", "chat-a"));
        queues.enqueue(queued("q-3", "chat-b"));
        assert_eq!(ids(&queues, "chat-a"), ["q-1", "q-2"]);
        assert_eq!(ids(&queues, "chat-b"), ["q-3"]);
        assert_eq!(queues.for_chat("missing").len(), 0);

        assert_eq!(queues.dequeue("chat-a").unwrap().id, "q-1");
        assert_eq!(ids(&queues, "chat-a"), ["q-2"]);
        assert_eq!(ids(&queues, "chat-b"), ["q-3"]);
        assert_eq!(queues.dequeue("chat-a").unwrap().id, "q-2");
        assert!(!queues.chats.contains_key("chat-a"));
        assert_eq!(queues.dequeue("chat-a"), None);
    }

    #[test]
    fn clearing_one_chat_leaves_the_others() {
        let mut queues = MessageQueues::default();
        queues.enqueue(queued("q-1", "chat-a"));
        queues.enqueue(queued("q-2", "chat-b"));
        queues.clear("chat-a");
        queues.clear("chat-a");
        assert_eq!(ids(&queues, "chat-a"), [""; 0]);
        assert_eq!(ids(&queues, "chat-b"), ["q-2"]);
    }
}
