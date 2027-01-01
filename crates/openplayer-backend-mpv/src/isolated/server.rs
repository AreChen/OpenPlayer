use super::*;
use openplayer_isolation::{Pipe, Signal};

fn code(err: Error) -> i32 {
    if let Error::Raw(raw) = err {
        raw
    } else {
        libmpv2::mpv_error::Generic
    }
}

fn track_snapshot(tracks: impl Iterator<Item = crate::Track>) -> Result<Value> {
    // Even if each byte expands to a six-byte JSON escape, this leaves
    // 256 KiB of the 1 MiB control packet for up to 1,000 track records.
    let mut budget = 128 * 1024_usize;
    let mut out = Vec::new();
    for track in tracks {
        let bytes = track.kind.len()
            + track.title.as_ref().map_or(0, String::len)
            + track.language.as_ref().map_or(0, String::len)
            + track.codec.as_ref().map_or(0, String::len);
        budget = budget.checked_sub(bytes).ok_or_else(failed)?;
        out.push(WireTrack(track));
    }
    Ok(Value::Tracks(out))
}

#[test]
fn a_large_track_list_can_fall_back_to_individual_properties() {
    let mut track = crate::Track {
        id: 1,
        kind: "sub".into(),
        title: Some("简中".into()),
        language: None,
        codec: Some("ass".into()),
        selected: true,
    };
    let Value::Tracks(tracks) = track_snapshot(std::iter::once(track.clone())).unwrap() else {
        panic!("missing tracks");
    };
    assert_eq!(tracks[0].0, track);
    track.title = Some("\u{1}".repeat(64 * 1024));
    assert!(track_snapshot(std::iter::repeat_n(track, 2)).is_err());
}

fn changes(mpv: &Direct) -> Value {
    let mut out = vec![];
    for _ in 0..48 {
        let Some(event) = mpv.wait_event(0.) else {
            break;
        };
        let change = match event {
            Err(e) => Change::Error(code(e)),
            Ok(Event::StartFile) => Change::Start,
            Ok(Event::EndFile(reason)) => Change::End(reason),
            Ok(Event::FileLoaded) => Change::Loaded,
            Ok(Event::VideoReconfig) => Change::Video,
            Ok(Event::AudioReconfig) => Change::Audio,
            Ok(Event::Seek) => Change::Seek,
            Ok(Event::PlaybackRestart) => Change::Restart,
            Ok(Event::QueueOverflow) => Change::Overflow,
            Ok(Event::Shutdown) => Change::Shutdown,
            Ok(Event::PropertyChange {
                name,
                reply_userdata,
                ..
            }) => Change::Property(name.into(), reply_userdata),
            _ => continue,
        };
        out.push(change);
    }
    Value::Changes(out)
}

pub struct Server {
    clients: HashMap<u32, Direct>,
    next: u32,
    mpv: Arc<Mpv>,
    leases: Vec<input::Lease>,
}

impl Server {
    pub fn new(mpv: Arc<Mpv>) -> anyhow::Result<Self> {
        input::register(&mpv)?;
        Ok(Self {
            clients: HashMap::new(),
            next: 0,
            mpv,
            leases: Vec::new(),
        })
    }

    pub fn dispatch(&mut self, request: Control, pipe: &mut Pipe) -> anyhow::Result<()> {
        self.dispatch_with_events(request, pipe).map(drop)
    }

    /// Let a renderer react to the same events the controller received.
    /// No second event client, synchronous property read or extra IPC.
    pub fn dispatch_with_events(
        &mut self,
        request: Control,
        pipe: &mut Pipe,
    ) -> anyhow::Result<Vec<Change>> {
        let reply = self.execute(request).map_err(code);
        pipe.send(&reply)?;
        Ok(match reply {
            Ok(Value::Changes(changes)) => changes,
            _ => Vec::new(),
        })
    }

    fn execute(&mut self, Control { client, op }: Control) -> Result<Value> {
        let mpv = if client == 0 {
            crate::local(&self.mpv)
        } else {
            self.clients.get(&client).ok_or_else(failed)?
        };
        match op {
            Operation::DecodeMetrics => {
                return Ok(Value::DecodeMetrics(crate::read_decode_metrics(mpv)));
            }
            Operation::CaptionSample { speech } => {
                return Ok(Value::CaptionSample(crate::read_caption_sample(
                    mpv, speech,
                )));
            }
            Operation::Tracks => return track_snapshot(crate::read_tracks(&self.mpv)),
            Operation::Clock(ended) => {
                let sample = crate::clock(&self.mpv, ended);
                return Ok(Value::Clock {
                    eof: sample.eof,
                    paused: sample.paused,
                    buffering: sample.buffering,
                    seeking: sample.seeking,
                    position: sample.position,
                    duration: sample.duration,
                });
            }
            Operation::Get(name, kind) => {
                let value = match kind {
                    Kind::Text => Value::Text(mpv.get_property(&name)?),
                    Kind::Flag => Value::Flag(mpv.get_property(&name)?),
                    Kind::Number => Value::Number(mpv.get_property(&name)?),
                    Kind::Integer => Value::Integer(mpv.get_property(&name)?),
                };
                if matches!(&value,Value::Text(v) if v.len()>128*1024)
                    || matches!(&value,Value::Number(v) if !v.is_finite())
                {
                    return Err(failed());
                }
                return Ok(value);
            }
            Operation::Set(name, value) => match value {
                Value::Text(v) => mpv.set_property(&name, v.as_str())?,
                Value::Flag(v) => mpv.set_property(&name, v)?,
                Value::Integer(v) => mpv.set_property(&name, v)?,
                Value::Number(v) => mpv.set_property(&name, v)?,
                _ => return Err(failed()),
            },
            Operation::Load(name, source, mut args) => {
                let lease = source.receive().map_err(|_| failed())?;
                let url = lease.0.to_string_lossy().into_owned();
                args.insert(0, url.clone());
                mpv.command(&name, &args.iter().map(String::as_str).collect::<Vec<_>>())?;
                if name == "loadfile" {
                    self.leases.clear();
                }
                self.leases.push(lease);
                return Ok(Value::Text(url));
            }
            Operation::Command(name, args) => {
                mpv.command(&name, &args.iter().map(String::as_str).collect::<Vec<_>>())?
            }
            Operation::Events => return Ok(changes(mpv)),
            Operation::Observe(name, kind, id) => mpv.observe_property(&name, kind.raw(), id)?,
            Operation::Client => {
                self.next = self.next.checked_add(1).ok_or_else(failed)?;
                self.clients.insert(self.next, mpv.create_client(None)?);
                return Ok(Value::Integer(self.next.into()));
            }
            Operation::Signal(handle) => {
                let client = self.clients.get_mut(&client).ok_or_else(failed)?;
                // SAFETY: the broker sends a freshly duplicated event handle.
                #[cfg(windows)]
                let signal = unsafe { Signal::receive(handle) };
                #[cfg(unix)]
                let signal = Signal::receive(handle).map_err(|_| failed())?;
                client.set_wakeup_callback(move || signal.wake());
            }
            Operation::Close => {
                if let Some(mut other) = self.clients.remove(&client) {
                    other.set_wakeup_callback(|| {});
                }
            }
            Operation::Measure(args) => {
                let coords = crate::overlay::bounds(
                    mpv,
                    &args.iter().map(String::as_str).collect::<Vec<_>>(),
                )
                .ok_or_else(failed)?;
                return Ok(Value::Bounds(coords));
            }
        }
        Ok(Value::Done)
    }
}
