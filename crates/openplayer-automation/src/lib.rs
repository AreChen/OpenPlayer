//! Per-profile scheduling. The desktop validates scope, provider, media and
//! current permissions on each dispatch. No command launches an assistant.
mod model;
#[cfg(test)]
mod tests;
mod wake;

use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub use model::{Condition, Plan, Schedule, Step};
use model::{Data, Status, Task, label};
use serde_json::{Value, json};

type Result<T> = std::result::Result<T, String>;
const MAX_FILE: usize = 8 * 1024 * 1024;
const MAX_ITEMS: usize = 128;

#[derive(Clone, Debug)]
pub struct Invocation {
    pub name: String,
    pub step: usize,
    pub tool: String,
    pub arguments: Value,
    attempt: u64,
}

pub struct Engine {
    path: PathBuf,
    data: Data,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn validate_payload(value: &Value) -> Result<()> {
    fn sensitive(v: &Value, depth: usize) -> bool {
        if depth > 48 {
            return true;
        }
        match v {
            Value::Object(map) => map.iter().any(|(key, v)| {
                matches!(
                    key.to_ascii_lowercase().replace(['_', '-'], "").as_str(),
                    "token"
                        | "secret"
                        | "password"
                        | "authorization"
                        | "apikey"
                        | "cookie"
                        | "accesstoken"
                        | "refreshtoken"
                ) || sensitive(v, depth + 1)
            }),
            Value::Array(items) => items.iter().any(|v| sensitive(v, depth + 1)),
            Value::String(s) => {
                let lower = s.to_ascii_lowercase();
                lower.contains("://")
                    && (lower.contains("token=")
                        || lower.contains("signature=")
                        || lower.contains("api_key=")
                        || lower.split_once("://").is_some_and(|(_, a)| {
                            a.split('/').next().is_some_and(|host| host.contains('@'))
                        }))
            }
            _ => false,
        }
    }
    if sensitive(value, 0)
        || serde_json::to_vec(value).map_err(|e| e.to_string())?.len() > 256 * 1024
    {
        return Err("Sensitive or oversized automation data".into());
    }
    Ok(())
}

fn load(path: &Path) -> Result<Data> {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Data::default()),
        Err(e) => return Err(e.to_string()),
    };
    let mut bytes = vec![];
    file.take(MAX_FILE as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_FILE {
        return Err("Automation store too large".into());
    }
    let data: Data = serde_json::from_slice(&bytes).map_err(|_| "Corrupt automation store")?;
    for (name, task) in &data.plans {
        task.plan.validate()?;
        if *name != task.plan.name
            || task.outputs.len() >= task.plan.steps.len()
            || !task.plan.confirmed
            || task
                .registration
                .as_ref()
                .is_some_and(|id| !task.plan.wake || !wake::valid_id(id))
        {
            return Err("Invalid stored workflow".into());
        }
    }
    Ok(data)
}

impl Engine {
    /// Opening an empty store does not create a file or register system tasks.
    pub fn open(profile: &Path) -> Result<Self> {
        let path = profile.join("automation.json");
        let data = load(&path)?;
        let mut engine = Self { path, data };
        if engine
            .data
            .plans
            .values()
            .any(|p| p.status == Status::Running)
        {
            engine.change(|data| {
                for task in data
                    .plans
                    .values_mut()
                    .filter(|t| t.status == Status::Running)
                {
                    task.stop(Status::Uncertain, "interrupted");
                }
                Ok(())
            })?;
        }
        Ok(engine)
    }

    fn change<T>(&mut self, f: impl FnOnce(&mut Data) -> Result<T>) -> Result<T> {
        let mut updated = self.data.clone();
        let result = f(&mut updated)?;
        updated.serial = updated
            .serial
            .checked_add(1)
            .ok_or("Schedule revision exhausted")?;
        let bytes = serde_json::to_vec(&updated).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_FILE {
            return Err("Automation store is full".into());
        }
        let dir = self.path.parent().ok_or("Missing profile")?;
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .read(true)
            .open(dir.join("automation.lock"))
            .map_err(|e| e.to_string())?;
        lock.try_lock().map_err(|_| "Automation store busy")?;
        if load(&self.path)?.serial != self.data.serial {
            return Err("Automation state changed, reopen the profile".into());
        }
        let mut staged = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        staged
            .write_all(&bytes)
            .and_then(|_| staged.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        wake::reconcile(&self.data, &updated)?;
        if let Err(e) = staged.persist(&self.path) {
            wake::reconcile(&updated, &self.data)?;
            return Err(e.to_string());
        }
        self.data = updated;
        Ok(result)
    }

    /// The host must obtain confirmation in the UI before setting confirmed
    /// or opting into a system launch. List omits steps, paths and outputs.
    pub fn command(&mut self, action: &str, args: Value) -> Result<Value> {
        self.command_in_scope(action, args, "")
    }

    /// The desktop supplies this grant fingerprint itself. Saved step output
    /// must never be handed to an assistant under a different set of grants.
    pub fn command_in_scope(&mut self, action: &str, args: Value, scope: &str) -> Result<Value> {
        validate_payload(&args)?;
        if action == "list" {
            let playlists = self
                .data
                .playlists
                .iter()
                .map(|(name, items)| json!({"name":name,"count":items.len()}))
                .collect::<Vec<_>>();
            let plans = self
                .data
                .plans
                .values()
                .map(Task::summary)
                .collect::<Vec<_>>();
            return Ok(json!({"playlists":playlists,"plans":plans}));
        }
        let name = args["name"].as_str().ok_or("Expected name")?.to_owned();
        label(&name)?;
        let now = now();
        match action {
            "playlist.get" => Ok(
                json!({"name":name,"items":self.data.playlists.get(&name).ok_or("Unknown playlist")?}),
            ),
            "playlist.save" => {
                let items: Vec<String> = serde_json::from_value(args["items"].clone())
                    .map_err(|_| "Expected media paths")?;
                if items.is_empty()
                    || items.len() > 1024
                    || items.iter().any(|s| {
                        s.trim().is_empty() || s.len() > 8192 || s.chars().any(char::is_control)
                    })
                {
                    return Err("Invalid playlist".into());
                }
                self.change(|d| {
                    let count = items.len();
                    d.playlists.insert(name.clone(), items);
                    if d.playlists.len() > MAX_ITEMS {
                        return Err("Too many playlists".into());
                    }
                    Ok(json!({"name":name,"count":count}))
                })
            }
            "playlist.delete" => self.change(|d| {
                d.playlists.remove(&name).ok_or("Unknown playlist")?;
                Ok(json!({"ok":true}))
            }),
            "preview" | "save" => {
                let plan: Plan = serde_json::from_value(args).map_err(|_| "Invalid plan")?;
                plan.validate()?;
                if action == "preview" {
                    return Ok(json!(plan));
                }
                if !plan.confirmed {
                    return Err("Confirmation required".into());
                }
                if self.data.plans.contains_key(&name) {
                    return Err("Choose a new name or delete the old plan".into());
                }
                let mut task = Task::new(plan, now);
                task.assistant_scope = scope.to_owned();
                if task.plan.wake {
                    if task.due.is_none_or(|due| due <= now) {
                        return Err("Expected a future launch time".into());
                    }
                    task.registration = Some(wake::id());
                }
                self.change(|d| {
                    if d.plans.len() >= MAX_ITEMS {
                        return Err("Too many plans".into());
                    }
                    let summary = task.summary();
                    d.plans.insert(name, task);
                    Ok(summary)
                })
            }
            "waiting" => {
                let t = self.data.plans.get(&name).ok_or("Unknown plan")?;
                if t.assistant_scope != scope {
                    return Err("Sharing permissions changed. Review this plan again.".into());
                }
                if t.status != Status::Waiting {
                    return Err("No assistant request".into());
                }
                let step = t.outputs.len();
                Ok(json!({"name":name,"step":step,"arguments":t.arguments(&t.plan.steps[step])?}))
            }
            _ => self.change(|d| {
                let t = d.plans.get_mut(&name).ok_or("Unknown plan")?;
                match action {
                    "delete" if t.status != Status::Running => {
                        d.plans.remove(&name);
                        return Ok(json!({"ok":true}));
                    }
                    "run" if matches!(t.status, Status::Idle | Status::Completed) => {
                        t.queue(now);
                    }
                    "cancel" if !matches!(t.status, Status::Idle | Status::Completed) => {
                        t.registration = None;
                        if matches!(t.status, Status::Running | Status::Uncertain) {
                            t.stop(Status::Uncertain, "cancelled-pending");
                        } else {
                            t.stop(Status::Cancelled, "cancelled");
                        }
                    }
                    "resume" if matches!(t.status, Status::Cancelled | Status::Failed) => {
                        t.queue(now);
                    }
                    "provide"
                        if t.status == Status::Waiting
                            && t.assistant_scope == scope
                            && t.due.is_none_or(|due| due > now) =>
                    {
                        t.advance(
                            args.get("output")
                                .ok_or("Expected assistant output")?
                                .clone(),
                            now,
                        );
                    }
                    "resolve" if t.status == Status::Uncertain && args["confirmed"] == true => {
                        // Only an explicit reconciliation can skip an interrupted effect.
                        t.advance(
                            args.get("output")
                                .ok_or("Expected confirmed result")?
                                .clone(),
                            now,
                        );
                    }
                    _ => return Err("Invalid plan action or state".into()),
                }
                Ok(t.summary())
            }),
        }
    }

    pub fn episode_finished(&mut self) -> Result<()> {
        if !self
            .data
            .plans
            .values()
            .any(|p| p.status == Status::Scheduled && p.remaining > 0)
        {
            return Ok(());
        }
        self.change(|d| {
            for t in d
                .plans
                .values_mut()
                .filter(|t| t.status == Status::Scheduled && t.remaining > 0)
            {
                t.remaining -= 1;
                if t.remaining == 0 {
                    t.queue(now());
                }
            }
            Ok(())
        })
    }

    /// None allows an idle desktop to sleep until the next local event.
    pub fn next_delay(&self) -> Option<Duration> {
        self.data
            .plans
            .values()
            .filter_map(|t| t.due)
            .min()
            .map(|due| Duration::from_millis(due.saturating_sub(now())))
    }

    pub fn poll(&mut self) -> Result<Option<Invocation>> {
        self.poll_at(now())
    }

    fn poll_at(&mut self, now: u64) -> Result<Option<Invocation>> {
        let Some(name) = self
            .data
            .plans
            .iter()
            .filter(|(_, p)| p.due.is_some_and(|due| due <= now))
            .min_by_key(|(_, p)| p.due)
            .map(|(name, _)| name.clone())
        else {
            return Ok(None);
        };
        self.change(|d| {
            let t = d.plans.get_mut(&name).unwrap();
            t.registration = None;
            match t.status {
                Status::Running => t.stop(Status::Uncertain, "timeout"),
                Status::Waiting => t.stop(Status::Failed, "assistant-timeout"),
                Status::Scheduled => {
                    let step = t.outputs.len();
                    let spec = &t.plan.steps[step];
                    match t.matches(spec) {
                        Ok(false) => t.advance(Value::Null, now),
                        Err(_) => t.stop(Status::Failed, "condition"),
                        Ok(true) => {
                            if let Ok(arguments) = t.arguments(spec) {
                                t.attempt = d
                                    .serial
                                    .checked_add(1)
                                    .ok_or("Schedule revision exhausted")?;
                                t.due = spec.timeout_seconds.map(|s| now + s * 1000);
                                if spec.tool == "assistant" {
                                    t.status = Status::Waiting;
                                } else {
                                    t.status = Status::Running;
                                    t.due.get_or_insert(now + 60_000);
                                    return Ok(Some(Invocation {
                                        name,
                                        step,
                                        tool: spec.tool.clone(),
                                        arguments,
                                        attempt: t.attempt,
                                    }));
                                }
                            } else {
                                t.stop(Status::Failed, "arguments");
                            }
                        }
                    }
                }
                _ => return Err("Invalid schedule state".into()),
            }
            Ok(None)
        })
    }

    /// Pass Err only for a confirmed failure. If a side effect might already
    /// have happened, call uncertain instead. Errors are never logged to disk.
    pub fn finish(&mut self, call: &Invocation, result: Result<Value>) -> Result<()> {
        self.complete(call, Some(result))
    }

    pub fn uncertain(&mut self, call: &Invocation) -> Result<()> {
        self.complete(call, None)
    }

    fn complete(&mut self, call: &Invocation, result: Option<Result<Value>>) -> Result<()> {
        let now = now();
        self.change(|d| {
            let t = d.plans.get_mut(&call.name).ok_or("Unknown plan")?;
            if t.status != Status::Running
                || t.attempt != call.attempt
                || t.outputs.len() != call.step
            {
                return Err("Stale workflow receipt".into());
            }
            if t.due.is_some_and(|due| due <= now) {
                t.stop(Status::Uncertain, "timeout");
            } else {
                match result {
                    Some(Ok(output)) if validate_payload(&output).is_ok() => t.advance(output, now),
                    Some(Err(_)) => t.stop(Status::Failed, "dispatch"),
                    _ => t.stop(Status::Uncertain, "check-result"),
                }
            }
            Ok(())
        })
    }
}
