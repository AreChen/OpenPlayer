//! Run two trusted view projects in an isolated registry with no player profile.
use super::build;
use anyhow::{Context, Result, bail, ensure};
use openplayer_plugin_runtime::PluginRegistry;
use openplayer_plugin_sdk::{
    Component, HostAction, PlaybackContext, PluginManifest, Runtime, ToolResult, ViewCommand,
    ViewEvent, ViewRequest, ViewResponse,
};
use std::{
    path::Path,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(5);

fn stage(project: &Path, destination: &Path) -> Result<PluginManifest> {
    let manifest = PluginManifest::from_json(&std::fs::read(project.join("manifest.json"))?)
        .map_err(anyhow::Error::msg)?;
    ensure!(
        manifest.api_version == openplayer_plugin_sdk::API_VERSION_3
            && manifest.runtime == Some(Runtime::Wasm),
        "pair expects API 3 Wasm projects"
    );
    let file = build(project, Some(destination), true)?;
    PluginRegistry::check_file(&file).map_err(anyhow::Error::msg)
}

fn button_id(view: &ViewResponse, selected: Option<&str>) -> Result<String> {
    let mut buttons = view
        .components
        .iter()
        .filter_map(|component| match component {
            Component::Button { id, .. } if selected.is_none_or(|name| name == id) => Some(id),
            _ => None,
        });
    let id = buttons.next().context("missing consumer button")?;
    ensure!(buttons.next().is_none(), "specify the consumer button ID");
    Ok(id.clone())
}

fn next(previous: ViewResponse, action: &str, event: ViewEvent) -> ViewRequest {
    ViewRequest {
        action: action.into(),
        event,
        state: previous.state,
        fields: previous
            .components
            .into_iter()
            .filter_map(|item| match item {
                Component::Input { id, value, .. } => Some((id, value)),
                _ => None,
            })
            .collect(),
        ..Default::default()
    }
}

fn bounded<T: Send + 'static>(
    timeout: Duration,
    job: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let deadline = Instant::now() + timeout;
    ensure!(Instant::now() < deadline, "local call timed out");
    let (sender, receiver) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("local-capability".into())
        .spawn(move || {
            let _ = sender.send(job());
        })?;
    let remaining = deadline.saturating_duration_since(Instant::now());
    let data = receiver
        .recv_timeout(remaining)
        .context("local call timed out or stopped")??;
    ensure!(Instant::now() < deadline, "local call timed out");
    Ok(data)
}

pub(super) fn run(consumer: &Path, provider: &Path, button: Option<&str>) -> Result<()> {
    let root = tempfile::tempdir()?;
    let caller = stage(consumer, &root.path().join("consumer"))?;
    let target = stage(provider, &root.path().join("provider"))?;
    let registry = Arc::new(PluginRegistry::load(root.path(), &[]));
    ensure!(
        registry.diagnostics().is_empty(),
        "invalid packages: {:?}",
        registry.diagnostics()
    );
    let caller_key = registry
        .approval_key(&caller.id)
        .context("missing caller")?
        .to_owned();
    let provider_key = registry
        .approval_key(&target.id)
        .context("missing provider")?
        .to_owned();
    let action = &caller
        .actions
        .iter()
        .find(|a| matches!(a.command, HostAction::OpenView { .. }))
        .context("missing consumer view")?
        .id;
    let (action, HostAction::OpenView { .. }) = registry
        .resolve(&caller.id, action, PlaybackContext::default())
        .map_err(anyhow::Error::msg)?
        .context("consumer declined")?
    else {
        bail!("consumer redirected to a non-view action")
    };
    let dispatch = |request| registry.dispatch_view(&caller.id, request);
    let open = dispatch(ViewRequest {
        action: action.clone(),
        ..Default::default()
    })?;
    ensure!(
        open.command.is_none(),
        "consumer needs another host command before the click"
    );
    let id = button_id(&open, button)?;
    let mut clicked = dispatch(next(open, &action, ViewEvent::Click { id }))?;
    let Some(ViewCommand::CallCapability { request }) = clicked.command.take() else {
        bail!("the consumer button did not request a local capability")
    };
    let capability = request.capability.clone();
    let call = registry
        .resolve_capability(&caller.id, &caller_key, &target.id, &provider_key, &request)
        .map_err(anyhow::Error::msg)?;
    let tool = target.validate_request(&call).map_err(anyhow::Error::msg)?;
    for (left, right) in [
        ("revoked", provider_key.as_str()),
        (caller_key.as_str(), "revoked"),
    ] {
        ensure!(
            registry
                .dispatch_local_capability(&caller.id, left, &target.id, right, &request, "en-US")
                .is_err(),
            "revoked approval accepted"
        );
    }
    let worker = registry.clone();
    let source_id = caller.id.clone();
    let target_id = target.id.clone();
    let result = bounded(TIMEOUT, move || {
        worker.dispatch_local_capability(
            &source_id,
            &caller_key,
            &target_id,
            &provider_key,
            &request,
            "en-US",
        )
    })?;
    let ToolResult::Succeeded { output } = result else {
        bail!("local provider failed or cancelled")
    };
    if let Some(example) = tool.examples.iter().find(|ex| ex.input == call.input) {
        ensure!(
            example.output == output,
            "provider result disagrees with the declared example"
        );
    }
    let event = ViewEvent::Completed {
        text: output.to_string(),
    };
    let rendered = dispatch(next(clicked, &action, event))?;
    ensure!(
        rendered.command.is_none(),
        "consumer requested a second host command"
    );
    println!(
        "{} -> {} ({capability}) OK, revoked grants rejected",
        caller.id, target.id
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deadline_rejects_expired_calls_and_late_results() {
        assert!(bounded(Duration::ZERO, || Ok(())).is_err());
        let late = bounded(Duration::from_millis(5), || {
            std::thread::sleep(Duration::from_millis(50));
            Ok(())
        });
        assert!(late.is_err());
        assert!(bounded(TIMEOUT, || Ok(())).is_ok());
    }
    #[test]
    fn pair_requires_an_existing_unambiguous_button() -> Result<()> {
        let mut view = ViewResponse::default();
        view.button("a", "First", true);
        assert_eq!(button_id(&view, None)?, "a");
        view.button("b", "Second", false);
        assert!(button_id(&view, None).is_err());
        assert!(button_id(&view, Some("missing")).is_err());
        assert_eq!(button_id(&view, Some("b"))?, "b");
        Ok(())
    }
}
