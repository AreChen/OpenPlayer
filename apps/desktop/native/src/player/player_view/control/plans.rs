use super::super::quick_open::address::{AddressInput, input_field};
use super::*;
use crate::player::widgets::{command, heading, item_id, text_button};
use gpui::{Div, Entity, Task, div, prelude::*, px};
use openplayer_automation::Engine;
use openplayer_control::Reply;
use std::time::Duration;

pub(in crate::player::player_view) struct Plans {
    engine: Option<Engine>,
    summary: Value,
    pending: Option<Value>,
    error: Option<String>,
    timer: Option<Task<()>>,
    active: BTreeMap<String, Arc<AtomicBool>>,
    title: Entity<AddressInput>,
    minutes: Entity<AddressInput>,
    custom: Entity<AddressInput>,
}

impl Plans {
    pub(in crate::player::player_view) fn new(
        profile: &Path,
        cx: &mut Context<PlayerView>,
    ) -> Self {
        let (engine, error) = match Engine::open(profile) {
            Ok(e) => (Some(e), None),
            Err(e) => (None, Some(e)),
        };
        let mut plans = Self {
            engine,
            error,
            summary: Value::Null,
            pending: None,
            timer: None,
            active: BTreeMap::new(),
            title: cx.new(|cx| AddressInput::new(String::new(), cx)),
            minutes: cx.new(|cx| AddressInput::new("30".into(), cx)),
            custom: cx.new(|cx| AddressInput::new(String::new(), cx)),
        };
        plans.refresh();
        plans
    }
    fn refresh(&mut self) {
        if let Some(engine) = self.engine.as_mut()
            && let Ok(data) = engine.command("list", Value::Null)
        {
            for plan in data["plans"].as_array().into_iter().flatten() {
                if plan["status"] != "running"
                    && let Some(name) = plan["name"].as_str()
                    && let Some(cancel) = self.active.remove(name)
                {
                    cancel.store(true, Ordering::Release)
                }
            }
            self.summary = data;
        }
    }
}
pub(super) fn tools(list: &mut Vec<Value>) {
    use super::tools::tool;
    list.push(tool("automation","Manage local playlists and workflows. list, playlist.save/get/play/delete, preview, save (requires in-app review), run, cancel, resume, delete, waiting, provide. Plans: {name, schedule:{kind:manual|once|sleep|interval|episodes,atMs?|seconds?|count?}, steps:[{tool,arguments,when?:{step,path,equals},timeoutSeconds?}]}. Use {\"$step\":0,\"path\":\"/streams\"} for prior output. Tool assistant waits for provide. No credentials.",json!({"action":{"enum":["list","playlist.save","playlist.get","playlist.play","playlist.delete","preview","save","run","cancel","resume","delete","waiting","provide"]},"args":{"type":"object"}}),&["action","args"]));
}

impl PlayerView {
    pub(in crate::player::player_view) fn schedule_plan(&mut self, cx: &mut Context<Self>) {
        self.plans.timer = None;
        self.plans.refresh();
        let Some(delay) = self.plans.engine.as_ref().and_then(Engine::next_delay) else {
            return;
        };
        // Recheck wall time after suspend. No timer when there is no pending work.
        self.plans.timer = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(delay.clamp(Duration::from_millis(10), Duration::from_secs(60)))
                .await;
            let _ = view.update(cx, |view, cx| view.poll_plan(cx));
        }));
    }
    pub(in crate::player::player_view) fn episode_finished(&mut self, cx: &mut Context<Self>) {
        if let Some(engine) = &mut self.plans.engine
            && let Err(e) = engine.episode_finished()
        {
            self.plans.error = Some(e)
        }
        self.schedule_plan(cx)
    }
    fn poll_plan(&mut self, cx: &mut Context<Self>) {
        let Some(engine) = self.plans.engine.as_mut() else {
            return;
        };
        let call = match engine.poll() {
            Ok(Some(call)) => call,
            Ok(None) => {
                self.schedule_plan(cx);
                cx.notify();
                return;
            }
            Err(e) => {
                self.plans.error = Some(e);
                cx.notify();
                return;
            }
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.plans.active.insert(call.name.clone(), cancel.clone());
        let mut args = call.arguments.clone();
        let tool = call.tool.as_str();
        let quit = tool == "exit";
        let task = if self.controller.control_blocked() {
            Task::ready(Err("Private playback".into()))
        } else if super::extensions::handles(tool) {
            self.invoke_tool(tool, args, false, cancel.clone(), cx)
        } else if media::is_background(tool) {
            let policy = self.control.policy.clone();
            let name = tool.to_owned();
            self.control.jobs.push(Arc::downgrade(&cancel));
            cx.background_executor().spawn(async move {
                media::run(&policy, &name, args, &|| cancel.load(Ordering::Acquire))
            })
        } else if tool == "playlist.play" {
            Task::ready(self.play_saved(args, cx))
        } else if quit {
            Task::ready(Ok(json!({"ok":true})))
        } else {
            if matches!(tool, "playback" | "track_select") && args.get("mediaGeneration").is_none()
            {
                args["mediaGeneration"] = json!(self.controller.media_generation());
            }
            Task::ready(self.control_command(tool, args, cx))
        };
        self.schedule_plan(cx);
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                let Some(engine) = view.plans.engine.as_mut() else {
                    return;
                };
                let succeeded = result.is_ok();
                if let Err(e) = &result {
                    view.plans.error = Some(format!("{} · {} · {e}", call.name, call.step + 1))
                }
                // A cancelled export or a lost response may have committed its
                // effect already. Require reconciliation rather than replay.
                let uncertain = matches!(
                    result.as_ref().err().map(String::as_str),
                    Some(
                        "Permission changed"
                            | "Window closed"
                            | "Export failed or cancelled"
                            | "Cancelled"
                    )
                );
                let receipt = if uncertain {
                    engine.uncertain(&call)
                } else {
                    engine.finish(&call, result)
                };
                if let Err(error) = receipt {
                    view.plans.error = Some(error);
                } else if quit && succeeded {
                    cx.quit();
                }
                view.schedule_plan(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn play_saved(&mut self, args: Value, cx: &mut Context<Self>) -> Reply {
        let data = self
            .plans
            .engine
            .as_mut()
            .ok_or("Automation unavailable")?
            .command("playlist.get", args)?;
        self.control_command("queue_open", json!({"paths":data["items"]}), cx)
    }
    pub(super) fn plan_call(
        &mut self,
        action: &str,
        mut args: Value,
        remote: bool,
        cx: &mut Context<Self>,
    ) -> Reply {
        if !args.is_object() {
            return Err("Expected arguments".into());
        }
        if action == "playlist.play" {
            return self.play_saved(args, cx);
        }
        let scope = if matches!(action, "waiting" | "provide" | "confirm" | "wake") {
            use sha2::{Digest, Sha256};
            let policy = &self.control.policy;
            let active = self
                .control_plugins()
                .into_iter()
                .filter(|(id, key, _)| policy.plugins.get(id) == Some(key))
                .map(|(id, key, _)| (id, key))
                .collect::<BTreeMap<_, _>>();
            hex::encode(Sha256::digest(
                json!([policy.roots, policy.scopes, policy.providers, active]).to_string(),
            ))
        } else {
            String::new()
        };
        let engine = self.plans.engine.as_mut().ok_or("Automation unavailable")?;
        if action == "playlist.save" {
            let items = args["items"]
                .as_array()
                .filter(|a| a.len() <= 256)
                .ok_or("Invalid playlist")?;
            for item in items {
                self.control
                    .policy
                    .path(item.as_str().ok_or("Invalid file")?, false)?;
            }
        }
        if remote && matches!(action, "resolve" | "confirm" | "wake") {
            return Err("Confirm in OpenPlayer".into());
        }
        if action == "save" {
            if self.plans.pending.is_some() {
                return Err("A plan already awaits confirmation".into());
            }
            args["confirmed"] = json!(false);
            args["wake"] = json!(false);
            let draft = engine.command("preview", args)?;
            self.plans.pending = Some(draft);
            self.send("settingsSection", json!("automation"), cx);
            return Ok(json!({"status":"pendingConfirmation"}));
        }
        let result = if matches!(action, "confirm" | "wake") {
            let mut plan = self.plans.pending.clone().ok_or("No pending plan")?;
            plan["confirmed"] = json!(true);
            plan["wake"] = json!(action == "wake");
            let saved = engine.command_in_scope("save", plan, &scope)?;
            self.plans.pending = None;
            saved
        } else {
            engine.command_in_scope(action, args, &scope)?
        };
        if action == "playlist.get" && remote {
            for item in result["items"].as_array().into_iter().flatten() {
                self.control
                    .policy
                    .path(item.as_str().ok_or("Invalid file")?, false)?;
            }
        }
        if !matches!(action, "list" | "preview" | "playlist.get" | "waiting") {
            self.schedule_plan(cx);
            cx.notify();
        }
        Ok(result)
    }

    pub(in crate::player::player_view) fn plan_ui(&mut self, args: Value, cx: &mut Context<Self>) {
        self.plans.error = None;
        let action = args[0].as_str().unwrap_or_default();
        let name = self.plans.title.read(cx).text().trim().to_owned();
        let number = self
            .plans
            .minutes
            .read(cx)
            .text()
            .trim()
            .parse::<u64>()
            .unwrap_or_default();
        let make =
            |schedule: Value, step: Value| json!({"name":name,"schedule":schedule,"steps":[step]});
        let command = match action {
            "dismiss" => {
                self.plans.pending = None;
                cx.notify();
                return;
            }
            "import" => (
                "save",
                serde_json::from_str(self.plans.custom.read(cx).text()).unwrap_or(Value::Null),
            ),
            "playlist" => (
                "playlist.save",
                json!({"name":name,"items":self.controller.queue_paths()}),
            ),
            "sleep" => (
                "save",
                make(
                    json!({"kind":"sleep","seconds":number.saturating_mul(60)}),
                    json!({"tool":"playback","arguments":{"action":"stop"}}),
                ),
            ),
            "episodes" => (
                "save",
                make(
                    json!({"kind":"episodes","count":number}),
                    json!({"tool":"exit","arguments":{}}),
                ),
            ),
            "later" => (
                "save",
                make(
                    json!({"kind":"sleep","seconds":number.saturating_mul(60)}),
                    json!({"tool":"playlist.play","arguments":{"name":args[1]}}),
                ),
            ),
            "resolve" => (
                "resolve",
                json!({"name":args[1],"confirmed":true,"output":{"ok":true}}),
            ),
            _ => (action, json!({"name":args[1]})),
        };
        if let Err(e) = self.plan_call(command.0, command.1, false, cx) {
            self.plans.error = Some(e)
        }
        cx.notify();
    }
}

impl PlayerView {
    pub(in crate::player) fn plan_settings(&self, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let t = |key: &str| self.ui.label(&format!("settings.automation.{key}"));
        let timing = |plan: &Value| {
            let schedule = &plan["schedule"];
            let kind = schedule["kind"].as_str().unwrap_or("manual");
            let label = t(&format!("schedule_{kind}"));
            match kind {
                "once" => schedule["atMs"]
                    .as_i64()
                    .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
                    .map(|ts| {
                        format!(
                            "{label} {}",
                            ts.to_zoned_datetime(jiff::tz::TimeZone::system())
                                .strftime("%Y-%m-%d %H:%M:%S %:z")
                        )
                    })
                    .unwrap_or_else(|| schedule.to_string()),
                "sleep" | "interval" => {
                    let s = schedule["seconds"].as_u64().unwrap_or_default();
                    format!("{label} {:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
                }
                "episodes" => format!("{label} {}", schedule["count"]),
                _ => label.to_string(),
            }
        };
        let row = || div().flex().items_center().flex_wrap().gap_2();
        let card = || {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded(px(12.))
                .bg(p.strong)
                .border_1()
                .border_color(p.line)
        };
        let button = |action: &str, name: &str, primary: bool| {
            command(
                text_button(
                    item_id(action, name),
                    t(&action.replace('.', "_")),
                    p,
                    primary,
                ),
                "planAction",
                json!([action, name]),
                true,
                cx,
            )
        };
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(heading(t("title"), p))
            .when_some(self.plans.error.clone(), |panel, e| {
                panel.child(div().text_color(p.danger).child(e))
            });
        if let Some(plan) = &self.plans.pending {
            let mut draft = card()
                .child(heading(t("review"), p))
                .child(plan["name"].as_str().unwrap_or_default().to_owned())
                .child(div().text_color(p.muted).child(timing(plan)));
            for (i, step) in plan["steps"].as_array().into_iter().flatten().enumerate() {
                draft = draft
                    .child(div().text_size(px(13.)).child(format!(
                        "{}. {}   {}",
                        i + 1,
                        step["tool"].as_str().unwrap_or_default(),
                        step["arguments"]
                    )))
                    .when(!step["when"].is_null(), |el| {
                        el.child(div().text_color(p.muted).child(step["when"].to_string()))
                    });
            }
            panel = panel.child(
                draft.child(
                    row()
                        .child(button("confirm", "", true))
                        .when(plan["schedule"]["kind"] == "once", |el| {
                            el.child(button("wake", "", false))
                        })
                        .child(button("dismiss", "", false)),
                ),
            );
        }
        panel = panel.child(
            card()
                .child(heading(t("new"), p))
                .child(input_field(&self.plans.title, Some(t("name")), p, cx))
                .child(
                    row()
                        .child(div().w(px(94.)).child(input_field(
                            &self.plans.minutes,
                            None,
                            p,
                            cx,
                        )))
                        .child(t("units")),
                )
                .child(
                    row()
                        .child(button("sleep", "", false))
                        .child(button("episodes", "", false))
                        .child(button("playlist", "", false)),
                )
                .child(div().text_color(p.muted).child(t("hint"))),
        );
        for entry in self.plans.summary["playlists"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let name = entry["name"].as_str().unwrap_or_default();
            panel = panel.child(
                card()
                    .child(heading(format!("{name} · {}", entry["count"]), p))
                    .child(
                        row()
                            .child(button("playlist.play", name, true))
                            .child(button("later", name, false))
                            .child(button("playlist.delete", name, false)),
                    ),
            );
        }
        for plan in self.plans.summary["plans"].as_array().into_iter().flatten() {
            let name = plan["name"].as_str().unwrap_or_default();
            let status = plan["status"].as_str().unwrap_or_default();
            let mut controls = row();
            for key in match status {
                "idle" | "completed" => vec!["run", "delete"],
                "cancelled" | "failed" => vec!["resume", "delete"],
                "uncertain" => vec!["resolve", "delete"],
                "running" => vec!["cancel"],
                _ => vec!["cancel", "delete"],
            } {
                controls = controls.child(button(key, name, false))
            }
            let mut description = format!("{}   {} / {}", t(status), plan["step"], plan["total"]);
            if let Some(reason) = plan["reason"].as_str() {
                description.push_str(&format!(" · {reason}"))
            }
            panel = panel.child(
                card()
                    .child(heading(name.to_owned(), p))
                    .child(div().text_color(p.muted).child(timing(plan)))
                    .child(div().text_color(p.muted).child(description))
                    .child(controls),
            );
        }
        panel.child(
            card()
                .child(heading(t("advanced"), p))
                .child(div().text_color(p.muted).child(t("advancedHint")))
                .child(input_field(&self.plans.custom, Some(t("json")), p, cx))
                .child(row().child(button("import", "", false))),
        )
    }
}
