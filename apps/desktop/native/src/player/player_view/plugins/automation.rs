use super::{HostAction, PlayerView};
use gpui::{Context, Task};
use openplayer_control::Reply;
use openplayer_plugin_runtime::network;
use openplayer_plugin_sdk::{
    HostOperation as Op, Permission as P, SubtitleStyleSetting, ToolDeclaration, ToolRequest,
    ViewEvent,
};
use serde_json::{Value, json};
use std::sync::{Arc, atomic::AtomicBool};

fn channels(text: &str, queries: &[String], limit: usize, many: bool) -> Reply {
    let mut title = "";
    let mut stations = Vec::new();
    for line in text.lines().map(str::trim) {
        if let Some(record) = line.strip_prefix("#EXTINF:") {
            title = record.rsplit(',').next().unwrap_or_default().trim();
        } else if !line.is_empty() && !line.starts_with('#') {
            if network::http_url(line).is_ok() {
                stations.push((
                    if title.is_empty() {
                        line.split('?').next().unwrap_or_default()
                    } else {
                        title
                    }
                    .to_lowercase(),
                    line,
                ));
            }
            title = "";
        }
    }
    let mut streams = vec![];
    for query in queries {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Err("Empty channel name".into());
        }
        let mut found = stations.iter().filter(|(name, _)| name.contains(&query));
        if many {
            let (_, url) = stations
                .iter()
                .find(|(name, _)| name == &query)
                .or_else(|| found.next())
                .ok_or("Not all requested channels are available")?;
            streams.push(*url)
        } else {
            streams.extend(found.take(limit).map(|(_, url)| *url))
        }
    }
    Ok(json!({"streams":streams}))
}

impl PlayerView {
    /// The worker can only create an unpublished temporary file. Finalize it
    /// after a fresh main-thread approval and media check. An expired or
    /// cancelled call drops the file even if the encoder finishes later.
    fn save_tool_output<T: Send + 'static>(
        &self,
        id: &str,
        active: impl Fn() -> bool + Send + 'static,
        stage: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
        publish: impl FnOnce(T) -> anyhow::Result<std::path::PathBuf> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Reply> {
        let generation = self.controller.media_generation();
        let registry = self.plugins.registry.clone();
        let id = id.to_owned();
        let encode = cx.background_executor().spawn(async move {
            if !active() {
                return Err("Cancelled");
            }
            let file = stage().map_err(|_| "Could not prepare output")?;
            Ok((file, active))
        });
        cx.spawn(async move |this, cx| {
            let (file, active) = encode.await?;
            let valid = this
                .update(cx, |this, _| {
                    !this.controller.control_blocked()
                        && !this.plugins.busy
                        && this.controller.media_generation() == generation
                        && this
                            .plugins
                            .registry
                            .as_ref()
                            .zip(registry.as_ref())
                            .is_some_and(|(r, snapshot)| {
                                Arc::ptr_eq(r, snapshot) && this.is_plugin_enabled(r, &id)
                            })
                })
                .unwrap_or(false);
            cx.background_executor()
                .spawn(async move {
                    if !valid || !active() {
                        return Err("Cancelled".into());
                    }
                    publish(file).map_err(|_| "Could not save output")?;
                    Ok(json!({"ok": true}))
                })
                .await
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::player::player_view) fn run_authorized_tool(
        &mut self,
        id: &str,
        approval: &str,
        request: &ToolRequest,
        decl: &ToolDeclaration,
        action: HostAction,
        cancel: Arc<AtomicBool>,
        active: impl Fn() -> bool + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Result<Task<Reply>, String> {
        let registry = self.plugins.registry.clone().ok_or("No plugin registry")?;
        let operation = registry.host_operation(id, approval, &request.tool)?;
        if let Some(operation) = operation {
            if !operation.accepts(&action, &decl.permissions) {
                return Err("Missing host operation grants".into());
            }
            operation.validate_input(&request.input)?;
        }
        let input = &request.input;
        let require = |needs: &[P]| {
            if needs.iter().all(|p| decl.permissions.contains(p)) {
                Ok(())
            } else {
                Err("Missing declared tool permissions".to_owned())
            }
        };
        let ok = json!({"ok":true});
        let result = match operation {
            Some(Op::ChannelSearch | Op::ChannelSearchMany) => {
                let preference = self
                    .controller
                    .plugin_preference(approval)
                    .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                    .ok_or("Select and save an IPTV source in the plugin first")?;
                let url = preference["url"]
                    .as_str()
                    .ok_or("Missing IPTV source")?
                    .to_owned();
                let many = operation == Some(Op::ChannelSearchMany);
                let queries: Vec<String> = if many {
                    serde_json::from_value(input["queries"].clone())
                        .map_err(|_| "Expected channel names")?
                } else {
                    vec![input["query"].as_str().ok_or("Missing query")?.into()]
                };
                if !(1..=16).contains(&queries.len()) {
                    return Err("Expected 1..16 channels".into());
                }
                let limit = input["limit"].as_u64().unwrap_or(12).clamp(1, 64) as usize;
                return Ok(cx.background_executor().spawn(async move {
                    let list = network::fetch_text(&url, &cancel)
                        .map_err(|_| "IPTV source unavailable")?;
                    channels(&list, &queries, limit, many)
                }));
            }
            Some(Op::OpenStream) => {
                let url = input["url"].as_str().ok_or("Missing stream URL")?;
                self.controller
                    .control_setting("submitStream", json!(url))
                    .map_err(|_| "Failed to open stream")?;
                self.after_command(cx);
                json!({"status":"accepted"})
            }
            Some(Op::OpenWall | Op::FocusWall) => {
                let HostAction::OpenView { view } = action else {
                    return Err("Missing wall view".into());
                };
                let sources = if operation == Some(Op::OpenWall) {
                    let urls = input["streams"]
                        .as_array()
                        .ok_or("Expected streams")?
                        .iter()
                        .map(|url| url.as_str().map(str::to_owned).ok_or("Missing stream URL"))
                        .collect::<Result<Vec<_>, _>>()?;
                    Some((view, urls))
                } else {
                    None
                };
                let index = input["audioIndex"].as_u64().ok_or("Expected audioIndex")? as usize;
                self.control_wall(id, &decl.action, sources, index, cx)
                    .map_err(|e| e.to_string())?;
                ok
            }
            Some(kind @ (Op::Screenshot | Op::StartRecording | Op::StopRecording)) => {
                let mut opts = self.controller.capture_options().clone();
                let mut output = json!(opts.output);
                for key in ["source", "subtitles", "maxFps"] {
                    if let Some(value) = input.get(key) {
                        output[key] = value.clone();
                    }
                }
                opts.output =
                    serde_json::from_value(output).map_err(|_| "Invalid capture settings")?;
                opts.output.validate()?;
                match kind {
                    Op::Screenshot if !self.ui.audio_only => {
                        let (mpv, _) = self.controller.plugin_media().ok_or("Load video first")?;
                        let source = mpv
                            .get_property::<String>("path")
                            .map_err(|_| "Missing video")?;
                        let shot = self
                            .prepare_screenshot(&mpv, opts.output, cx)
                            .map_err(|e| e.to_string())?;
                        let directory = opts
                            .output_directory()
                            .map_err(|_| "Output folder unavailable")?;
                        return Ok(self.save_tool_output(
                            id,
                            active,
                            move || shot.stage(&mpv, &source, &directory, opts.image_format),
                            |file| file.publish(),
                            cx,
                        ));
                    }
                    Op::StartRecording => {
                        let source = self.controller.plugin_media().map(|(_, s)| s.to_owned());
                        self.start_recording(
                            id,
                            source.as_deref(),
                            opts.recording_format,
                            opts.encoding,
                            opts.output,
                            cx,
                        )
                        .map_err(|e| e.to_string())?;
                        ok
                    }
                    Op::StopRecording if self.controller.recording_plugin() == Some(id) => {
                        self.controller.stop_capture_recording();
                        self.schedule_samples(cx);
                        ok
                    }
                    _ => return Err("Capture operation not available".into()),
                }
            }
            Some(Op::ExportQueue) => {
                let job_id = input["jobId"].as_u64().ok_or("Missing jobId")?;
                if let Some(action) = input.get("action") {
                    let action = serde_json::from_value(action.clone())
                        .map_err(|_| "Invalid export action")?;
                    if matches!(action, super::exports::Action::Remove) {
                        return Err("Remove jobs in the player".into());
                    }
                    self.export_action(id, job_id, action, cx)
                        .map_err(|e| e.to_string())?;
                }
                let entry = self
                    .plugins
                    .exports
                    .list(id, self.controller.private_session())
                    .find(|e| e.id == job_id)
                    .ok_or("Unknown export")?;
                json!({"jobId":job_id,"state":entry.state,"progress":entry.progress()})
            }
            Some(Op::ExportSegment) => {
                let (_, source) = self.controller.plugin_media().ok_or("Open a video first")?;
                let spec = serde_json::from_value(input.clone())
                    .map_err(|_| "Invalid video export options")?;
                let job = super::exports::Job::current(
                    &self.controller,
                    self.plugins.catalog_playback.as_ref(),
                    source,
                    (self.ui.duration * 1000.) as u64,
                    spec,
                    Default::default(),
                )
                .map_err(|e| e.to_string())?;
                if decl.output_schema["properties"]["jobId"].is_object() {
                    let job_id = self
                        .enqueue_export(id, approval, job, cx)
                        .map_err(|e| e.to_string())?;
                    return Ok(Task::ready(Ok(json!({"ok":true, "jobId":job_id}))));
                }
                return Ok(cx.background_executor().spawn(async move {
                    job.run(&crate::player::capture::export::Control {
                        cancelled: cancel,
                        ..Default::default()
                    })
                    .map_err(|_| "Export failed or cancelled")?;
                    Ok(ok)
                }));
            }
            Some(Op::SubtitleScale) => {
                let value = input["scale"].as_f64().ok_or("Missing scale")?;
                self.controller
                    .set_subtitle_style(SubtitleStyleSetting::Scale { value })
                    .map_err(|e| e.to_string())?;
                self.schedule_samples(cx);
                ok
            }
            Some(Op::ReadSegments) => {
                let transcript = self
                    .plugins
                    .studio
                    .tool_transcript(id, &self.controller, self.ui.subtitle_delay)
                    .map_err(|_| "No transcript")?;
                return Ok(cx.background_executor().spawn(async move {
                    if !active() {
                        return Err("Cancelled".into());
                    }
                    let lines = transcript.lines().map_err(|_| "No transcript")?;
                    if lines.len() > 512 {
                        return Err("Use subtitle_read for longer tracks".into());
                    }
                    Ok(json!({"segments":lines.iter().map(|c|json!({
                        "startMs":c.start_ms,"endMs":c.end_ms,"text":c.text
                    })).collect::<Vec<_>>()}))
                }));
            }
            Some(Op::ExportSubtitles) => {
                let stage = self
                    .plugins
                    .studio
                    .subtitle_export(id)
                    .map_err(|_| "No active transcript for this service")?;
                return Ok(self.save_tool_output(id, active, stage, |file| file.publish(), cx));
            }
            Some(op @ (Op::Recognize | Op::Translate)) => self
                .control_subtitles(id, op, input, cx)
                .map_err(|e| e.to_string())?,
            None if matches!(request.tool.as_str(), "status" | "set")
                && matches!(
                    action.panel(),
                    Some(
                        openplayer_plugin_sdk::NativePanel::FrameGeneration
                            | openplayer_plugin_sdk::NativePanel::NeuralRendering
                    )
                )
                && self
                    .plugins
                    .registry
                    .as_ref()
                    .and_then(|r| r.plugin(id))
                    .is_some_and(|m| m.runtime == Some(openplayer_plugin_sdk::Runtime::Native)) =>
            {
                require(&[
                    if action.panel() == Some(openplayer_plugin_sdk::NativePanel::NeuralRendering) {
                        P::NeuralRendering
                    } else {
                        P::FrameGeneration
                    },
                ])?;
                #[cfg(windows)]
                {
                    let change = if request.tool == "set" {
                        Some(input["enabled"].as_bool().ok_or("Missing enabled")?)
                    } else {
                        None
                    };
                    self.control_effect(id, change, input.get("factor"), cx)
                        .map_err(|e| e.to_string())?
                }
                #[cfg(unix)]
                {
                    return Err("Requires Windows x64 with a supported GPU runtime".into());
                }
            }
            None if self
                .plugins
                .registry
                .as_ref()
                .and_then(|r| r.plugin(id))
                .is_some_and(|m| m.permissions.contains(&P::MediaList)) =>
            {
                return self.library_tool(id, request.clone(), cancel, cx);
            }
            None if matches!(action, HostAction::OpenView { .. }) => {
                let response = registry
                    .dispatch_tool_view(
                        id,
                        approval,
                        openplayer_plugin_sdk::ViewRequest {
                            action: decl.action.clone(),
                            chinese: crate::player::locale::resolve_language(&self.ui.language)
                                == "zh-CN",
                            locale: Some(
                                crate::player::locale::resolve_language(&self.ui.language).into(),
                            ),
                            event: ViewEvent::Tool {
                                request: request.clone(),
                            },
                            fields: Default::default(),
                            playback: None,
                            state: String::new(),
                            preference: if decl.permissions.contains(&P::Storage) {
                                self.controller.plugin_preference(approval)
                            } else {
                                None
                            },
                        },
                    )
                    .map_err(|e| e.to_string())?;
                if response.command.is_some() {
                    return Err("Unsupported headless view command".into());
                }
                if let Some(data) = response.save {
                    self.controller.save_plugin_preference(approval, data)
                }
                match response.result {
                    Some(openplayer_plugin_sdk::ToolResult::Succeeded { output }) => output,
                    Some(openplayer_plugin_sdk::ToolResult::Failed { message }) => {
                        return Err(message);
                    }
                    _ => return Err("Plugin declined the request".into()),
                }
            }
            None => return Err("Unsupported tool action".into()),
        };
        cx.notify();
        Ok(Task::ready(Ok(result)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordered_channels_or_no_wall() {
        let text =
            "#EXTM3U\n#EXTINF:-1,One\nhttps://example.org/1\n#EXTINF:-1,Two\nhttps://example.org/2";
        assert_eq!(
            channels(text, &["Two".into(), "One".into()], 1, true).unwrap()["streams"][0],
            "https://example.org/2"
        );
        assert!(channels(text, &["No such channel".into()], 1, true).is_err());
    }
}
