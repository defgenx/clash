//! Workflow items that wait on other items, and swarms: one goal split into
//! parts that run side by side, with a last item that waits on all of them.
//! Pure. Contract: docs/workflows.md → *Queue, dependencies and swarms*.

use crate::domain::workflow::{Prerequisite, WorkflowItem, WorkflowStatus};

/// The most items one item may wait on.
pub const MAX_AFTER: usize = 20;
/// The most parts one swarm may have.
pub const MAX_SWARM_PARTS: usize = 10;

/// How far an item moves without a click, least first: `guided` (every step
/// is yours), `checks` (reviews run and are applied on their own), `auto`
/// (also starts when nothing it waits on is open, and builds a plan its
/// reviews agree on). Code is never approved for you.
pub const DRIVES: [&str; 3] = ["guided", "checks", "auto"];

/// A drive as stored: one of [`DRIVES`], or empty to follow
/// `workflows.assist`.
pub fn normalize_drive(raw: &str) -> Result<String, String> {
    let drive = raw.trim().to_ascii_lowercase();
    if drive.is_empty() || DRIVES.contains(&drive.as_str()) {
        Ok(drive)
    } else {
        Err(format!("Unknown drive '{drive}'"))
    }
}

/// An item's identifier across projects: `project/slug`.
pub fn item_key(project: &str, slug: &str) -> String {
    format!("{project}/{slug}")
}

/// `project/slug` → its two halves; `None` unless both are there, once.
pub fn split_key(key: &str) -> Option<(&str, &str)> {
    let (project, slug) = key.split_once('/')?;
    (!project.is_empty() && !slug.is_empty() && !slug.contains('/')).then_some((project, slug))
}

/// What the graph needs of one item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub key: String,
    pub title: String,
    pub status: WorkflowStatus,
    pub after: Vec<String>,
}

impl Node {
    pub fn of(item: &WorkflowItem) -> Self {
        Node {
            key: item_key(&item.project, &item.slug),
            title: title_of(item),
            status: item.meta.status,
            after: item.meta.after.clone(),
        }
    }
}

fn title_of(item: &WorkflowItem) -> String {
    if item.meta.title.trim().is_empty() {
        item.slug.clone()
    } else {
        item.meta.title.clone()
    }
}

/// The list `own` may wait on: trimmed, each key once, in the order given.
/// Refused when a key is malformed, names `own` or no item, or would close a
/// loop (an item that waits on itself through others never starts). A key
/// `own` already waits on is kept even when its item is gone, so the rest of
/// the list can still be saved.
pub fn normalize_after(own: &str, after: &[String], nodes: &[Node]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for raw in after {
        let key = raw.trim();
        if key.is_empty() || out.iter().any(|k| k == key) {
            continue;
        }
        if split_key(key).is_none() {
            return Err(format!("Not an item: '{key}' (expected project/slug)"));
        }
        if key == own {
            return Err("An item cannot wait on itself".to_string());
        }
        let held = nodes
            .iter()
            .any(|n| n.key == own && n.after.iter().any(|k| k == key));
        if !held && !nodes.iter().any(|n| n.key == key) {
            return Err(format!("No workflow item '{key}'"));
        }
        out.push(key.to_string());
    }
    if out.len() > MAX_AFTER {
        return Err(format!("An item waits on at most {MAX_AFTER} others"));
    }
    for key in &out {
        if let Some(path) = path_to(key, own, nodes) {
            let names: Vec<String> = path.iter().map(|k| name_of(k, nodes)).collect();
            return Err(format!(
                "That would be a loop: {} already waits on this item ({})",
                name_of(key, nodes),
                names.join(" → ")
            ));
        }
    }
    Ok(out)
}

fn name_of(key: &str, nodes: &[Node]) -> String {
    nodes
        .iter()
        .find(|n| n.key == key)
        .map(|n| n.title.clone())
        .unwrap_or_else(|| key.to_string())
}

/// The chain of `after` links from `from` to `to`, both included.
fn path_to(from: &str, to: &str, nodes: &[Node]) -> Option<Vec<String>> {
    let mut seen: Vec<&str> = Vec::new();
    let mut stack: Vec<Vec<String>> = vec![vec![from.to_string()]];
    while let Some(path) = stack.pop() {
        let last = path.last().expect("a path has a first key").as_str();
        if last == to {
            return Some(path);
        }
        let Some(node) = nodes.iter().find(|n| n.key == last) else {
            continue;
        };
        if seen.contains(&node.key.as_str()) {
            continue;
        }
        seen.push(node.key.as_str());
        for next in &node.after {
            let mut longer = path.clone();
            longer.push(next.clone());
            stack.push(longer);
        }
    }
    None
}

/// The items in `after` that are not done, as they stand in `nodes`.
pub fn waiting_on(after: &[String], nodes: &[Node]) -> Vec<Prerequisite> {
    after
        .iter()
        .filter_map(|key| match nodes.iter().find(|n| &n.key == key) {
            Some(n) if n.status == WorkflowStatus::Done => None,
            Some(n) => Some(Prerequisite {
                key: key.clone(),
                title: n.title.clone(),
                state: if n.status == WorkflowStatus::Abandoned {
                    "abandoned"
                } else {
                    "open"
                }
                .to_string(),
            }),
            None => Some(Prerequisite {
                key: key.clone(),
                title: key.clone(),
                state: "missing".to_string(),
            }),
        })
        .collect()
}

/// Set every open item's `waiting_on` from the whole list.
pub fn fill_waiting(items: &mut [WorkflowItem]) {
    if items.iter().all(|i| i.meta.after.is_empty()) {
        return;
    }
    let nodes: Vec<Node> = items.iter().map(Node::of).collect();
    for item in items {
        item.waiting_on = if item.meta.status.is_terminal() {
            Vec::new()
        } else {
            waiting_on(&item.meta.after, &nodes)
        };
    }
}

// ── Swarms ──────────────────────────────────────────────────────────────

/// One item of a swarm, as asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SwarmPart {
    pub title: String,
    pub description: String,
}

/// A swarm as asked for: a goal, the parts worked side by side, and an
/// optional last item that waits on every part.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SwarmSpec {
    pub goal: String,
    pub brief: String,
    pub parts: Vec<SwarmPart>,
    pub last: Option<SwarmPart>,
}

/// `spec` with its texts trimmed and its empty rows dropped, or what is
/// wrong with it: a swarm needs a goal and two to [`MAX_SWARM_PARTS`] parts,
/// each with a title of its own.
pub fn check_swarm(spec: &SwarmSpec) -> Result<SwarmSpec, String> {
    let tidy = |p: &SwarmPart| SwarmPart {
        title: p.title.split_whitespace().collect::<Vec<_>>().join(" "),
        description: p.description.trim().to_string(),
    };
    let goal = spec.goal.split_whitespace().collect::<Vec<_>>().join(" ");
    if goal.is_empty() {
        return Err("A swarm needs a goal".to_string());
    }
    let mut parts: Vec<SwarmPart> = Vec::new();
    for p in spec.parts.iter().map(tidy) {
        if p.title.is_empty() {
            if p.description.is_empty() {
                continue;
            }
            return Err("Every part needs a title".to_string());
        }
        parts.push(p);
    }
    if parts.len() < 2 {
        return Err("A swarm needs at least two parts — one part is a plain item".to_string());
    }
    if parts.len() > MAX_SWARM_PARTS {
        return Err(format!("A swarm has at most {MAX_SWARM_PARTS} parts"));
    }
    let last = spec.last.as_ref().map(tidy).filter(|p| !p.title.is_empty());
    let mut seen: Vec<String> = Vec::new();
    for p in parts.iter().chain(last.iter()) {
        let name = p.title.to_lowercase();
        if seen.contains(&name) {
            return Err(format!("Two items are named '{}'", p.title));
        }
        seen.push(name);
    }
    Ok(SwarmSpec {
        goal,
        brief: spec.brief.trim().to_string(),
        parts,
        last,
    })
}

fn goal_line(spec: &SwarmSpec, lead: &str) -> String {
    if spec.brief.is_empty() {
        format!("{lead} \"{}\".", spec.goal)
    } else {
        format!("{lead} \"{}\": {}", spec.goal, spec.brief)
    }
}

/// The description of part `index`: the goal, its own share, and the other
/// parts it must leave alone.
pub fn part_description(spec: &SwarmSpec, index: usize) -> String {
    let part = &spec.parts[index];
    let mut out = vec![goal_line(spec, "One part of the swarm")];
    out.push(if part.description.is_empty() {
        format!("This item's part: {}.", part.title)
    } else {
        format!("This item's part — {}: {}", part.title, part.description)
    });
    let others: Vec<&str> = spec
        .parts
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != index)
        .map(|(_, p)| p.title.as_str())
        .collect();
    out.push(format!(
        "The other parts are worked at the same time by their own items: {}. Keep to this part and leave theirs alone.",
        others.join("; ")
    ));
    out.join("\n\n")
}

/// The description of the last item: the goal, where each finished part's
/// documents are (`parts` is `(title, item folder)`), and what to do.
pub fn last_description(spec: &SwarmSpec, parts: &[(String, String)]) -> String {
    let last = spec.last.clone().unwrap_or_default();
    let mut out = vec![goal_line(spec, "The last step of the swarm")];
    let mut list =
        vec!["Every part is done. Read each one's plan.md and handoff.md first:".to_string()];
    for (title, path) in parts {
        list.push(format!("- {title} — {path}"));
    }
    out.push(list.join("\n"));
    out.push(if last.description.is_empty() {
        "Then bring the parts together: check that they work as one, and finish what none of them could do alone.".to_string()
    } else {
        format!("Then: {}", last.description)
    });
    out.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(key: &str, status: WorkflowStatus, after: &[&str]) -> Node {
        Node {
            key: key.to_string(),
            title: key.rsplit('/').next().unwrap().to_uppercase(),
            status,
            after: after.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn keys(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_drive_is_one_of_three_or_empty() {
        assert_eq!(normalize_drive(" Auto "), Ok("auto".to_string()));
        assert_eq!(normalize_drive(""), Ok(String::new()));
        assert!(normalize_drive("yolo").is_err());
    }

    #[test]
    fn a_key_has_exactly_two_halves() {
        assert_eq!(split_key("p/a"), Some(("p", "a")));
        assert_eq!(split_key("p"), None);
        assert_eq!(split_key("/a"), None);
        assert_eq!(split_key("p/"), None);
        assert_eq!(split_key("p/a/b"), None);
    }

    #[test]
    fn after_is_trimmed_and_each_key_kept_once() {
        let nodes = [
            node("p/a", WorkflowStatus::Draft, &[]),
            node("p/b", WorkflowStatus::Draft, &[]),
            node("p/c", WorkflowStatus::Draft, &[]),
        ];
        assert_eq!(
            normalize_after("p/c", &keys(&[" p/a ", "p/b", "p/a", ""]), &nodes),
            Ok(keys(&["p/a", "p/b"]))
        );
    }

    #[test]
    fn after_refuses_what_cannot_be_waited_on() {
        let nodes = [node("p/a", WorkflowStatus::Draft, &[])];
        let err = |after: &[&str]| normalize_after("p/a", &keys(after), &nodes).unwrap_err();
        assert!(err(&["p/a"]).contains("itself"));
        assert!(err(&["nowhere"]).contains("Not an item"));
        assert!(err(&["p/gone"]).contains("No workflow item"));
    }

    #[test]
    fn a_prerequisite_that_is_gone_can_stay_or_go() {
        // a already waits on an item that was deleted: the list still saves
        // with it, without it, and with another item beside it.
        let nodes = [
            node("p/a", WorkflowStatus::Draft, &["p/gone"]),
            node("p/b", WorkflowStatus::Draft, &[]),
        ];
        let save = |after: &[&str]| normalize_after("p/a", &keys(after), &nodes);
        assert_eq!(save(&["p/gone", "p/b"]), Ok(keys(&["p/gone", "p/b"])));
        assert_eq!(save(&["p/b"]), Ok(keys(&["p/b"])));
        assert!(save(&["p/other"]).is_err());
    }

    #[test]
    fn after_refuses_a_loop_and_names_it() {
        // c waits on b, b waits on a: a may not wait on c.
        let nodes = [
            node("p/a", WorkflowStatus::Draft, &[]),
            node("p/b", WorkflowStatus::Draft, &["p/a"]),
            node("p/c", WorkflowStatus::Draft, &["p/b"]),
        ];
        let err = normalize_after("p/a", &keys(&["p/c"]), &nodes).unwrap_err();
        assert!(err.contains("loop"), "{err}");
        assert!(err.contains("C → B → A"), "{err}");
        // A diamond is no loop.
        let nodes = [
            node("p/a", WorkflowStatus::Draft, &[]),
            node("p/b", WorkflowStatus::Draft, &["p/a"]),
            node("p/c", WorkflowStatus::Draft, &["p/a"]),
            node("p/d", WorkflowStatus::Draft, &[]),
        ];
        assert!(normalize_after("p/d", &keys(&["p/b", "p/c"]), &nodes).is_ok());
    }

    #[test]
    fn after_is_capped() {
        let nodes: Vec<Node> = (0..=MAX_AFTER + 1)
            .map(|i| node(&format!("p/i{i}"), WorkflowStatus::Draft, &[]))
            .collect();
        let all: Vec<String> = nodes[1..].iter().map(|n| n.key.clone()).collect();
        assert!(normalize_after("p/i0", &all, &nodes)
            .unwrap_err()
            .contains("at most"));
    }

    #[test]
    fn only_done_items_stop_being_waited_on() {
        let nodes = [
            node("p/a", WorkflowStatus::Done, &[]),
            node("p/b", WorkflowStatus::DiffReview, &[]),
            node("p/c", WorkflowStatus::Abandoned, &[]),
        ];
        let w = waiting_on(&keys(&["p/a", "p/b", "p/c", "p/gone"]), &nodes);
        let states: Vec<(&str, &str)> = w
            .iter()
            .map(|p| (p.key.as_str(), p.state.as_str()))
            .collect();
        assert_eq!(
            states,
            vec![("p/b", "open"), ("p/c", "abandoned"), ("p/gone", "missing")]
        );
        assert_eq!(w[0].title, "B");
    }

    fn spec() -> SwarmSpec {
        SwarmSpec {
            goal: " Audit   logs ".into(),
            brief: " Record who changed what. ".into(),
            parts: vec![
                SwarmPart {
                    title: "API".into(),
                    description: "the endpoints".into(),
                },
                SwarmPart {
                    title: " Admin  screen ".into(),
                    description: String::new(),
                },
                SwarmPart::default(),
            ],
            last: Some(SwarmPart {
                title: "Wire up".into(),
                description: String::new(),
            }),
        }
    }

    #[test]
    fn a_swarm_is_tidied() {
        let s = check_swarm(&spec()).unwrap();
        assert_eq!(s.goal, "Audit logs");
        assert_eq!(s.brief, "Record who changed what.");
        let titles: Vec<&str> = s.parts.iter().map(|p| p.title.as_str()).collect();
        assert_eq!(titles, vec!["API", "Admin screen"]);
        assert_eq!(s.last.unwrap().title, "Wire up");
    }

    #[test]
    fn a_swarm_says_what_is_wrong_with_it() {
        let mut s = spec();
        s.goal = "  ".into();
        assert!(check_swarm(&s).unwrap_err().contains("goal"));

        let mut s = spec();
        s.parts.truncate(1);
        assert!(check_swarm(&s).unwrap_err().contains("two parts"));

        let mut s = spec();
        s.parts[1].title = "api".into();
        assert!(check_swarm(&s).unwrap_err().contains("named"));

        let mut s = spec();
        s.last = Some(SwarmPart {
            title: "API".into(),
            description: String::new(),
        });
        assert!(check_swarm(&s).unwrap_err().contains("named"));

        let mut s = spec();
        s.parts[2].description = "no title".into();
        assert!(check_swarm(&s).unwrap_err().contains("title"));

        let mut s = spec();
        s.parts = (0..=MAX_SWARM_PARTS)
            .map(|i| SwarmPart {
                title: format!("p{i}"),
                description: String::new(),
            })
            .collect();
        assert!(check_swarm(&s).unwrap_err().contains("at most"));
    }

    #[test]
    fn a_swarm_without_a_last_title_has_no_last_item() {
        let mut s = spec();
        s.last = Some(SwarmPart {
            title: " ".into(),
            description: "x".into(),
        });
        assert_eq!(check_swarm(&s).unwrap().last, None);
    }

    #[test]
    fn a_part_knows_the_goal_its_share_and_the_others() {
        let s = check_swarm(&spec()).unwrap();
        let d = part_description(&s, 0);
        assert!(d.starts_with("One part of the swarm \"Audit logs\": Record who changed what."));
        assert!(d.contains("This item's part — API: the endpoints"));
        assert!(d.contains("their own items: Admin screen."));
        let d = part_description(&s, 1);
        assert!(d.contains("This item's part: Admin screen."));
        assert!(d.contains("their own items: API."));
    }

    #[test]
    fn the_last_item_is_told_where_each_part_is() {
        let s = check_swarm(&spec()).unwrap();
        let d = last_description(
            &s,
            &[
                ("API".into(), "/w/p/api".into()),
                ("Admin screen".into(), "/w/p/admin".into()),
            ],
        );
        assert!(d.starts_with("The last step of the swarm \"Audit logs\""));
        assert!(d.contains("- API — /w/p/api\n- Admin screen — /w/p/admin"));
        assert!(d.contains("bring the parts together"));
        let mut s = s;
        s.last.as_mut().unwrap().description = "run the end-to-end suite".into();
        assert!(last_description(&s, &[]).ends_with("Then: run the end-to-end suite"));
    }
}
