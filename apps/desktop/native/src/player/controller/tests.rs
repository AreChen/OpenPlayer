use std::fs;

use serde_json::json;

use super::*;

const PUBLIC_STREAM: &str = "https://example.com/public.m3u8";
const PRIVATE_STREAM: &str = "https://example.com/private.m3u8";

fn test_controller(directory: &Path) -> Result<Controller> {
    let mut preferences = Preferences::new(directory.join("openplayer-settings.redb"));
    preferences.set(preferences::SHORTCUTS, Some("{}".into()));
    preferences.flush()?;
    Ok(Controller::with_storage(directory.to_owned(), Vec::new()))
}

#[test]
fn plugin_playback_control_preferences_survive_restart_independently() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut controller = test_controller(profile.path())?;
    let hidden = "dev.openplayer.xefg";
    let shown = "dev.openplayer.capture.tools";
    assert!(controller.plugin_playback_control_visible(hidden, true));
    assert!(!controller.plugin_playback_control_visible(shown, false));

    controller.set_plugin_playback_control_visible(hidden, false);
    controller.set_plugin_playback_control_visible(shown, true);
    drop(controller);

    let restored = Controller::with_storage(profile.path().to_owned(), Vec::new());
    assert!(!restored.plugin_playback_control_visible(hidden, true));
    assert!(restored.plugin_playback_control_visible(shown, false));
    assert!(restored.plugin_enabled(hidden, true));
    assert!(!restored.plugin_enabled(shown, false));
    Ok(())
}

#[cfg(windows)]
#[test]
fn each_effect_restores_its_own_physical_gpu() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut controller = test_controller(profile.path())?;
    controller.set_compute_gpu(VideoEffect::NeuralRendering, Some(ComputeGpuId([7; 16])));
    controller.set_compute_gpu(VideoEffect::FrameGeneration, Some(ComputeGpuId([1; 16])));
    drop(controller);

    let mut restored = Controller::with_storage(profile.path().to_owned(), Vec::new());
    assert_eq!(
        restored.compute_gpus().neural_rendering,
        Some(ComputeGpuId([7; 16]))
    );
    assert_eq!(
        restored.compute_gpus().frame_generation,
        Some(ComputeGpuId([1; 16]))
    );
    restored.set_compute_gpu(VideoEffect::FrameGeneration, None);
    drop(restored);
    let restored = Controller::with_storage(profile.path().to_owned(), Vec::new());
    assert_eq!(
        restored.compute_gpus().neural_rendering,
        Some(ComputeGpuId([7; 16]))
    );
    assert_eq!(restored.compute_gpus().frame_generation, None);
    Ok(())
}

#[cfg(windows)]
#[test]
fn neural_rendering_parameters_are_clamped_and_restored() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut controller = test_controller(profile.path())?;
    assert_eq!(controller.neural_rendering_parameters().strength, 75);
    assert_eq!(controller.neural_rendering_parameters().detail, 100);

    controller.set_neural_rendering_parameters(NeuralRenderingParameters {
        strength: 120,
        detail: 48,
        tone: 72,
        skin_detail: 65,
        skin_mask: true,
        style: crate::player::video::NeuralRenderingStyle::Cinema,
        max_fps: 24,
    });
    drop(controller);

    let restored = Controller::with_storage(profile.path().to_owned(), Vec::new());
    assert_eq!(restored.neural_rendering_parameters().strength, 100);
    assert_eq!(restored.neural_rendering_parameters().detail, 48);
    assert_eq!(restored.neural_rendering_parameters().tone, 72);
    assert_eq!(restored.neural_rendering_parameters().skin_detail, 65);
    assert!(restored.neural_rendering_parameters().skin_mask);
    assert_eq!(
        restored.neural_rendering_parameters().style,
        crate::player::video::NeuralRenderingStyle::Cinema
    );
    assert_eq!(restored.neural_rendering_parameters().max_fps, 24);
    let legacy: NeuralRenderingParameters = serde_json::from_str(r#"{"strength":80,"detail":52}"#)?;
    assert_eq!(
        legacy,
        NeuralRenderingParameters {
            strength: 80,
            detail: 52,
            ..NeuralRenderingParameters::default()
        }
    );
    Ok(())
}

#[test]
fn incognito_keeps_saved_history_visible_and_skips_new_streams() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let directory = profile.path();
    let file = directory.join("previous.mp4");
    fs::write(&file, [])?;
    let mut controller = test_controller(directory)?;
    controller.action("paths", json!([file]))?;
    controller.ui.loaded = true;
    controller.ui.position = 20.;
    controller.ui.duration = 100.;
    controller.action("stopPlayback", Value::Null)?;
    controller.action("submitStream", json!(PUBLIC_STREAM))?;
    controller.action("stopPlayback", Value::Null)?;

    controller.action("openNetworkStream", Value::Null)?;
    assert_eq!(controller.ui.history[0].name, "previous.mp4");
    assert_eq!(controller.ui.stream.as_ref().unwrap().history.len(), 1);
    controller.action("incognito", json!(true))?;
    assert_eq!(controller.snapshot().history[0].position, 20.);
    assert_eq!(controller.ui.stream.as_ref().unwrap().history.len(), 1);
    controller.action("historyItem", json!(0))?;
    assert_eq!(controller.current.as_ref().unwrap().name, "previous.mp4");
    assert_eq!(controller.pending_resume, Some(0.));
    controller.action("streamHistoryItem", json!(0))?;
    assert_eq!(controller.current.as_ref().unwrap().source, PUBLIC_STREAM);
    controller.action("submitStream", json!(PRIVATE_STREAM))?;
    drop(controller);

    let mut controller = Controller::with_storage(directory.to_owned(), Vec::new());
    assert!(controller.ui.incognito);
    assert_eq!(controller.ui.history.len(), 1);
    assert_eq!(controller.ui.history[0].name, "previous.mp4");
    controller.action("openNetworkStream", Value::Null)?;
    assert_eq!(controller.ui.stream.as_ref().unwrap().history.len(), 1);
    assert_eq!(controller.stream_history[0].url, PUBLIC_STREAM);
    Ok(())
}

#[test]
fn leaving_incognito_does_not_record_the_current_playback() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let directory = profile.path();
    let public = directory.join("public.mp4");
    let private = directory.join("private.mp4");
    fs::write(&public, [])?;
    fs::write(&private, [])?;
    let mut controller = test_controller(directory)?;
    controller.action("paths", json!([public]))?;
    controller.ui.loaded = true;
    controller.ui.position = 20.;
    controller.ui.duration = 100.;
    controller.persist_history();

    controller.action("incognito", json!(true))?;
    controller.ui.position = 70.;
    controller.action("incognito", json!(false))?;
    controller.action("stopPlayback", Value::Null)?;
    assert_eq!(controller.ui.history[0].position, 20.);

    controller.action("incognito", json!(true))?;
    controller.action("paths", json!([public]))?;
    assert_eq!(controller.pending_resume, Some(0.));
    controller.action("paths", json!([private]))?;
    controller.ui.loaded = true;
    controller.ui.position = 60.;
    controller.ui.duration = 100.;
    controller.persist_history();
    assert_eq!(controller.ui.history.len(), 1);
    controller.action("incognito", json!(false))?;
    drop(controller);

    let mut controller = Controller::with_storage(directory.to_owned(), Vec::new());
    assert_eq!(controller.ui.history.len(), 1);
    assert_eq!(controller.ui.history[0].position, 20.);
    controller.action("paths", json!([public]))?;
    controller.ui.loaded = true;
    controller.ui.position = 40.;
    controller.ui.duration = 100.;
    controller.action("stopPlayback", Value::Null)?;
    assert_eq!(controller.ui.history[0].position, 40.);
    Ok(())
}
