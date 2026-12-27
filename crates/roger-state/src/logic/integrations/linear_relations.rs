use roger_protocol::LinearIssueRelation;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockingIssue<'a> {
    pub identifier: &'a str,
    pub title: &'a str,
    pub state_name: &'a str,
    pub state_type: &'a str,
    pub is_open: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlockingRelations<'a> {
    pub blocked_by: Vec<BlockingIssue<'a>>,
    pub blocks: Vec<BlockingIssue<'a>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RelationKind {
    Blocks,
    BlockedBy,
    Related,
}

pub(super) fn relation_kind(relation: &LinearIssueRelation) -> Option<RelationKind> {
    let kind = relation.relation_type.trim();
    let is = |name: &str| kind.eq_ignore_ascii_case(name);
    if is("related") {
        Some(RelationKind::Related)
    } else if is("blocks") || is("blocked_by") {
        Some(if is("blocks") != relation.inverse {
            RelationKind::Blocks
        } else {
            RelationKind::BlockedBy
        })
    } else {
        None
    }
}

fn is_open_state(state_type: &str) -> bool {
    !["completed", "canceled", "cancelled", "duplicate"]
        .iter()
        .any(|closed| state_type.trim().eq_ignore_ascii_case(closed))
}

fn upsert<'a>(entries: &mut Vec<BlockingIssue<'a>>, entry: BlockingIssue<'a>) {
    match entries
        .iter_mut()
        .find(|known| known.identifier.eq_ignore_ascii_case(entry.identifier))
    {
        Some(known) if !known.is_open && entry.is_open => *known = entry,
        Some(_) => {}
        None => entries.push(entry),
    }
}

pub fn extract_linear_blocking_relations<'a>(
    issue_key: &str,
    relations: &'a [LinearIssueRelation],
) -> BlockingRelations<'a> {
    let own_key = issue_key.trim();
    let mut found = BlockingRelations::default();
    for relation in relations {
        let identifier = relation.issue_identifier.trim();
        if identifier.is_empty() || identifier.eq_ignore_ascii_case(own_key) {
            continue;
        }
        let target = match relation_kind(relation) {
            Some(RelationKind::Blocks) => &mut found.blocks,
            Some(RelationKind::BlockedBy) => &mut found.blocked_by,
            Some(RelationKind::Related) | None => continue,
        };
        let entry = BlockingIssue {
            identifier,
            title: &relation.issue_title,
            state_name: &relation.issue_state_name,
            state_type: &relation.issue_state_type,
            is_open: is_open_state(&relation.issue_state_type),
        };
        upsert(target, entry);
    }
    found.blocked_by.sort_by_key(|issue| !issue.is_open);
    found.blocks.sort_by_key(|issue| !issue.is_open);
    found
}
