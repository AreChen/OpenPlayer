//! Project the standard preferences into a live MCP tool. Never enumerate
//! stored keys, private controls, plugin fields or device identifiers.
use super::entries::{Entry, Kind, Target, shared_entries};
use crate::player::{
    controller::Controller,
    ui_state::{SeekStep, UiState},
};
use openplayer_control::Reply;
use serde_json::{Value, json};

pub(in crate::player) fn tool() -> Value {
    json!({
        "name":"player_settings",
        "description":"Discover live desktop preferences with current values, defaults and constraints. Omit arguments to list, pass key to read, key and value to change one preference. Seek steps take {unit: seconds|frames, amount: integer}. Shortcuts use Ctrl+ArrowRight syntax or null to clear. Change only requested settings.",
        "inputSchema":{"type":"object","additionalProperties":false,"properties":{
            "key":{"type":"string","description":"Stable key returned by this player's live list."},
            "value":{"anyOf":[{"type":["boolean","string","number","null"]},{
                "type":"object","additionalProperties":false,"required":["unit","amount"],
                "properties":{"unit":{"enum":["seconds","frames"]},"amount":{"type":"integer","minimum":1}}
            }]}
        }}
    })
}

fn key(row: &Entry) -> Option<String> {
    match &row.target {
        Target::Native(id) => Some((*id).to_owned()),
        Target::Mouse(gesture) => Some(format!("mouse.{}", json!(gesture).as_str()?)),
        Target::Shortcut(id) => Some(format!("shortcut.{id}")),
        _ => None,
    }
}

fn step_value(step: SeekStep) -> Value {
    json!({"unit":if step.by_frames {"frames"}else{"seconds"}, "amount":step.amount()})
}

fn describe(row: &Entry) -> Option<Value> {
    let mut item = json!({"key":key(row)?,"section":row.section.id(),"label":row.title.as_ref(),
        "value":row.current,"default":row.default});
    item["schema"] = match &row.kind {
        Kind::Percent(r) => {
            json!({"type":"integer","minimum":r.min,"maximum":r.max,"multipleOf":1,"unit":"percent"})
        }
        Kind::Switch => json!({"type":"boolean"}),
        Kind::Options(options) => {
            json!({"enum":options.iter().map(|o| &o.value).collect::<Vec<_>>()})
        }
        Kind::Slider { min, max, .. } => {
            json!({"type":if row.default.is_null(){json!(["number","null"])}else{json!("number")},"minimum":min,"maximum":max})
        }
        Kind::Seek(_) => {
            item["value"] = step_value(serde_json::from_value(row.current.clone()).ok()?);
            item["default"] = step_value(serde_json::from_value(row.default.clone()).ok()?);
            json!({"type":"object","minimumAmount":1,"maximumByUnit":{"seconds":SeekStep::MAX_SECONDS,"frames":SeekStep::MAX_FRAMES}})
        }
        Kind::Shortcut => json!({"type":["string","null"],"example":"Ctrl+ArrowRight"}),
        Kind::Detail => return None,
    };
    Some(item)
}

// Accept the portable spelling produced by the native shortcut recorder.
// Do not silently unbind another action, including a plugin shortcut.
fn valid_chord(s: &str) -> bool {
    let mut key = s;
    for prefix in ["Ctrl+", "Meta+", "Alt+", "Shift+"] {
        key = key.strip_prefix(prefix).unwrap_or(key);
    }
    matches!(
        key,
        "Space"
            | "ArrowLeft"
            | "ArrowRight"
            | "ArrowUp"
            | "ArrowDown"
            | "Enter"
            | "Backspace"
            | "Delete"
            | "Tab"
            | "Home"
            | "End"
            | "PageUp"
            | "PageDown"
    ) || (key.len() == 1
        && key.as_bytes()[0].is_ascii_graphic()
        && !key.as_bytes()[0].is_ascii_lowercase())
        || key.strip_prefix('F').is_some_and(|v| {
            !v.starts_with('0') && v.parse::<u8>().is_ok_and(|n| (1..=24).contains(&n))
        })
}

fn validate(row: &Entry, value: &Value, ui: &UiState) -> Option<Value> {
    match (&row.kind, &row.target) {
        (Kind::Percent(range), _) if range.contains(value.as_u64()?) => Some(value.clone()),
        (Kind::Switch, _) if value.is_boolean() => Some(value.clone()),
        (Kind::Options(options), _) if options.iter().any(|o| o.value == *value) => {
            Some(value.clone())
        }
        (Kind::Slider { min, max, .. }, _)
            if value.as_f64().is_some_and(|n| (*min..=*max).contains(&n))
                || (value.is_null() && row.default.is_null()) =>
        {
            Some(value.clone())
        }
        (Kind::Seek(i), _) if value.as_object()?.len() == 2 => {
            let mut step = ui.seek_steps[*i];
            step.by_frames = match value["unit"].as_str()? {
                "frames" => true,
                "seconds" => false,
                _ => return None,
            };
            let n = u16::try_from(value["amount"].as_u64()?).ok()?;
            (1..=step.max_amount())
                .contains(&n)
                .then(|| json!(step.with_amount(n)))
        }
        (Kind::Shortcut, Target::Shortcut(id)) => {
            if !value.is_null() {
                let chord = value.as_str()?;
                if !valid_chord(chord)
                    || ui
                        .shortcut_bindings
                        .iter()
                        .any(|(other, c)| other != id && c == chord)
                {
                    return None;
                }
            }
            Some(value.clone())
        }
        _ => None,
    }
}

pub(in crate::player) fn request(controller: &mut Controller, args: &Value) -> Reply {
    if controller.control_blocked() {
        return Err("Private session".into());
    }
    if !args
        .as_object()
        .is_some_and(|obj| obj.keys().all(|k| matches!(k.as_str(), "key" | "value")))
    {
        return Err("Expected key and optional value".into());
    }
    let ui = controller.snapshot();
    let rows = shared_entries(&ui);
    if args.get("key").is_none() && args.get("value").is_none() {
        return Ok(json!({"settings":rows.iter().filter_map(describe).collect::<Vec<_>>()}));
    }
    let name = args["key"].as_str().ok_or("Missing setting key")?;
    let matches = |r: &&Entry| key(r).as_deref() == Some(name);
    let row = rows
        .iter()
        .find(matches)
        .ok_or("Unknown or unavailable setting")?;
    let current = describe(row).ok_or("Unsupported preference")?;
    let Some(input) = args.get("value") else {
        return Ok(current);
    };
    let value = validate(row, input, &ui)
        .ok_or("Invalid value or shortcut conflict. Read the preference first.")?;
    if current["value"] == *input {
        return Ok(current);
    }
    let result = match &row.target {
        Target::Native(id @ ("titlebarOpacity" | "transportOpacity")) if value.is_null() => {
            controller.reset_opacity(*id == "titlebarOpacity");
            Ok(())
        }
        Target::Native(id) => controller.control_setting(id, value),
        Target::Mouse(gesture) => {
            controller.control_setting("assignMouse", json!([gesture, value]))
        }
        Target::Shortcut(id) => controller.control_setting("assignShortcut", json!([id, value])),
        _ => return Err("Unsupported preference".into()),
    };
    result.map_err(|_| "Could not apply setting")?;
    shared_entries(&controller.snapshot())
        .iter()
        .find(matches)
        .and_then(describe)
        .ok_or_else(|| "Preference no longer available".into())
}
