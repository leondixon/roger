#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeckCardType {
    Chat,
    Reply,
    Results,
    Plan,
    Decision,
    Permission,
    Approval,
    Review,
    Blocked,
    McpSetup,
}

/// The parts of a deck card that thread logic reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeckCardRef<'a> {
    pub key: &'a str,
    pub kind: DeckCardType,
    pub task_id: Option<&'a str>,
    /// Sub-threads grouped on this card, or empty when it is about `task_id` alone.
    pub ask_task_ids: &'a [String],
}

impl<'a> DeckCardRef<'a> {
    pub fn task_ids(&self) -> impl Iterator<Item = &'a str> {
        let own = self.task_id.filter(|_| self.ask_task_ids.is_empty());
        self.ask_task_ids.iter().map(String::as_str).chain(own)
    }
}
