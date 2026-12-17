use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

use super::{Result, validate_payload};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Schedule {
    Manual,
    Once { at_ms: u64 },
    Sleep { seconds: u64 },
    Interval { seconds: u64 },
    Episodes { count: u32 },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Condition {
    pub step: usize,
    pub path: String,
    pub equals: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Step {
    pub tool: String,
    pub arguments: Value,
    #[serde(default)]
    pub when: Option<Condition>,
    #[serde(default)]
    pub timeout_seconds: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Plan {
    pub name: String,
    pub schedule: Schedule,
    pub steps: Vec<Step>,
    #[serde(default)]
    pub wake: bool,
    #[serde(default)]
    pub confirmed: bool,
}

pub(crate) fn label(name: &str) -> Result<()> {
    if name.trim() != name
        || name.is_empty()
        || name.len() > 128
        || name.chars().any(char::is_control)
    {
        return Err("Invalid name".into());
    }
    Ok(())
}

fn check_ref(step: usize, path: &str, index: usize) -> Result<()> {
    if step >= index || (!path.is_empty() && !path.starts_with('/')) {
        return Err("Expected an earlier step and a JSON pointer".into());
    }
    Ok(())
}

fn reference(obj: &serde_json::Map<String, Value>, index: usize) -> Result<(usize, &str)> {
    let step = obj["$step"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or("Invalid result index")?;
    let path = obj
        .get("path")
        .and_then(Value::as_str)
        .ok_or("Missing result path")?;
    if obj.len() != 2 {
        return Err("Unexpected result reference fields".into());
    }
    check_ref(step, path, index)?;
    Ok((step, path))
}

fn validate_refs(value: &Value, index: usize) -> Result<()> {
    match value {
        Value::Object(obj) if obj.contains_key("$step") => {
            reference(obj, index)?;
        }
        Value::Object(obj) => {
            for item in obj.values() {
                validate_refs(item, index)?
            }
        }
        Value::Array(items) => {
            for item in items {
                validate_refs(item, index)?
            }
        }
        _ => {}
    }
    Ok(())
}

fn uses_output(value: &Value, index: usize) -> bool {
    match value {
        Value::Object(obj) => {
            obj.get("$step").and_then(Value::as_u64) == Some(index as u64)
                || obj.values().any(|item| uses_output(item, index))
        }
        Value::Array(items) => items.iter().any(|item| uses_output(item, index)),
        _ => false,
    }
}

impl Plan {
    pub(crate) fn validate(&self) -> Result<()> {
        label(&self.name)?;
        if self.wake && !matches!(self.schedule, Schedule::Once { .. }) {
            return Err("System launch requires a one-time schedule".into());
        }
        match self.schedule {
            Schedule::Interval { seconds } | Schedule::Sleep { seconds }
                if !(1..=31_536_000).contains(&seconds) =>
            {
                return Err("Invalid timer".into());
            }
            Schedule::Episodes { count } if !(1..=10000).contains(&count) => {
                return Err("Invalid episode count".into());
            }
            Schedule::Once { at_ms } if at_ms > 253402300799000 => {
                return Err("Invalid schedule date".into());
            }
            _ => {}
        }
        if !(1..=64).contains(&self.steps.len()) {
            return Err("Expected 1–64 steps".into());
        }
        for (i, step) in self.steps.iter().enumerate() {
            label(&step.tool)?;
            if !step.arguments.is_object()
                || !step
                    .tool
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                || step
                    .timeout_seconds
                    .is_some_and(|t| !(1..=86400).contains(&t))
            {
                return Err("Invalid step".into());
            }
            if let Some(c) = &step.when {
                check_ref(c.step, &c.path, i)?;
            }
            validate_refs(&step.arguments, i)?;
        }
        validate_payload(&json!(self))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Status {
    Idle,
    Scheduled,
    Running,
    Waiting,
    Failed,
    Uncertain,
    Cancelled,
    Completed,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Task {
    pub plan: Plan,
    pub status: Status,
    pub due: Option<u64>,
    pub remaining: u32,
    pub outputs: Vec<Value>,
    pub attempt: u64,
    pub registration: Option<String>,
    #[serde(default)]
    pub assistant_scope: String,
    pub reason: Option<String>,
}

impl Task {
    pub fn new(plan: Plan, now: u64) -> Self {
        let (status, due, remaining) = match plan.schedule {
            Schedule::Manual => (Status::Idle, None, 0),
            Schedule::Once { at_ms } => (Status::Scheduled, Some(at_ms), 0),
            Schedule::Sleep { seconds } | Schedule::Interval { seconds } => {
                (Status::Scheduled, Some(now + seconds * 1000), 0)
            }
            Schedule::Episodes { count } => (Status::Scheduled, None, count),
        };
        Self {
            plan,
            status,
            due,
            remaining,
            outputs: vec![],
            attempt: 0,
            registration: None,
            assistant_scope: String::new(),
            reason: None,
        }
    }

    pub fn summary(&self) -> Value {
        json!({"name":self.plan.name,"schedule":self.plan.schedule,"wake":self.registration.is_some(),
            "status":self.status,"step":if self.status==Status::Completed {self.plan.steps.len()} else {self.outputs.len()},
            "total":self.plan.steps.len(),"dueMs":self.due,"remaining":self.remaining,"reason":self.reason})
    }

    pub fn stop(&mut self, status: Status, reason: &str) {
        self.status = status;
        self.due = None;
        self.reason = Some(reason.into());
    }

    pub fn queue(&mut self, now: u64) {
        self.status = Status::Scheduled;
        self.reason = None;
        self.remaining = 0;
        self.due = Some(now);
    }

    pub fn advance(&mut self, output: Value, now: u64) {
        self.outputs.push(output);
        // Persist only results needed to resume later steps, then discard them
        // immediately after the last consumer. Preserve the step indices.
        let remaining = &self.plan.steps[self.outputs.len()..];
        for (index, value) in self.outputs.iter_mut().enumerate() {
            if !remaining.iter().any(|step| {
                step.when
                    .as_ref()
                    .is_some_and(|condition| condition.step == index)
                    || uses_output(&step.arguments, index)
            }) {
                *value = Value::Null;
            }
        }
        self.queue(now);
        if self.outputs.len() == self.plan.steps.len() {
            self.outputs.clear();
            if let Schedule::Interval { seconds } = self.plan.schedule {
                self.due = Some(now + seconds * 1000);
            } else {
                self.status = Status::Completed;
                self.due = None;
            }
        }
    }

    fn lookup(&self, index: usize, path: &str) -> Result<&Value> {
        self.outputs
            .get(index)
            .and_then(|v| v.pointer(path))
            .ok_or_else(|| "Missing earlier result".to_owned())
    }

    pub fn matches(&self, step: &Step) -> Result<bool> {
        if let Some(c) = &step.when {
            return Ok(self.lookup(c.step, &c.path)? == &c.equals);
        }
        Ok(true)
    }

    pub fn arguments(&self, step: &Step) -> Result<Value> {
        fn resolve(value: &mut Value, task: &Task, budget: &mut usize) -> Result<()> {
            match value {
                Value::Object(obj) if obj.contains_key("$step") => {
                    let (index, path) = reference(obj, task.outputs.len())?;
                    let item = task.lookup(index, path)?;
                    *budget = budget
                        .checked_sub(serde_json::to_vec(item).unwrap().len())
                        .ok_or("Result too large")?;
                    *value = item.clone();
                }
                Value::Object(obj) => {
                    for item in obj.values_mut() {
                        resolve(item, task, budget)?
                    }
                }
                Value::Array(items) => {
                    for item in items {
                        resolve(item, task, budget)?
                    }
                }
                _ => {}
            }
            Ok(())
        }
        let mut args = step.arguments.clone();
        let mut budget = 256 * 1024;
        resolve(&mut args, self, &mut budget)?;
        if !args.is_object() {
            return Err("Expected resolved object".into());
        }
        validate_payload(&args)?;
        Ok(args)
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Data {
    pub playlists: BTreeMap<String, Vec<String>>,
    pub plans: BTreeMap<String, Task>,
    pub serial: u64,
}
