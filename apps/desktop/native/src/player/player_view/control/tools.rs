use super::*;
use crate::player::settings::control as preferences;
use openplayer_control::Reply;
use openplayer_core::PlaybackCommand;
use serde_json::{Value, json};

impl PlayerView {
    pub(super) fn control_tools(&self) -> Vec<Value> {
        let mut list = openplayer_control::catalog::core_tools(
            !self.control.policy.roots.is_empty(),
            self.plugins.registry.is_some(),
        );
        list.push(preferences::tool());
        self.list_plugin_tools(&mut list);
        list
    }

    fn state(&self) -> Value {
        let ui = &self.ui;
        let tracks=ui.tracks.iter().map(|t|json!({"id":t.id,"kind":if t.kind=="sub"{"subtitle"}else{&t.kind},"selected":t.selected,"language":t.language,"codec":t.codec})).collect::<Vec<_>>();
        let title = ui.queue_index.map(|i| self.queue_title(i));
        json!({"title":title,"recording":self.controller.recording(),"finalizing":self.controller.recording_finalizing(),"wall":self.wall_state(),"mediaGeneration":self.controller.media_generation(),"loaded":ui.loaded,"loading":ui.loading,"playing":ui.playing,
            "position":ui.position,"duration":ui.duration,"volume":ui.volume,"muted":ui.muted,"speed":ui.speed,"loop":ui.loop_mode,
            "tracks":tracks,"queueIndex":ui.queue_index,"queueSize":ui.queue.len(),"subtitleDelay":ui.subtitle_delay,
            "queueRevision":ui.queue_revision,"currentId":ui.queue_id(),"shuffle":ui.shuffle,"sortPending":self.queue_sort_pending(),
            "videoFill":ui.video_fill,"softwareDecode":ui.software_decode,"language":ui.language,"quietKeyboard":ui.quiet_keyboard,
            "titlebarOpacity":self.palette.titlebar.a,"transportOpacity":self.palette.transport.a,
            "panelOpacity":self.palette.playback_panel.a,"monitorOpacity":ui.monitor_opacity,
            "rememberLayout":ui.layout.enabled,"theme":ui.theme_id,
            "monitorVisible":self.monitor_visible()})
    }
    pub(super) fn open_control_paths(
        &mut self,
        paths: &Value,
        append: bool,
        limit: usize,
        cx: &mut Context<Self>,
    ) -> Reply {
        let paths = paths
            .as_array()
            .filter(|a| (1..=limit).contains(&a.len()))
            .ok_or_else(|| format!("Provide 1..{limit} paths"))?;
        let files = paths
            .iter()
            .map(|item| {
                self.control
                    .policy
                    .path(item.as_str().ok_or("Invalid path")?, false)
                    .map(|p| p.to_string_lossy().into_owned())
            })
            .collect::<Result<Vec<_>, String>>()?;
        self.controller
            .open_ordered(files, append)
            .map_err(|_| "Failed to load queue")?;
        self.after_command(cx);
        Ok(json!({"status":"accepted","state":self.state()}))
    }

    pub(super) fn control_command(
        &mut self,
        name: &str,
        args: Value,
        cx: &mut Context<Self>,
    ) -> Reply {
        let policy = &self.control.policy;
        let ui = &self.ui;
        if matches!(
            name,
            "queue_open" | "queue_list" | "queue_upcoming" | "playback"
        ) && let Some(revision) = args.get("queueRevision")
        {
            self.check_queue_revision(revision.as_u64().ok_or("Invalid queueRevision")?)?;
        }
        if matches!(name, "playback" | "track_select")
            && args["mediaGeneration"].as_u64() != Some(self.controller.media_generation())
        {
            return Err("Stale request. Read player_state again.".into());
        }
        let mut accepted = false;
        match name {
            "player_state" => return Ok(self.state()),
            "theme_list" => return Ok(self.themes()),
            "theme_apply" => return self.apply_theme_input(args, cx),
            "display_list" => {
                return Ok(
                    json!({"displays":crate::player::window_layout::placement::screens(cx)}),
                );
            }
            "window_get" | "window_set" => {
                use crate::player::window_layout::placement;
                let handle = self.window_handle;
                if name == "window_get" {
                    let mut value = handle
                        .update(cx, |_, window, cx| placement::query(window, cx))
                        .map_err(|e| e.to_string())?;
                    value["layout"] = json!(self.ui.layout);
                    return Ok(value);
                }
                let req: placement::Request =
                    serde_json::from_value(args).map_err(|e| e.to_string())?;
                self.layout_changed.set(false);
                #[cfg(unix)]
                {
                    self.suppress_layout =
                        std::time::Instant::now() + std::time::Duration::from_secs(1);
                }
                return handle
                    .update(cx, |_, window, cx| placement::apply(req, window, cx))
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string());
            }
            "window_layout" => {
                let mut layout = self.ui.layout.clone();
                if args.get("reset").is_some_and(|v| v == true) {
                    layout.saved = None;
                }
                if let Some(enabled) = args.get("enabled") {
                    layout.enabled = enabled.as_bool().ok_or("Expected enabled boolean")?;
                }
                self.controller.set_layout(layout.clone());
                self.after_command(cx);
                return Ok(json!(layout));
            }
            "player_monitor" => {
                if args
                    .as_object()
                    .is_none_or(|obj| obj.keys().any(|k| k != "visible"))
                {
                    return Err("Expected only an optional visible boolean".into());
                }
                if let Some(value) = args.get("visible") {
                    self.set_monitor(value.as_bool().ok_or("visible must be a boolean")?, cx);
                }
                return Ok(json!({"enabled":self.monitor,"visible":self.monitor_visible()}));
            }
            "player_diagnostics" => {
                #[cfg(windows)]
                let effects = self.effect_diagnostics();
                #[cfg(unix)]
                let effects = Value::Null;
                self.request_diagnostics(cx);
                let diagnostic = self.diagnostics();
                let stats = self.decode_stats.as_ref();
                return Ok(json!({
                    "effects":effects, "version":env!("CARGO_PKG_VERSION"),
                    "platform":std::env::consts::OS, "architecture":std::env::consts::ARCH,
                    "fps":self.ui.fps, "softwareDecode":self.ui.software_decode,
                    "audioCodec":self.ui.audio_codec, "playbackError":self.ui.error.is_some(),
                    "monitorVisible":self.monitor_visible(), "sample":diagnostic,
                    "droppedFrames":stats.and_then(|s| s.dropped),
                    "decoderDroppedFrames":stats.and_then(|s| s.decoder_dropped),
                    "videoBitrateBps":stats.and_then(|s| s.video_bps),
                    "audioBitrateBps":stats.and_then(|s| s.audio_bps),
                }));
            }
            "media_roots" => return Ok(json!({"folders":media::display_roots(&policy.roots)})),
            "history_list" => {
                return Ok(
                    json!({"items":ui.history.iter().take(100).map(|v|json!({"name":v.name,"position":v.position,"duration":v.duration})).collect::<Vec<_>>()}),
                );
            }
            "queue_list" | "queue_upcoming" | "queue_edit" => {
                return self.control_queue(name, args, cx);
            }
            "queue_open" => {
                let append = match args.get("append") {
                    Some(value) => value.as_bool().ok_or("Expected append boolean")?,
                    None => false,
                };
                return self.open_control_paths(&args["paths"], append, 256, cx);
            }
            "playback" => {
                use PlaybackCommand::*;
                let command = match args["action"].as_str().unwrap_or_default() {
                    "play" => SetPaused(false),
                    "pause" => SetPaused(true),
                    "stop" => Stop,
                    "next" if ui.queued_next => Next,
                    "previous" if ui.queued_previous => Previous,
                    "restart" if ui.loaded => Restart,
                    "step" if ui.loaded && !ui.audio_only => FrameForward,
                    "back" if ui.loaded && !ui.audio_only => FrameBackward,
                    "seek" if ui.loaded => SeekTo(
                        args["seconds"]
                            .as_f64()
                            .filter(|s| (0.0..=ui.duration).contains(s))
                            .ok_or("Seek out of range")?,
                    ),
                    "select" => Select(
                        args["index"]
                            .as_u64()
                            .filter(|i| *i < ui.queue.len() as u64)
                            .ok_or("Invalid queue index")? as usize,
                    ),
                    _ => return Err("Unavailable playback command".into()),
                };
                accepted = !matches!(command, SetPaused(_) | Stop);
                self.controller
                    .execute(command)
                    .map_err(|_| "Playback command failed")?;
            }
            "track_select" if ui.loaded => {
                let kind = args["kind"].as_str().ok_or("Missing kind")?;
                let id = args["id"].as_i64();
                let track_kind = if kind == "subtitle" { "sub" } else { kind };
                if !matches!(kind, "video" | "audio" | "subtitle")
                    || !(kind == "subtitle" && args["id"].is_null()
                        || ui
                            .tracks
                            .iter()
                            .any(|t| t.kind == track_kind && Some(i64::from(t.id)) == id))
                {
                    return Err("Unknown track".into());
                }
                self.controller
                    .control_setting("track", json!([kind, id]))
                    .map_err(|_| "Track selection failed")?;
                accepted = true;
            }
            "player_settings" => {
                let result = preferences::request(&mut self.controller, &args)?;
                if args.get("value").is_some() {
                    self.after_command(cx);
                }
                return Ok(result);
            }
            "setting_set" => {
                let key = args["key"].as_str().ok_or("Missing setting")?;
                let value = &args["value"];
                let range = |min, max| value.as_f64().is_some_and(|n| (min..=max).contains(&n));
                let action = match key {
                    "volume" | "titlebarOpacity" | "transportOpacity" | "panelOpacity"
                    | "monitorOpacity"
                        if range(0., 1.) =>
                    {
                        key
                    }
                    "speed" if range(0.25, 4.) => key,
                    "subtitleDelay" if ui.loaded && range(-10., 10.) => key,
                    "videoFill" | "quietKeyboard" | "rememberLayout" if value.is_boolean() => key,
                    "muted" if value.is_boolean() => {
                        if *value != ui.muted {
                            "toggleMute"
                        } else {
                            return Ok(self.state());
                        }
                    }
                    "softwareDecode" if value.is_boolean() => {
                        if *value != ui.software_decode {
                            "toggleDecode"
                        } else {
                            return Ok(self.state());
                        }
                    }
                    "language" if value.as_str().is_some_and(crate::player::locale::supported) => {
                        key
                    }
                    "loop" if matches!(value.as_str(), Some("off" | "one" | "all" | "through")) => {
                        key
                    }
                    "shuffle" if value.is_boolean() => key,
                    _ => return Err("Unsupported setting or value".into()),
                };
                self.controller
                    .control_setting(action, value.clone())
                    .map_err(|_| "Setting failed")?;
            }
            _ => return Err("Unknown tool or permission denied".into()),
        }
        self.after_command(cx);
        Ok(json!({"status":if accepted{"accepted"}else{"succeeded"},"state":self.state()}))
    }
}
