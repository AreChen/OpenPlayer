use super::super::quick_open::address::{AddressInput, input_field};
use super::*;
use crate::player::widgets::{command, heading, item_id, text_button};
use gpui::{Div, Entity, Task, div, prelude::*, px};
use openplayer_automation::Engine;
use openplayer_control::Reply;
use std::time::Duration;

#[cfg(windows)]
fn schedule_time(ms: i64) -> Option<String> {
    use time::{OffsetDateTime, UtcOffset};
    let utc = OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).ok()?;
    // Use the scheduled instant's UTC offset, which may differ from today's
    // across a daylight saving transition. Fall back to explicitly labelled UTC.
    let date = UtcOffset::local_offset_at(utc)
        .ok()
        .and_then(|offset| utc.checked_to_offset(offset))
        .unwrap_or(utc);
    Some(format_schedule_time(date))
}

#[cfg(windows)]
fn format_schedule_time(date: time::OffsetDateTime) -> String {
    let offset = date.offset().whole_minutes();
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {}{:02}:{:02}",
        date.year(),
        u8::from(date.month()),
        date.day(),
        date.hour(),
        date.minute(),
        date.second(),
        if offset < 0 { '-' } else { '+' },
        offset.unsigned_abs() / 60,
        offset.unsigned_abs() % 60,
    )
}

#[cfg(unix)]
fn schedule_time(ms: i64) -> Option<String> {
    Some(
        jiff::Timestamp::from_millisecond(ms)
            .ok()?
            .to_zoned_datetime(jiff::tz::TimeZone::system())
            .strftime("%Y-%m-%d %H:%M:%S %:z")
            .to_string(),
    )
}

pub(in crate::player::player_view) struct Plans {
    pub(in crate::player::player_view) engine: Option<Engine>,
    pub(in crate::player::player_view) summary: Value,
    pending: Option<Value>,
    error: Option<String>,
    timer: Option<Task<()>>,
    active: BTreeMap<String, Arc<AtomicBool>>,
    title: Entity<AddressInput>,
    minutes: Entity<AddressInput>,
    episodes: Entity<AddressInput>,
    custom: Entity<AddressInput>,
    advanced_open: bool,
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
            title: AddressInput::inline(String::new(), cx),
            episodes: AddressInput::inline("2".into(), cx),
            minutes: AddressInput::inline("30".into(), cx),
            advanced_open: false,
            custom: AddressInput::inline(String::new(), cx),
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
            self.control.track_job(&cancel, usize::MAX);
            cx.background_executor().spawn(async move {
                media::run(&policy, &name, args, &|| cancel.load(Ordering::Acquire))
            })
        } else if tool == "playlist.play" {
            Task::ready(self.play_saved(args, false, cx))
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
    fn play_saved(&mut self, args: Value, remote: bool, cx: &mut Context<Self>) -> Reply {
        let data = self
            .plans
            .engine
            .as_mut()
            .ok_or("Automation unavailable")?
            .command("playlist.get", args)?;
        let reply =
            self.open_control_paths(&data["items"], false, if remote { 256 } else { 1024 }, cx)?;
        if let Some(name) = data["name"].as_str() {
            self.attach_title(name.to_owned());
        }
        Ok(reply)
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
            return self.play_saved(args, remote, cx);
        }
        let scope = if matches!(action, "waiting" | "provide" | "confirm" | "wake") {
            use sha2::{Digest, Sha256};
            let policy = &self.control.policy;
            let active = self
                .control_plugins()
                .into_iter()
                .map(|(id, key, _)| (id, key))
                .collect::<BTreeMap<_, _>>();
            hex::encode(Sha256::digest(
                json!([policy.providers, active]).to_string(),
            ))
        } else {
            String::new()
        };
        let engine = self.plans.engine.as_mut().ok_or("Automation unavailable")?;
        if action == "playlist.save" {
            let items = args["items"]
                .as_array()
                .filter(|a| a.len() <= if remote { 256 } else { 1024 })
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
        let playlist_name = args["name"].as_str().map(str::to_owned);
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
        if let Some(name) = playlist_name {
            if !remote && action == "playlist.save" {
                self.attach_title(name);
            } else if matches!(action, "playlist.delete" | "playlist.save")
                && self
                    .controller
                    .named_queue
                    .as_ref()
                    .is_some_and(|q| q.title == name)
            {
                self.controller.named_queue = None;
            }
        }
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
        if action == "advanced" {
            self.plans.advanced_open = !self.plans.advanced_open;
            cx.notify();
            return;
        }
        let mut name = self.plans.title.read(cx).text().trim().to_owned();
        let amount = if action == "episodes" {
            &self.plans.episodes
        } else {
            &self.plans.minutes
        };
        let number = amount
            .read(cx)
            .text()
            .trim()
            .parse::<u64>()
            .unwrap_or_default();
        if matches!(action, "sleep" | "episodes" | "later") {
            let label = self.ui.label(&format!("settings.automation.{action}"));
            name = if action == "later" {
                format!("{label} · {}", args[1].as_str().unwrap_or_default())
            } else {
                let units = self.ui.label(if action == "episodes" {
                    "settings.automation.episodeUnit"
                } else {
                    "settings.automation.minuteUnit"
                });
                format!("{label} · {number} {units}")
            };
        }
        if matches!(action, "sleep" | "episodes" | "later") {
            if number == 0 {
                self.plans.error = Some(
                    self.ui
                        .label("settings.automation.invalidAmount")
                        .to_string(),
                );
                cx.notify();
                return;
            }
            let base = name.clone();
            for i in 2..=130 {
                if !self.plans.summary["plans"]
                    .as_array()
                    .is_some_and(|plans| plans.iter().any(|plan| plan["name"] == name))
                {
                    break;
                }
                name = format!("{base} ({i})");
            }
        }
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
                    .and_then(schedule_time)
                    .map(|date| format!("{label} {date}"))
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
                .bg(p.control)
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
        let field = |input: &Entity<AddressInput>, placeholder| {
            div()
                .flex()
                .items_center()
                .h(px(34.))
                .flex_none()
                .min_w_0()
                .rounded(px(8.))
                .bg(p.surface)
                .border_1()
                .border_color(p.line)
                .child(input_field(input, placeholder, p, cx))
        };
        let timer_row = |input: &Entity<AddressInput>, unit, action| {
            row()
                .child(field(input, None).w(px(86.)))
                .child(div().min_w_0().flex_1().child(t(unit)))
                .child(button(action, "", false))
        };
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.group_heading("schedule", t("title")))
            .when_some(self.plans.error.clone(), |panel, e| {
                panel.child(div().text_color(p.danger).child(e))
            });
        if let Some(plan) = &self.plans.pending {
            let mut draft = card()
                .child(self.group_heading("check", t("review")))
                .child(plan["name"].as_str().unwrap_or_default().to_owned())
                .child(div().text_color(p.muted).child(timing(plan)));
            for (i, step) in plan["steps"].as_array().into_iter().flatten().enumerate() {
                let description = match step["tool"].as_str().unwrap_or_default() {
                    "exit" => t("exitAction").to_string(),
                    "playback" if step["arguments"]["action"] == "stop" => t("sleep").to_string(),
                    "playlist.play" => format!(
                        "{} · {}",
                        t("playlist_play"),
                        step["arguments"]["name"].as_str().unwrap_or_default()
                    ),
                    other => format!("{}   {}", other, step["arguments"]),
                };
                draft = draft
                    .child(
                        div()
                            .text_size(px(13.))
                            .child(format!("{}. {description}", i + 1)),
                    )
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
        panel = panel
            .child(
                card()
                    .child(self.group_heading("edit", t("new")))
                    .child(div().text_color(p.muted).child(t("hint")))
                    .child(timer_row(&self.plans.minutes, "minuteUnit", "sleep"))
                    .child(timer_row(&self.plans.episodes, "episodeUnit", "episodes")),
            )
            .child(
                card()
                    .child(self.group_heading("list", t("lists")))
                    .child(div().text_color(p.muted).child(t("listHint")))
                    .child(field(&self.plans.title, Some(t("name"))))
                    .child(row().child(button("playlist", "", false))),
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
                .child(row().child(button("advanced", "", self.plans.advanced_open)))
                .when(self.plans.advanced_open, |panel| {
                    panel
                        .child(div().text_color(p.muted).child(t("advancedHint")))
                        .child(field(&self.plans.custom, Some(t("json"))))
                        .child(row().child(button("import", "", false)))
                }),
        )
    }
}

#[cfg(all(test, windows))]
#[test]
fn schedule_display_preserves_local_day_and_fractional_zone() {
    use time::{OffsetDateTime, UtcOffset};
    let utc = OffsetDateTime::UNIX_EPOCH;
    for (minutes, expected) in [
        (0, "1970-01-01 00:00:00 +00:00"),
        (345, "1970-01-01 05:45:00 +05:45"),
        (-30, "1969-12-31 23:30:00 -00:30"),
    ] {
        let offset = UtcOffset::from_whole_seconds(minutes * 60).unwrap();
        assert_eq!(format_schedule_time(utc.to_offset(offset)), expected);
    }
    assert!(schedule_time(i64::MAX).is_none());
}
