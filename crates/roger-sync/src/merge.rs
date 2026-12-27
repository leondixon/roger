use serde_json::{Map, Value};

type Row = Map<String, Value>;

pub(crate) fn merge_shared(base: Option<&Row>, mine: &Row, theirs: &Row) -> Row {
    let newer = |row: &Row| {
        row.get("updated_at")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let mine_is_newer = newer(mine) > newer(theirs);
    let mut merged = theirs.clone();
    for (column, value) in mine {
        let before = base.and_then(|base| base.get(column));
        let i_changed = before != Some(value);
        let they_changed = before != theirs.get(column);
        if i_changed && (!they_changed || mine_is_newer) {
            merged.insert(column.clone(), value.clone());
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(value: Value) -> Row {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn edits_to_different_columns_are_both_kept() {
        let base = row(json!({"name": "a", "color": "red", "updated_at": "1"}));
        let mine = row(json!({"name": "b", "color": "red", "updated_at": "2"}));
        let theirs = row(json!({"name": "a", "color": "blue", "updated_at": "3"}));
        assert_eq!(
            Value::Object(merge_shared(Some(&base), &mine, &theirs)),
            json!({"name": "b", "color": "blue", "updated_at": "3"})
        );
    }

    #[test]
    fn the_newer_edit_to_the_same_column_wins_on_either_side() {
        let base = row(json!({"name": "a", "updated_at": "1"}));
        let old = row(json!({"name": "b", "updated_at": "2"}));
        let new = row(json!({"name": "c", "updated_at": "3"}));
        assert_eq!(merge_shared(Some(&base), &old, &new), new);
        assert_eq!(merge_shared(Some(&base), &new, &old), new);
    }
}
