use super::Component;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ViewAction {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub primary: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled_reason: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ViewTab {
    pub id: String,
    pub label: String,
    pub icon: String,
}

pub(super) fn view_icon(icon: &str) -> bool {
    matches!(
        icon,
        "folder"
            | "drive"
            | "tv"
            | "stream"
            | "frames"
            | "play"
            | "settings"
            | "category"
            | "bookmark"
            | "search"
            | "home"
            | "plugin"
    )
}

impl Component {
    pub fn requires_host_35(&self) -> bool {
        matches!(
            self,
            Self::FormScope { .. }
                | Self::Search { .. }
                | Self::TextArea { .. }
                | Self::FieldError { .. }
                | Self::ActionBar { .. }
                | Self::IconTabs { .. }
                | Self::TimeRange { .. }
        )
    }
    pub fn input(&self) -> Option<(&str, &str)> {
        match self {
            Self::Input { id, value, .. }
            | Self::Search { id, value, .. }
            | Self::TextArea { id, value, .. } => Some((id, value)),
            _ => None,
        }
    }
}

/// Seconds, minutes:seconds or hours:minutes:seconds with optional fractional seconds.
pub fn parse_timecode(text: &str) -> Option<u64> {
    let mut parts = text.trim().rsplit(':');
    let seconds = parts.next()?;
    let (whole, fraction) = seconds.split_once('.').unwrap_or((seconds, ""));
    if whole.is_empty()
        || whole
            .bytes()
            .chain(fraction.bytes())
            .any(|c| !c.is_ascii_digit())
        || (seconds.contains('.') && fraction.is_empty())
    {
        return None;
    }
    let seconds = seconds.parse::<f64>().ok()?;
    let minutes = parts.next().map(str::parse::<u64>).transpose().ok()?;
    let hours = parts.next().map(str::parse::<u64>).transpose().ok()?;
    if parts.next().is_some()
        || !(0.0..1e9).contains(&seconds)
        || (minutes.is_some() && seconds >= 60.)
        || (hours.is_some() && minutes? >= 60)
    {
        return None;
    }
    hours
        .unwrap_or_default()
        .checked_mul(3600000)?
        .checked_add(minutes.unwrap_or_default().checked_mul(60000)?)?
        .checked_add((seconds * 1000.).round() as u64)
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum RangeError {
    Start,
    End,
    Reversed,
    OutOfBounds,
    TooShort,
}

/// Hosts can show a local validation error. Guests must check the submitted
/// values again against the duration of the active media.
pub fn validate_time_range(
    start: &str,
    end: &str,
    duration_ms: u64,
    minimum_ms: u64,
) -> Result<(u64, u64), RangeError> {
    let start = parse_timecode(start).ok_or(RangeError::Start)?;
    let end = parse_timecode(end).ok_or(RangeError::End)?;
    if end <= start {
        return Err(RangeError::Reversed);
    }
    if end > duration_ms {
        return Err(RangeError::OutOfBounds);
    }
    if end - start < minimum_ms {
        return Err(RangeError::TooShort);
    }
    Ok((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ViewEvent, ViewRequest, ViewResponse};
    use serde_json::{Value, json};

    fn valid(value: Value) -> bool {
        let Ok(components) = serde_json::from_value::<Vec<Component>>(value) else {
            return false;
        };
        ViewResponse {
            components,
            ..Default::default()
        }
        .validate(&ViewRequest::default(), &[])
        .is_ok()
    }

    #[test]
    fn form_action_ids_are_unique_and_errors_reference_fields() {
        let search = json!({"type":"search","id":"query","value":"","label":"Title","submit":"find","clear":"clear"});
        let draft = json!({"type":"textArea","id":"summary","label":"简介","value":"一\n二"});
        let error = json!({"type":"fieldError","field":"summary","message":"Too long"});
        assert!(valid(json!([search, draft, error])));
        assert!(!valid(json!([search, error])));
        assert!(!valid(
            json!([search,{"type":"button","id":"find","label":"Go"}])
        ));
        assert!(!valid(
            json!([search,{"type":"button","id":"clear","label":"Clear"}])
        ));
        assert!(!valid(
            json!([{"type":"textArea","id":"summary","label":"Summary","value":"a\u{0}"}])
        ));
        assert!(!valid(
            json!([{"type":"textArea","id":"summary","label":"Summary","value":"a".repeat(4097)}])
        ));
        assert!(!valid(
            json!([{"type":"formScope","id":"one"},{"type":"formScope","id":"two"}])
        ));
        let rejected = ViewResponse {
            components: vec![serde_json::from_value(error).unwrap()],
            ..Default::default()
        };
        let mut request = ViewRequest {
            event: ViewEvent::Click { id: "save".into() },
            ..Default::default()
        };
        assert!(rejected.validate(&request, &[]).is_err());
        request.fields.insert("summary".into(), "changed".into());
        assert!(rejected.validate(&request, &[]).is_ok());
    }

    #[test]
    fn footer_is_bounded_and_tabs_use_known_icons() {
        let mut bar = json!({"type":"actionBar","items":[{"id":"a","label":"A","primary":true},{"id":"b","label":"B","disabledReason":"Wait"}]});
        let mut tabs = json!({"type":"iconTabs","items":[{"id":"h","label":"A","icon":"home"},{"id":"s","label":"B","icon":"settings"}],"active":1});
        assert!(valid(json!([tabs, bar])));
        assert!(!valid(json!([bar, bar])));
        tabs["items"][0]["icon"] = json!("../../image");
        assert!(!valid(json!([tabs])));
        bar["items"][1]["primary"] = json!(true);
        assert!(!valid(json!([bar])));
        bar["items"][1]["primary"] = json!(false);
        bar["items"][1]["disabledReason"] = json!("  ");
        assert!(!valid(json!([bar])));
    }

    #[test]
    fn range_only_refs_inputs_and_a_real_submit_action() {
        let start = json!({"type":"input","id":"start","label":"Start","value":"1"});
        let end = json!({"type":"input","id":"end","label":"End","value":"2"});
        let button = json!({"type":"button","id":"export","label":"Export"});
        let mut range = json!({"type":"timeRange","start":"start","end":"end","submit":"export","durationMs":3000,"minimumMs":100});
        assert!(valid(json!([start, end, range, button])));
        assert!(!valid(json!([start, end, range])));
        assert!(!valid(json!([start, range, button])));
        range["end"] = json!("start");
        assert!(!valid(json!([start, end, range, button])));
    }

    #[test]
    fn range_errors_are_specific_and_exact_minimum_is_accepted() {
        let check = |a, b| validate_time_range(a, b, 60000, 100);
        assert_eq!(check("bad", "1"), Err(RangeError::Start));
        assert_eq!(check("1", "1:60"), Err(RangeError::End));
        assert_eq!(check("2", "1"), Err(RangeError::Reversed));
        assert_eq!(check("0", "1:00.001"), Err(RangeError::OutOfBounds));
        assert_eq!(check("0", "0.099"), Err(RangeError::TooShort));
        assert_eq!(check("59.900", "00:01:00"), Ok((59900, 60000)));
        for bad in [
            "1e2",
            "9999999999999999:00:00",
            "NaN",
            "1:60:00",
            "-1",
            "1:01.2.3",
        ] {
            assert_eq!(parse_timecode(bad), None);
        }
    }
}
