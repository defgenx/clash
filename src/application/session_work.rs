//! Whether a Claude Code session still has work in flight, read from its
//! transcript: a turn not over yet, or a background job (a shell, a subagent,
//! a monitor) started and not reported finished. Pure: lines go in one at a
//! time (`Work::feed`), so a reader can feed only what was appended.
//! Used by the keeper engine before it stashes a session (docs/keepers.md →
//! *Sleep*).

use std::collections::BTreeMap;

use serde_json::Value;

/// A background job the session started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// The tool call that started it.
    pub call: String,
    /// The id Claude Code gives it (`backgroundTaskId`, `agentId`, …).
    pub task: String,
    /// Bash, Agent, Monitor…
    pub tool: String,
    /// When it was started, epoch ms.
    pub at: i64,
}

/// What a transcript says about the work in flight.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Work {
    /// A turn is in flight: a prompt or tool result the agent has not
    /// answered with a final stop.
    pub turn_open: bool,
    /// The latest stamp read, epoch ms.
    pub last_at: i64,
    jobs: BTreeMap<String, Job>,
    /// Tool calls by id, for the results that name them.
    calls: BTreeMap<String, (String, String)>,
}

/// The statuses a `<task-notification>` closes a job with.
const DONE: [&str; 4] = ["completed", "failed", "killed", "stopped"];

impl Work {
    /// Read one transcript line.
    pub fn feed(&mut self, line: &str) {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return;
        };
        if v.get("isSidechain").and_then(Value::as_bool) == Some(true) {
            return;
        }
        if let Some(at) = stamp(&v) {
            self.last_at = self.last_at.max(at);
        }
        let at = stamp(&v).unwrap_or(self.last_at);
        match v.get("type").and_then(Value::as_str).unwrap_or("") {
            "queue-operation" => {
                if let Some(text) = v.get("content").and_then(Value::as_str) {
                    self.notifications(text);
                }
            }
            "attachment" => {
                if let Some(text) = v.pointer("/attachment/prompt").and_then(Value::as_str) {
                    self.notifications(text);
                }
            }
            "user" => self.user(&v, at),
            "assistant" => self.assistant(&v),
            _ => {}
        }
    }

    /// The background jobs still running that were started at or after
    /// `since` (epoch ms): the current process's, since an earlier one's
    /// died with it.
    pub fn running(&self, since: i64) -> Vec<&Job> {
        self.jobs.values().filter(|j| j.at >= since).collect()
    }

    fn user(&mut self, v: &Value, at: i64) {
        if v.get("isMeta").and_then(Value::as_bool) == Some(true) {
            return;
        }
        let content = v.pointer("/message/content").unwrap_or(&Value::Null);
        let mut results = false;
        for it in content.as_array().into_iter().flatten() {
            if it.get("type").and_then(Value::as_str) != Some("tool_result") {
                continue;
            }
            results = true;
            let call = it.get("tool_use_id").and_then(Value::as_str).unwrap_or("");
            let failed = it.get("is_error").and_then(Value::as_bool) == Some(true);
            self.result(call, failed, v.get("toolUseResult"), at);
        }
        if results {
            self.turn_open = true;
            return;
        }
        let text = text_of(content);
        if text.contains("<task-notification>") {
            self.notifications(&text);
        }
        if text.trim_start().starts_with("[Request interrupted") {
            self.turn_open = false;
        } else if !text.trim().is_empty() {
            self.turn_open = true;
        }
    }

    fn assistant(&mut self, v: &Value) {
        if v.get("isApiErrorMessage").and_then(Value::as_bool) == Some(true) {
            self.turn_open = false;
            return;
        }
        let Some(msg) = v.get("message") else {
            return;
        };
        for it in msg
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if it.get("type").and_then(Value::as_str) != Some("tool_use") {
                continue;
            }
            let id = it.get("id").and_then(Value::as_str).unwrap_or("");
            let name = it.get("name").and_then(Value::as_str).unwrap_or("");
            let input = it.get("input").unwrap_or(&Value::Null);
            // A stop names the job it stops.
            let target = ["task_id", "shell_id", "bash_id"]
                .iter()
                .find_map(|k| input.get(k).and_then(Value::as_str))
                .unwrap_or("");
            if !id.is_empty() {
                self.calls
                    .insert(id.to_string(), (name.to_string(), target.to_string()));
            }
        }
        let stop = msg.get("stop_reason").and_then(Value::as_str).unwrap_or("");
        self.turn_open = !matches!(
            stop,
            "end_turn" | "stop_sequence" | "max_tokens" | "refusal"
        );
    }

    /// A tool call's result: it may have started a job in the background,
    /// or stopped one.
    fn result(&mut self, call: &str, failed: bool, meta: Option<&Value>, at: i64) {
        let (tool, target) = self.calls.remove(call).unwrap_or_default();
        if failed {
            return;
        }
        let meta = meta.unwrap_or(&Value::Null);
        let s = |k: &str| meta.get(k).and_then(Value::as_str).unwrap_or("");
        let task = if !s("backgroundTaskId").is_empty() {
            s("backgroundTaskId")
        } else if s("status") == "async_launched" {
            s("agentId")
        } else if tool == "Monitor" {
            ["taskId", "task_id", "monitorId", "id"]
                .iter()
                .map(|k| s(k))
                .find(|t| !t.is_empty())
                .unwrap_or("")
        } else {
            ""
        };
        if !task.is_empty() || tool == "Monitor" {
            self.jobs.insert(
                call.to_string(),
                Job {
                    call: call.to_string(),
                    task: task.to_string(),
                    tool,
                    at,
                },
            );
        } else if !target.is_empty() {
            self.jobs.retain(|_, j| j.task != target);
        }
    }

    /// Every `<task-notification>` in `text` that reports a job over.
    fn notifications(&mut self, text: &str) {
        for block in text.split("<task-notification>").skip(1) {
            let status = tag(block, "status");
            if !DONE.contains(&status) {
                continue;
            }
            let call = tag(block, "tool-use-id");
            let task = tag(block, "task-id");
            self.jobs.retain(|k, j| {
                !((!call.is_empty() && k == call) || (!task.is_empty() && j.task == task))
            });
        }
    }
}

/// The text of `<name>…</name>` in `block`, trimmed; `""` when absent.
fn tag<'a>(block: &'a str, name: &str) -> &'a str {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    block
        .split_once(&open)
        .and_then(|(_, rest)| rest.split_once(&close))
        .map(|(inner, _)| inner.trim())
        .unwrap_or("")
}

fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .filter_map(|it| it.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn stamp(v: &Value) -> Option<i64> {
    let s = v.get("timestamp").and_then(Value::as_str)?;
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.timestamp_millis())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(lines: &[Value]) -> Work {
        let mut w = Work::default();
        for l in lines {
            w.feed(&l.to_string());
        }
        w
    }
    fn prompt(at: &str, text: &str) -> Value {
        json!({"type":"user","timestamp":at,"message":{"role":"user","content":text}})
    }
    fn call(at: &str, id: &str, name: &str, input: Value) -> Value {
        json!({"type":"assistant","timestamp":at,"message":{"role":"assistant","stop_reason":"tool_use",
            "content":[{"type":"tool_use","id":id,"name":name,"input":input}]}})
    }
    fn result(at: &str, id: &str, meta: Value) -> Value {
        json!({"type":"user","timestamp":at,"toolUseResult":meta,
            "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":id,"content":"ok"}]}})
    }
    fn say(at: &str, stop: &str) -> Value {
        json!({"type":"assistant","timestamp":at,"message":{"role":"assistant","stop_reason":stop,
            "content":[{"type":"text","text":"Done."}]}})
    }
    fn notice(at: &str, call: &str, task: &str, status: &str) -> Value {
        json!({"type":"queue-operation","operation":"enqueue","timestamp":at,"content":
            format!("<task-notification>\n<task-id>{task}</task-id>\n<tool-use-id>{call}</tool-use-id>\n<status>{status}</status>\n</task-notification>")})
    }
    const T: i64 = 1_796_378_400_000; // 2026-12-04T10:00:00Z

    #[test]
    fn a_turn_is_open_until_a_final_stop() {
        let mut lines = vec![prompt("2026-12-04T10:00:00Z", "Review it")];
        assert!(read(&lines).turn_open);
        lines.push(call(
            "2026-12-04T10:00:01Z",
            "a",
            "Read",
            json!({"file_path":"x"}),
        ));
        lines.push(result("2026-12-04T10:00:02Z", "a", json!({})));
        assert!(read(&lines).turn_open, "a tool result is answered next");
        lines.push(say("2026-12-04T10:00:03Z", "end_turn"));
        let w = read(&lines);
        assert!(!w.turn_open);
        assert_eq!(w.last_at, T + 3000);
        assert!(w.running(0).is_empty());
        // An interruption ends it too, and a sidechain line says nothing.
        let mut cut = vec![prompt("2026-12-04T10:00:00Z", "go")];
        cut.push(json!({"type":"user","isSidechain":true,"timestamp":"2026-12-04T10:00:01Z","message":{"role":"user","content":"sub"}}));
        cut.push(prompt(
            "2026-12-04T10:00:02Z",
            "[Request interrupted by user]",
        ));
        assert!(!read(&cut).turn_open);
    }

    #[test]
    fn background_jobs_run_until_their_notification_says_they_ended() {
        let lines = vec![
            prompt("2026-12-04T10:00:00Z", "Start the server and look around"),
            call(
                "2026-12-04T10:00:01Z",
                "s1",
                "Bash",
                json!({"command":"npm run dev","run_in_background":true}),
            ),
            result(
                "2026-12-04T10:00:02Z",
                "s1",
                json!({"backgroundTaskId":"b3lv"}),
            ),
            call(
                "2026-12-04T10:00:03Z",
                "a1",
                "Agent",
                json!({"description":"Look","run_in_background":true}),
            ),
            result(
                "2026-12-04T10:00:04Z",
                "a1",
                json!({"status":"async_launched","agentId":"a78f"}),
            ),
            call(
                "2026-12-04T10:00:05Z",
                "m1",
                "Monitor",
                json!({"command":"tail -f log"}),
            ),
            result("2026-12-04T10:00:06Z", "m1", json!({"taskId":"m1-task"})),
            call(
                "2026-12-04T10:00:07Z",
                "r1",
                "Read",
                json!({"file_path":"x"}),
            ),
            result("2026-12-04T10:00:08Z", "r1", json!({})),
            say("2026-12-04T10:00:09Z", "end_turn"),
        ];
        let w = read(&lines);
        assert!(!w.turn_open, "the turn is over");
        let mut tools: Vec<&str> = w.running(0).iter().map(|j| j.tool.as_str()).collect();
        tools.sort_unstable();
        assert_eq!(tools, ["Agent", "Bash", "Monitor"]);

        // The agent's notification, by its tool call; the shell's, by its task id
        // in a queued command; a progress note ends nothing.
        let mut more = lines.clone();
        more.push(notice("2026-12-04T10:01:00Z", "a1", "a78f", "completed"));
        more.push(json!({"type":"attachment","timestamp":"2026-12-04T10:01:01Z","attachment":{"type":"queued_command",
            "prompt":"<task-notification>\n<task-id>b3lv</task-id>\n<status>failed</status>\n</task-notification>"}}));
        more.push(notice("2026-12-04T10:01:02Z", "m1", "", "running"));
        let w = read(&more);
        assert_eq!(
            w.running(0)
                .iter()
                .map(|j| j.call.as_str())
                .collect::<Vec<_>>(),
            ["m1"]
        );

        // A stop call ends the job it names; a failed launch starts none.
        more.push(call(
            "2026-12-04T10:02:00Z",
            "k1",
            "TaskStop",
            json!({"task_id":"m1-task"}),
        ));
        more.push(result("2026-12-04T10:02:01Z", "k1", json!({})));
        assert!(read(&more).running(0).is_empty());
        let mut failed = read(&[call(
            "2026-12-04T10:00:00Z",
            "s2",
            "Bash",
            json!({"run_in_background":true}),
        )]);
        failed.feed(&json!({"type":"user","timestamp":"2026-12-04T10:00:01Z","toolUseResult":{"backgroundTaskId":"x"},
            "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"s2","is_error":true,"content":"no"}]}}).to_string());
        assert!(failed.running(0).is_empty());
    }

    #[test]
    fn a_job_from_an_earlier_process_is_not_running() {
        let w = read(&[
            call(
                "2026-12-04T10:00:01Z",
                "s1",
                "Bash",
                json!({"run_in_background":true}),
            ),
            result(
                "2026-12-04T10:00:02Z",
                "s1",
                json!({"backgroundTaskId":"b1"}),
            ),
        ]);
        assert_eq!(w.running(T).len(), 1);
        assert!(
            w.running(T + 60_000).is_empty(),
            "started before this process"
        );
    }

    #[test]
    fn a_notification_in_a_prompt_closes_its_job_and_opens_a_turn() {
        let mut w = read(&[
            call(
                "2026-12-04T10:00:01Z",
                "s1",
                "Bash",
                json!({"run_in_background":true}),
            ),
            result(
                "2026-12-04T10:00:02Z",
                "s1",
                json!({"backgroundTaskId":"b1"}),
            ),
            say("2026-12-04T10:00:03Z", "end_turn"),
        ]);
        w.feed(&prompt("2026-12-04T10:05:00Z", "<task-notification>\n<task-id>b1</task-id>\n<status>completed</status>\n</task-notification>").to_string());
        assert!(w.running(0).is_empty());
        assert!(w.turn_open, "Claude Code answers the notification");
    }
}
