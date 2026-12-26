use roger_protocol::OrchTask;
use serde_json::{json, Value};

pub fn task(id: &str, status: &str, patch: Value) -> OrchTask {
    let mut value = json!({
        "id": id,
        "title": id,
        "status": status,
        "agent_id": "claude",
        "model": "claude-opus",
        "created_at": "2026-12-23T17:59:00Z",
        "updated_at": "2026-12-23T17:59:00Z"
    });
    merge(&mut value, patch);
    serde_json::from_value(value).expect("valid task")
}

pub fn merge(base: &mut Value, patch: Value) {
    let Value::Object(patch) = patch else { return };
    let base = base.as_object_mut().expect("object");
    base.extend(patch);
}

pub fn ids<T: std::borrow::Borrow<OrchTask>>(tasks: &[T]) -> Vec<&str> {
    tasks.iter().map(|task| task.borrow().id.as_str()).collect()
}
