use super::*;

fn task(schedule: Value, steps: Value) -> Value {
    json!({"name":"Demo","schedule":schedule,"steps":steps,"confirmed":true})
}
fn named() -> Value {
    json!({"name":"Demo"})
}
fn status(engine: &mut Engine) -> Value {
    engine.command("list", json!({})).unwrap()["plans"][0]["status"].clone()
}
fn steps() -> Value {
    json!([{"tool":"export","arguments":{}},{"tool":"notify","arguments":{}}])
}

#[test]
fn the_documented_preview_binds_live_results_and_discards_spent_outputs() {
    let root = tempfile::tempdir().unwrap();
    let mut engine = Engine::open(root.path()).unwrap();
    let example = include_str!("../README.md")
        .split_once("~~~json")
        .unwrap()
        .1
        .split_once("~~~")
        .unwrap()
        .0;
    let request: Value = serde_json::from_str(example).unwrap();
    let mut draft = engine.command("preview", request["args"].clone()).unwrap();
    draft["confirmed"] = json!(true);
    engine.command("save", draft).unwrap();
    engine
        .command("run", json!({"name":"Morning wall"}))
        .unwrap();
    let search = engine.poll().unwrap().unwrap();
    engine
        .finish(
            &search,
            Ok(json!({"streams":["stream-1","stream-2","stream-3","stream-4"]})),
        )
        .unwrap();
    let wall = engine.poll().unwrap().unwrap();
    assert_eq!(wall.arguments["input"]["streams"][0], "stream-1");
    engine.finish(&wall, Ok(json!({"ok":true}))).unwrap();
    assert!(
        !fs::read_to_string(&engine.path)
            .unwrap()
            .contains("stream-1")
    );
    assert_eq!(engine.poll().unwrap().unwrap().tool, "player_state");
}

#[test]
fn saves_only_after_confirmation_and_rejects_invalid_or_sensitive_plans() {
    let root = tempfile::tempdir().unwrap();
    let mut engine = Engine::open(root.path()).unwrap();
    let mut input = task(json!({"kind":"manual"}), steps());
    input["confirmed"] = json!(false);
    engine.command("preview", input.clone()).unwrap();
    assert!(engine.command("save", input.clone()).is_err());
    input["confirmed"] = json!(true);
    input["wake"] = json!(true);
    assert!(engine.command("save", input.clone()).is_err());
    input["wake"] = json!(false);
    for invalid in [
        json!({"$step":1,"path":"/ok"}),
        json!({"apiKey":"private"}),
        json!({"url":"https://example.com/?token=key"}),
    ] {
        input["steps"][0]["arguments"] = invalid;
        assert!(engine.command("save", input.clone()).is_err());
    }
    assert!(engine.next_delay().is_none());
    assert!(!engine.path.exists());
}

#[test]
fn ordered_streams_flow_to_the_wall_after_a_revoked_provider_is_restored() {
    let root = tempfile::tempdir().unwrap();
    let mut engine = Engine::open(root.path()).unwrap();
    let input = task(
        json!({"kind":"manual"}),
        json!([
            {"tool":"iptv.search-many","arguments":{"queries":["News","Sports","Music","Weather"]}},
            {"tool":"wall.open","arguments":{"streams":{"$step":0,"path":"/streams"},"audioIndex":0}},
            {"tool":"fallback","arguments":{},"when":{"step":1,"path":"/ok","equals":false}}
        ]),
    );
    engine.command("save", input).unwrap();
    assert!(engine.poll().unwrap().is_none());
    engine.command("run", named()).unwrap();
    let first = engine.poll().unwrap().unwrap();
    let urls = json!(["a", "b", "c", "d"]);
    engine.finish(&first, Ok(json!({"streams":urls}))).unwrap();
    let pending = engine.poll().unwrap().unwrap();
    assert_eq!(pending.arguments, json!({"streams":urls,"audioIndex":0}));
    engine
        .finish(&pending, Err("sensitive provider error".into()))
        .unwrap();
    assert!(
        !fs::read_to_string(&engine.path)
            .unwrap()
            .contains("sensitive provider")
    );
    let mut restored = Engine::open(root.path()).unwrap();
    assert_eq!(status(&mut restored), "failed");
    restored.command("resume", named()).unwrap();
    let retry = restored.poll().unwrap().unwrap();
    assert_eq!(retry.step, 1);
    assert!(restored.finish(&pending, Ok(json!({}))).is_err());
    restored.finish(&retry, Ok(json!({"ok":true}))).unwrap();
    assert!(restored.poll().unwrap().is_none());
    assert_eq!(status(&mut restored), "completed");
    assert!(restored.next_delay().is_none());
    assert!(restored.command("cancel", named()).is_err());
}

#[test]
fn never_replay_an_unacknowledged_export_after_reboot() {
    let root = tempfile::tempdir().unwrap();
    let mut engine = Engine::open(root.path()).unwrap();
    engine
        .command("save", task(json!({"kind":"once","atMs":0}), steps()))
        .unwrap();
    let export = engine.poll().unwrap().unwrap();
    assert_eq!(export.tool, "export");
    drop(engine);
    let mut engine = Engine::open(root.path()).unwrap();
    assert_eq!(status(&mut engine), "uncertain");
    assert!(engine.command("resume", named()).is_err());
    assert!(engine.command("run", named()).is_err());
    assert!(engine.poll().unwrap().is_none());
    engine
        .command(
            "resolve",
            json!({"name":"Demo","confirmed":true,"output":{"ok":true}}),
        )
        .unwrap();
    let next = engine.poll().unwrap().unwrap();
    assert_eq!(next.tool, "notify");
    engine.command("cancel", named()).unwrap();
    assert!(engine.finish(&next, Ok(json!({}))).is_err());
    assert_eq!(status(&mut engine), "uncertain");
}

#[test]
fn episode_trigger_waits_for_assistant_and_restarts_after_reconnect() {
    let root = tempfile::tempdir().unwrap();
    let mut e = Engine::open(root.path()).unwrap();
    let plan = task(
        json!({"kind":"episodes","count":2}),
        json!([
            {"tool":"assistant","arguments":{"question":"continue?"}},
            {"tool":"stop","arguments":{},"when":{"step":0,"path":"/stop","equals":true}}
        ]),
    );
    e.command("save", plan).unwrap();
    e.episode_finished().unwrap();
    assert!(e.next_delay().is_none());
    e.episode_finished().unwrap();
    assert_eq!(e.next_delay(), Some(Duration::ZERO));
    assert!(e.poll().unwrap().is_none());
    let mut e = Engine::open(root.path()).unwrap();
    assert_eq!(status(&mut e), "waiting");
    assert!(e.command_in_scope("waiting", named(), "changed").is_err());
    assert!(
        e.command_in_scope("provide", json!({"name":"Demo","output":{}}), "changed")
            .is_err()
    );
    assert_eq!(
        e.command("waiting", named()).unwrap()["arguments"]["question"],
        "continue?"
    );
    e.command("provide", json!({"name":"Demo","output":{"stop":true}}))
        .unwrap();
    assert_eq!(e.poll().unwrap().unwrap().tool, "stop")
}

#[test]
fn sleep_interval_and_timeout_are_bounded() {
    for kind in ["sleep", "interval"] {
        let root = tempfile::tempdir().unwrap();
        let mut e = Engine::open(root.path()).unwrap();
        let save = e
            .command(
                "save",
                task(
                    json!({"kind":kind,"seconds":120}),
                    json!([
                        {"tool":"pause","arguments":{},"timeoutSeconds":2}
                    ]),
                ),
            )
            .unwrap();
        let due = save["dueMs"].as_u64().unwrap();
        assert!(e.poll_at(due - 1).unwrap().is_none());
        let call = e.poll_at(due).unwrap().unwrap();
        if kind == "interval" {
            e.finish(&call, Ok(json!({}))).unwrap();
            assert_eq!(status(&mut e), "scheduled");
            assert!(e.next_delay().unwrap() > Duration::ZERO);
        } else {
            assert!(e.poll_at(due + 2000).unwrap().is_none());
            assert!(e.finish(&call, Ok(json!({}))).is_err());
            assert_eq!(status(&mut e), "uncertain");
        }
    }
}

#[test]
fn named_playlists_survive_restart_and_listing_omits_paths() {
    let root = tempfile::tempdir().unwrap();
    let mut e = Engine::open(root.path()).unwrap();
    let items = json!({"name":"Demo","items":["movie.mp4","film.mkv"]});
    e.command("playlist.save", items.clone()).unwrap();
    let mut e = Engine::open(root.path()).unwrap();
    assert_eq!(e.command("playlist.get", named()).unwrap(), items);
    assert!(
        !e.command("list", json!({}))
            .unwrap()
            .to_string()
            .contains("movie")
    );
    e.command("playlist.delete", named()).unwrap();
    assert!(e.command("playlist.get", named()).is_err())
}
