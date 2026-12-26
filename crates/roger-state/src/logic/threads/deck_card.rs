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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeckCardRef<'a> {
    pub key: &'a str,
    pub kind: DeckCardType,
    pub task_id: Option<&'a str>,
    pub ask_task_ids: &'a [String],
}

impl<'a> DeckCardRef<'a> {
    pub fn task_ids(&self) -> impl Iterator<Item = &'a str> {
        let own = self.task_id.filter(|_| self.ask_task_ids.is_empty());
        self.ask_task_ids.iter().map(String::as_str).chain(own)
    }
}
