//! The GraphQL operations `integrations::external` sends.

use super::NOT_AVAILABLE;
use axum::extract::State;
use axum::Json;
use chrono::{Duration, Utc};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

const TEAM_KEY: &str = "FRUIT";
const VIEWER: (&str, &str, &str) = ("user-robin", "Robin Reed", "robin@pixelfruit.example");
const MAYA: (&str, &str, &str) = ("user-maya", "Maya Frost", "maya@pixelfruit.example");

/// Workflow state name, Linear state type, position and colour.
const STATES: [(&str, &str, f64, &str); 5] = [
    ("Backlog", "backlog", 0.0, "#bec2c8"),
    ("Todo", "unstarted", 1.0, "#e2e2e2"),
    ("In Progress", "started", 2.0, "#f2c94c"),
    ("In Review", "started", 3.0, "#4cb782"),
    ("Done", "completed", 4.0, "#5e6ad2"),
];

struct Comment {
    author: &'static str,
    body: String,
    created_at: String,
}

struct Relation {
    id: &'static str,
    kind: &'static str,
    other: u64,
}

struct Issue {
    number: u64,
    title: String,
    description: String,
    priority: u64,
    state: &'static str,
    assignee: Option<(&'static str, &'static str, &'static str)>,
    labels: &'static [&'static str],
    updated_at: String,
    comments: Vec<Comment>,
    relations: Vec<Relation>,
    parent: Option<u64>,
    children: Vec<u64>,
}

impl Issue {
    fn id(&self) -> String {
        format!("issue-{}", self.number)
    }

    fn identifier(&self) -> String {
        format!("{TEAM_KEY}-{}", self.number)
    }

    fn priority_label(&self) -> &'static str {
        match self.priority {
            1 => "Urgent",
            2 => "High",
            3 => "Medium",
            4 => "Low",
            _ => "No priority",
        }
    }

    fn state_type(&self) -> &'static str {
        STATES
            .iter()
            .find(|state| state.0 == self.state)
            .map_or("unstarted", |state| state.1)
    }

    fn node(&self, all: &[Issue]) -> Value {
        let issue_ref = |num: u64| {
            all.iter().find(|i| i.number == num).map(|i| {
                json!({
                    "id": i.id(),
                    "identifier": i.identifier(),
                    "title": i.title,
                    "state": { "name": i.state, "type": i.state_type() }
                })
            })
        };
        let relations: Vec<Value> = self
            .relations
            .iter()
            .filter_map(|r| {
                Some(json!({
                    "id": r.id,
                    "type": r.kind,
                    "relatedIssue": issue_ref(r.other)?
                }))
            })
            .collect();
        let inverse_relations: Vec<Value> = all
            .iter()
            .flat_map(|other| {
                other.relations.iter().filter_map(|r| {
                    (r.other == self.number).then(|| {
                        json!({
                            "id": format!("inv-{}", r.id),
                            "type": r.kind,
                            "issue": issue_ref(other.number)
                        })
                    })
                })
            })
            .collect();
        let children: Vec<Value> = self
            .children
            .iter()
            .filter_map(|&num| issue_ref(num))
            .collect();
        let (_, kind, position, color) = STATES
            .iter()
            .find(|state| state.0 == self.state)
            .copied()
            .unwrap_or(STATES[1]);
        json!({
            "id": self.id(),
            "identifier": self.identifier(),
            "title": self.title,
            "description": self.description,
            "priority": self.priority,
            "priorityLabel": self.priority_label(),
            "url": format!("https://linear.app/pixelfruit/issue/{}", self.identifier()),
            "updatedAt": self.updated_at,
            "state": { "name": self.state, "type": kind, "position": position, "color": color },
            "team": { "key": TEAM_KEY },
            "assignee": self.assignee.map(|(id, name, email)| {
                json!({ "id": id, "name": name, "email": email })
            }),
            "labels": { "nodes": self.labels.iter().map(|l| json!({ "name": l })).collect::<Vec<_>>() },
            "relations": { "nodes": relations },
            "inverseRelations": { "nodes": inverse_relations },
            "parent": self.parent.and_then(issue_ref),
            "children": { "nodes": children },
            "project": {
                "id": "project-winter",
                "name": "Winter shop",
                "initiatives": { "nodes": [{ "id": "initiative-shop", "name": "Sell more fruit" }] }
            },
            "comments": { "nodes": self.comments.iter().enumerate().map(|(i, c)| json!({
                "id": format!("comment-{}-{i}", self.number),
                "body": c.body,
                "createdAt": c.created_at,
                "user": { "name": c.author }
            })).collect::<Vec<_>>() }
        })
    }

    /// Just enough of Linear's `IssueFilter` for the filters Roger builds.
    fn matches(&self, filter: &Value) -> bool {
        let Some(fields) = filter.as_object() else {
            return true;
        };
        fields.iter().all(|(field, wanted)| {
            let contains = |text: &str, clause: &Value| {
                clause["containsIgnoreCase"]
                    .as_str()
                    .is_some_and(|n| text.to_lowercase().contains(&n.to_lowercase()))
            };
            match field.as_str() {
                "and" => wanted
                    .as_array()
                    .is_some_and(|all| all.iter().all(|f| self.matches(f))),
                "or" => wanted
                    .as_array()
                    .is_some_and(|any| any.iter().any(|f| self.matches(f))),
                "team" => wanted["key"]["eqIgnoreCase"]
                    .as_str()
                    .or(wanted["key"]["eq"].as_str())
                    .is_some_and(|key| key.eq_ignore_ascii_case(TEAM_KEY)),
                "title" => contains(&self.title, wanted),
                "state" => contains(self.state, &wanted["name"]),
                "number" => {
                    wanted["eq"].as_u64().map_or(true, |n| self.number == n)
                        && wanted["gte"].as_u64().map_or(true, |n| self.number >= n)
                        && wanted["lt"].as_u64().map_or(true, |n| self.number < n)
                        && wanted["in"]
                            .as_array()
                            .map_or(true, |all| all.contains(&json!(self.number)))
                }
                _ => false,
            }
        })
    }
}

#[derive(Clone)]
pub struct Workspace {
    issues: Arc<Mutex<Vec<Issue>>>,
}

fn hours_ago(hours: i64) -> String {
    (Utc::now() - Duration::hours(hours)).to_rfc3339()
}

impl Workspace {
    pub fn seeded() -> Self {
        let issue =
            |number, title: &str, description: &str, priority, state, assignee, labels, age| {
                Issue {
                    number,
                    title: title.to_string(),
                    description: description.to_string(),
                    priority,
                    state,
                    assignee,
                    labels,
                    updated_at: hours_ago(age),
                    comments: Vec::new(),
                    relations: Vec::new(),
                    parent: None,
                    children: Vec::new(),
                }
            };
        let mut issues = vec![
            issue(
                1,
                "Discount codes at checkout",
                "Shoppers should be able to type a code such as PIXEL10 and see the total drop.",
                2,
                "In Review",
                Some(VIEWER),
                &["checkout"],
                3,
            ),
            issue(
                2,
                "Seasonal banner on the home page",
                "A winter harvest banner above the fruit grid. Keep it small on phones.",
                3,
                "In Review",
                Some(VIEWER),
                &["design"],
                6,
            ),
            issue(
                3,
                "Add the watermelon sprite",
                "A new fruit for the range, drawn in the same pixel style as the rest.",
                3,
                "In Progress",
                Some(MAYA),
                &["design"],
                9,
            ),
            issue(
                4,
                "Cart forgets items after a reload",
                "Add two mangoes, reload the page, and the cart is empty.",
                1,
                "Todo",
                Some(VIEWER),
                &["bug", "checkout"],
                20,
            ),
            issue(
                5,
                "Gift wrapping option",
                "A tick box in the cart that adds gift wrapping for a small fee.",
                4,
                "Backlog",
                None,
                &["idea"],
                40,
            ),
        ];
        issues[0].relations.push(Relation {
            id: "rel-1-blocks-2",
            kind: "blocks",
            other: 2,
        });
        issues[2].relations.push(Relation {
            id: "rel-3-related-4",
            kind: "related",
            other: 4,
        });
        issues[0].comments.push(Comment {
            author: MAYA.1,
            body: "Please make sure a wrong code says why it did not work.".to_string(),
            created_at: hours_ago(26),
        });
        issues[3].comments.push(Comment {
            author: VIEWER.1,
            body: "Happens in Safari and Chrome. We should keep the cart in local storage."
                .to_string(),
            created_at: hours_ago(21),
        });
        Self {
            issues: Arc::new(Mutex::new(issues)),
        }
    }

    pub fn reset(&self) {
        let fresh = Self::seeded();
        let next = fresh
            .issues
            .lock()
            .map(|mut g| std::mem::take(&mut *g))
            .unwrap_or_default();
        if let Ok(mut guard) = self.issues.lock() {
            *guard = next;
        }
    }
}

fn nodes<'a>(issues: impl Iterator<Item = &'a Issue>, all: &[Issue]) -> Value {
    json!({ "nodes": issues.map(|i| i.node(all)).collect::<Vec<_>>() })
}

fn find<'a>(issues: &'a mut [Issue], target: &str) -> Option<&'a mut Issue> {
    issues
        .iter_mut()
        .find(|i| i.id() == target || i.identifier().eq_ignore_ascii_case(target))
}

fn refusal(message: String) -> Json<Value> {
    Json(json!({ "errors": [{ "message": message }] }))
}

pub async fn handle(State(workspace): State<Workspace>, Json(request): Json<Value>) -> Json<Value> {
    let query = request["query"].as_str().unwrap_or_default();
    let variables = &request["variables"];
    let mut issues = workspace.issues.lock().expect("sandbox Linear lock");
    let viewer = json!({ "id": VIEWER.0, "name": VIEWER.1, "email": VIEWER.2 });
    let is = |operation: &str| query.contains(operation);

    let data = if is("query ListIssues") || is("query IssuesByIdentifier") {
        let listed = issues.iter().filter(|i| i.matches(&variables["filter"]));
        json!({ "viewer": viewer, "issues": nodes(listed, &issues) })
    } else if is("query SearchIssues") {
        let term = variables["term"]
            .as_str()
            .unwrap_or_default()
            .to_lowercase();
        let found = issues.iter().filter(|i| {
            format!("{} {} {}", i.identifier(), i.title, i.description)
                .to_lowercase()
                .contains(&term)
                && i.matches(&variables["statusFilter"])
        });
        let mut data = json!({ "viewer": viewer, "searchIssues": nodes(found, &issues) });
        for (alias, filter) in [
            ("exactIssues", "exactFilter"),
            ("filteredIssues", "filteredFilter"),
        ] {
            if let Some(filter) = variables.get(filter) {
                data[alias] = nodes(issues.iter().filter(|i| i.matches(filter)), &issues);
            }
        }
        data
    } else if is("query AssignedIssues") {
        let open = issues.iter().filter(|i| {
            i.assignee.is_some_and(|a| a.0 == VIEWER.0) && i.state_type() != "completed"
        });
        let mut connection = nodes(open, &issues);
        connection["pageInfo"] = json!({ "hasNextPage": false });
        json!({ "viewer": { "assignedIssues": connection } })
    } else if is("query AllIssues") {
        let mut connection = nodes(issues.iter().filter(|i| i.state_type() != "completed"), &issues);
        connection["pageInfo"] = json!({ "hasNextPage": false });
        json!({ "issues": connection })
    } else if is("organization { urlKey }") {
        json!({
            "organization": { "urlKey": "pixelfruit" },
            "teams": { "nodes": [{ "key": TEAM_KEY }] }
        })
    } else if is("query GetIssue") {
        let target = variables["id"].as_str().unwrap_or_default();
        let snapshot = find(&mut issues, target).map(|i| i.number);
        let node = snapshot.and_then(|num| issues.iter().find(|i| i.number == num).map(|i| i.node(&issues)));
        json!({ "issue": node })
    } else if is("mutation CreateComment") {
        let target = variables["issueId"].as_str().unwrap_or_default();
        let num = {
            let Some(issue) = find(&mut issues, target) else {
                return refusal(format!("Issue '{target}' not found"));
            };
            issue.comments.push(Comment {
                author: VIEWER.1,
                body: variables["body"].as_str().unwrap_or_default().to_string(),
                created_at: Utc::now().to_rfc3339(),
            });
            issue.updated_at = Utc::now().to_rfc3339();
            issue.number
        };
        let created = issues
            .iter()
            .find(|i| i.number == num)
            .and_then(|i| {
                i.node(&issues)["comments"]["nodes"]
                    .as_array()
                    .and_then(|all| all.last().cloned())
            });
        json!({ "commentCreate": { "success": true, "comment": created } })
    } else if is("mutation UpdateIssue") {
        let target = variables["id"].as_str().unwrap_or_default();
        let num = {
            let Some(issue) = find(&mut issues, target) else {
                return refusal(format!("Issue '{target}' not found"));
            };
            let input = &variables["input"];
            if let Some(title) = input["title"].as_str() {
                issue.title = title.to_string();
            }
            if let Some(description) = input["description"].as_str() {
                issue.description = description.to_string();
            }
            if let Some(priority) = input["priority"].as_u64() {
                issue.priority = priority;
            }
            issue.updated_at = Utc::now().to_rfc3339();
            issue.number
        };
        let node = issues.iter().find(|i| i.number == num).map(|i| i.node(&issues));
        json!({ "issueUpdate": { "success": true, "issue": node } })
    } else {
        return refusal(format!("That Linear operation is {NOT_AVAILABLE}"));
    };
    Json(json!({ "data": data }))
}
