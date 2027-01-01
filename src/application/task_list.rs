//! The plan an agent keeps for its session, as its tool calls leave it. Task
//! ids run for the whole session, so the list outlives the turn that wrote
//! it. Pure. Contract: `docs/gui.md` → *Conversation and subagents*.

use crate::domain::activity::Todo;
use serde_json::Value;

/// One session's tasks, in the agent's order.
#[derive(Debug, Clone, Default)]
pub struct TaskList {
    tasks: Vec<Task>,
}

#[derive(Debug, Clone)]
struct Task {
    /// The agent's own id; empty until `TaskCreate` answers with it.
    id: String,
    /// The call that created it, to match that answer.
    call: String,
    todo: Todo,
}

/// Whether `tool` (lowercase) keeps the plan: Claude Code's `TodoWrite` and
/// Task tools, OMP's `todo`, Hermes's `todo_list`.
pub fn is_plan_tool(tool: &str) -> bool {
    matches!(
        tool,
        "todowrite" | "todo" | "todo_list" | "taskcreate" | "taskupdate"
    )
}

impl TaskList {
    pub fn todos(&self) -> Vec<Todo> {
        self.tasks.iter().map(|t| t.todo.clone()).collect()
    }

    /// Apply a call of a plan tool; whether it says anything of the list.
    pub fn called(&mut self, tool: &str, input: &Value, call: &str) -> bool {
        match tool.to_ascii_lowercase().as_str() {
            // OMP's `todo` says its plan in the result ([`Self::answered`]).
            "todowrite" | "todo" | "todo_list" => {
                let Some(items) = input.get("todos").and_then(Value::as_array) else {
                    return false;
                };
                if input.get("merge").and_then(Value::as_bool) == Some(true) {
                    items.iter().for_each(|t| self.merge(t));
                } else {
                    self.replace(items);
                }
            }
            "taskcreate" => {
                // Claude Code empties a finished list before the next one.
                if self.tasks.iter().all(|t| t.todo.state == DONE) {
                    self.tasks.clear();
                }
                self.tasks.push(Task {
                    id: String::new(),
                    call: call.to_string(),
                    todo: Todo {
                        text: word(input, &["subject"]),
                        state: PENDING.into(),
                    },
                });
            }
            "taskupdate" => {
                let id = word(input, &["taskId"]);
                if id.is_empty() || !self.tasks.iter().any(|t| t.id == id) {
                    return false;
                }
                self.update(&id, input);
            }
            _ => return false,
        }
        true
    }

    /// What the call `call` answered; whether the list changed.
    pub fn answered(&mut self, call: &str, failed: bool, text: &str, result: &Value) -> bool {
        if let Some(phases) = result.pointer("/details/phases").and_then(Value::as_array) {
            let tasks = phases.iter().filter_map(|p| p.get("tasks")?.as_array());
            self.replace(tasks.flatten());
            return true;
        }
        let Some(at) = self
            .tasks
            .iter()
            .position(|t| !call.is_empty() && t.call == call)
        else {
            return false;
        };
        if failed {
            self.tasks.remove(at);
            return true;
        }
        self.tasks[at].id = created_id(text).unwrap_or_default().to_string();
        false
    }

    /// Claude Code writes the whole list down now and then (`task_reminder`),
    /// which settles what the calls alone do not say.
    pub fn reminded(&mut self, line: &Value) {
        let Some(a) = line.get("attachment") else {
            return;
        };
        if a.get("type").and_then(Value::as_str) != Some("task_reminder") {
            return;
        }
        if let Some(items) = a.get("content").and_then(Value::as_array) {
            self.replace(items);
        }
    }

    fn replace<'a>(&mut self, items: impl IntoIterator<Item = &'a Value>) {
        self.tasks.clear();
        self.tasks.extend(items.into_iter().filter_map(task));
    }

    fn merge(&mut self, item: &Value) {
        let id = word(item, &["id"]);
        if id.is_empty() {
            return;
        }
        if self.tasks.iter().any(|t| t.id == id) {
            self.update(&id, item);
        } else {
            self.tasks.extend(task(item));
        }
    }

    /// Change what `fields` names of the task `id`; one given up goes.
    fn update(&mut self, id: &str, fields: &Value) {
        let (text, status) = (word(fields, TEXT), word(fields, &["status"]));
        let Some(at) = self.tasks.iter().position(|t| t.id == id) else {
            return;
        };
        if given_up(&status) {
            self.tasks.remove(at);
            return;
        }
        let todo = &mut self.tasks[at].todo;
        if !text.is_empty() {
            todo.text = text;
        }
        if !status.is_empty() {
            todo.state = state(&status).into();
        }
    }
}

const TEXT: &[&str] = &["content", "text", "subject"];
const PENDING: &str = "pending";
const DONE: &str = "done";

fn task(item: &Value) -> Option<Task> {
    let status = word(item, &["status"]);
    (!given_up(&status)).then(|| Task {
        id: word(item, &["id"]),
        call: String::new(),
        todo: Todo {
            text: word(item, TEXT),
            state: state(&status).into(),
        },
    })
}

/// The first of `keys` that `v` holds as a string.
fn word(v: &Value, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|k| v.get(k).and_then(Value::as_str))
        .unwrap_or_default()
        .to_string()
}

fn state(status: &str) -> &'static str {
    match status {
        "completed" | "done" => DONE,
        "in_progress" | "in-progress" => "in-progress",
        _ => PENDING,
    }
}

fn given_up(status: &str) -> bool {
    matches!(status, "deleted" | "cancelled" | "abandoned")
}

/// The id in `Task #6 created successfully: …`.
fn created_id(text: &str) -> Option<&str> {
    let rest = text.split_once("Task #")?.1;
    rest.split_whitespace().next()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn shown(list: &TaskList) -> Vec<String> {
        let line = |t: Todo| format!("{} {}", t.state, t.text);
        list.todos().into_iter().map(line).collect()
    }

    fn create(list: &mut TaskList, call: &str, subject: &str, id: u32) {
        assert!(list.called("TaskCreate", &json!({"subject": subject}), call));
        let text = format!("Task #{id} created successfully: {subject}");
        list.answered(call, false, &text, &Value::Null);
    }

    #[test]
    fn a_task_is_found_by_the_id_its_creation_answered() {
        let mut list = TaskList::default();
        create(&mut list, "a", "One", 6);
        create(&mut list, "b", "Two", 7);
        assert!(list.called(
            "TaskUpdate",
            &json!({"taskId":"7","status":"in_progress"}),
            "c"
        ));
        assert_eq!(shown(&list), ["pending One", "in-progress Two"]);
        // No such task: a position is not an id.
        assert!(!list.called(
            "TaskUpdate",
            &json!({"taskId":"1","status":"completed"}),
            "d"
        ));
        list.called("TaskUpdate", &json!({"taskId":"6","status":"deleted"}), "e");
        list.called("TaskUpdate", &json!({"taskId":"7","subject":"Deux"}), "f");
        assert_eq!(shown(&list), ["in-progress Deux"]);
    }

    #[test]
    fn a_refused_creation_leaves_no_task() {
        let mut list = TaskList::default();
        list.called("TaskCreate", &json!({"subject":"One"}), "a");
        assert!(list.answered("a", true, "denied", &Value::Null));
        assert!(shown(&list).is_empty());
    }

    #[test]
    fn a_task_added_to_a_finished_list_starts_a_new_one() {
        let mut list = TaskList::default();
        create(&mut list, "a", "One", 1);
        list.called(
            "TaskUpdate",
            &json!({"taskId":"1","status":"completed"}),
            "b",
        );
        assert_eq!(shown(&list), ["done One"]);
        create(&mut list, "c", "Two", 2);
        assert_eq!(shown(&list), ["pending Two"]);
    }

    #[test]
    fn a_reminder_restates_the_list() {
        let mut list = TaskList::default();
        list.reminded(&json!({"attachment":{"type":"task_reminder","content":[
            {"id":"6","subject":"One","status":"in_progress"},{"id":"8","subject":"Two","status":"pending"}]}}));
        list.called(
            "TaskUpdate",
            &json!({"taskId":"8","status":"completed"}),
            "a",
        );
        assert_eq!(shown(&list), ["in-progress One", "done Two"]);
        list.reminded(&json!({"attachment":{"type":"todo","content":[]}}));
        assert_eq!(shown(&list).len(), 2);
        list.reminded(&json!({"attachment":{"type":"task_reminder","content":[]}}));
        assert!(shown(&list).is_empty());
    }

    #[test]
    fn hermes_merges_by_id_or_writes_the_whole_list() {
        let mut list = TaskList::default();
        let all = json!({"todos":[{"id":"a","content":"One","status":"pending"},{"id":"b","content":"Two","status":"cancelled"}]});
        assert!(list.called("todo_list", &all, "1"));
        let some = json!({"merge":true,"todos":[{"id":"a","status":"completed"},{"id":"c","content":"Three","status":"in_progress"}]});
        assert!(list.called("todo_list", &some, "2"));
        assert_eq!(shown(&list), ["done One", "in-progress Three"]);
        // Reading the list changes nothing.
        assert!(!list.called("todo_list", &json!({}), "3"));
    }

    #[test]
    fn omps_plan_is_read_from_its_result() {
        let mut list = TaskList::default();
        let result = json!({"details":{"phases":[
            {"name":"One","tasks":[{"content":"Read","status":"completed"}]},
            {"name":"Two","tasks":[{"content":"Write","status":"in_progress"},{"content":"Skip","status":"abandoned"}]}]}});
        assert!(list.answered("a", false, "", &result));
        assert_eq!(shown(&list), ["done Read", "in-progress Write"]);
        assert!(!list.answered("b", false, "", &json!({"details":{}})));
    }
}
