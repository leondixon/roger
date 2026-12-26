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

/// What `relation` means for the issue it was read from.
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

/// Open issues come first in both lists.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(
        identifier: &str,
        kind: &str,
        inverse: bool,
        state_type: &str,
        title: &str,
    ) -> LinearIssueRelation {
        LinearIssueRelation {
            id: format!("{kind}-{inverse}-{identifier}"),
            relation_type: kind.to_string(),
            issue_id: format!("id-{identifier}"),
            issue_identifier: identifier.to_string(),
            issue_title: title.to_string(),
            issue_state_name: "State".to_string(),
            issue_state_type: state_type.to_string(),
            inverse,
        }
    }

    fn keys<'a>(issues: &[BlockingIssue<'a>]) -> Vec<(&'a str, bool)> {
        issues.iter().map(|i| (i.identifier, i.is_open)).collect()
    }

    #[test]
    fn no_relations_give_empty_groups() {
        assert_eq!(
            extract_linear_blocking_relations("ENG-10", &[]),
            BlockingRelations::default()
        );
    }

    #[test]
    fn inverse_flips_the_direction() {
        let relations = [
            rel("ENG-1", "blocks", false, "started", ""),
            rel("ENG-2", "blocks", true, "unstarted", ""),
            rel("ENG-3", "blocked_by", false, "backlog", ""),
            rel("ENG-4", "blocked_by", true, "started", ""),
            rel("ENG-5", "related", false, "started", ""),
        ];
        let found = extract_linear_blocking_relations("ENG-10", &relations);
        assert_eq!(keys(&found.blocked_by), [("ENG-2", true), ("ENG-3", true)]);
        assert_eq!(keys(&found.blocks), [("ENG-1", true), ("ENG-4", true)]);
    }

    #[test]
    fn ignores_case_and_skips_empty_or_self_links() {
        let relations = [
            rel("ENG-10", "blocks", true, "started", ""),
            rel("eng-10", "blocked_by", false, "started", ""),
            rel("   ", "blocks", false, "started", ""),
            rel("ENG-7", "BLOCKS", true, "unstarted", ""),
            rel("ENG-8", "Blocked_By", true, "started", ""),
        ];
        let found = extract_linear_blocking_relations("eng-10", &relations);
        assert_eq!(keys(&found.blocked_by), [("ENG-7", true)]);
        assert_eq!(keys(&found.blocks), [("ENG-8", true)]);
    }

    #[test]
    fn settled_issues_are_kept_after_open_ones() {
        let relations = [
            rel("ENG-1", "blocks", true, "completed", ""),
            rel("ENG-2", "blocks", true, "canceled", ""),
            rel("ENG-3", "blocks", true, "started", ""),
            rel("ENG-4", "blocks", true, "duplicate", ""),
            rel("ENG-5", "blocks", true, "unstarted", ""),
            rel("ENG-6", "blocks", false, "cancelled", ""),
            rel("ENG-7", "blocks", false, "started", ""),
        ];
        let found = extract_linear_blocking_relations("ENG-10", &relations);
        assert_eq!(
            keys(&found.blocked_by),
            [
                ("ENG-3", true),
                ("ENG-5", true),
                ("ENG-1", false),
                ("ENG-2", false),
                ("ENG-4", false)
            ]
        );
        assert_eq!(keys(&found.blocks), [("ENG-7", true), ("ENG-6", false)]);
    }

    #[test]
    fn an_open_copy_replaces_a_closed_one() {
        let relations = [
            rel("eng-2", "blocks", true, "completed", "Closed copy"),
            rel("ENG-2", "blocked_by", false, "started", "Open copy"),
            rel("ENG-3", "blocks", false, "started", "First open"),
            rel("eng-3", "blocked_by", true, "completed", "Late closed"),
        ];
        let found = extract_linear_blocking_relations("ENG-10", &relations);
        let open = |identifier, title| BlockingIssue {
            identifier,
            title,
            state_name: "State",
            state_type: "started",
            is_open: true,
        };
        assert_eq!(found.blocked_by, [open("ENG-2", "Open copy")]);
        assert_eq!(found.blocks, [open("ENG-3", "First open")]);
    }
}
