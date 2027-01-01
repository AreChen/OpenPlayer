//! Typed client for the subset of libmpv used by OpenPlayer. No
//! native structs, borrowed strings or pointers are serialized. Local contexts
//! are used by workers, OSD-only renderers and the network compatibility path.
pub mod input;
mod server;
use crate::DecodePath;
pub use crate::decode::VulkanDecoder;
use libmpv2::{
    Error, Format, Mpv as Direct, Result,
    events::{Event, PropertyData},
};
use openplayer_isolation::{Subscription, Worker};
use serde::{Deserialize, Serialize};
pub use server::Server;
use std::{
    collections::{HashMap, VecDeque},
    path::Path,
    sync::{Arc, Mutex},
};

fn failed() -> Error {
    Error::Raw(libmpv2::mpv_error::Generic)
}

#[derive(Serialize, Deserialize)]
pub enum Message<T> {
    Control(Control),
    Render(T),
}

#[derive(Serialize, Deserialize)]
pub struct Control {
    client: u32,
    op: Operation,
}

#[cfg(test)]
#[test]
fn render_paths_change_only_automatic_hardware_selection() {
    use DecodePath::{VideoToolbox, Vulkan};
    use VulkanDecoder::{Automatic, Native, Nvdec, VaApi};
    for (path, order) in [
        (Vulkan(Automatic), "vaapi,nvdec,vulkan,auto-copy"),
        (Vulkan(Native), "vulkan,vaapi,nvdec,auto-copy"),
        (Vulkan(VaApi), "vaapi,vulkan,auto-copy"),
        (Vulkan(Nvdec), "nvdec,vulkan,auto-copy"),
        (VideoToolbox, "videotoolbox,auto-copy"),
    ] {
        for (name, before, expected) in [
            ("hwdec", crate::AUTO_HWDEC, order),
            ("hwdec", "no", "no"),
            ("hwdec", "vaapi-copy", "vaapi-copy"),
            ("hwdec", "nvdec-copy", "nvdec-copy"),
            ("other", crate::AUTO_HWDEC, crate::AUTO_HWDEC),
        ] {
            let control = Control {
                client: 0,
                op: Operation::Set(name.into(), Value::Text(before.into())),
            }
            .with_automatic_decoder(path);
            let Operation::Set(property, Value::Text(value)) = control.op else {
                panic!("lost a property setting");
            };
            assert_eq!(name, property);
            assert_eq!(expected, value);
        }
    }
}

#[cfg(test)]
#[test]
fn windows_vulkan_rewrites_only_automatic_hwdec() {
    for (name, before, expected) in [
        (
            "hwdec",
            DecodePath::windows(false).hwdec(),
            DecodePath::WindowsVulkan {
                prefer_video: false,
            }
            .hwdec(),
        ),
        (
            "hwdec",
            DecodePath::windows(true).hwdec(),
            DecodePath::WindowsVulkan { prefer_video: true }.hwdec(),
        ),
        ("hwdec", "no", "no"),
        ("hwdec", "d3d11va-copy", "d3d11va-copy"),
        ("hwdec", "vulkan-copy", "vulkan-copy"),
        ("other", "auto-safe", "auto-safe"),
    ] {
        let control = Control {
            client: 1,
            op: Operation::Set(name.into(), Value::Text(before.into())),
        }
        .with_windows_vulkan();
        let Operation::Set(property, Value::Text(value)) = control.op else {
            panic!("lost property")
        };
        assert_eq!(property, name);
        assert_eq!(value, expected);
    }
}

impl Control {
    #[cfg(any(test, windows))]
    pub fn with_windows_vulkan(mut self) -> Self {
        if let Operation::Set(name, Value::Text(value)) = &mut self.op
            && name == "hwdec"
        {
            for prefer_video in [false, true] {
                if value == DecodePath::windows(prefer_video).hwdec() {
                    *value = DecodePath::WindowsVulkan { prefer_video }.hwdec().into();
                    break;
                }
            }
        }
        self
    }

    /// Apply only after successful interop negotiation. Preserve software mode
    /// and explicit decoder choices, including those made by plugins.
    #[cfg(any(test, target_os = "linux", target_os = "macos"))]
    fn with_automatic_decoder(mut self, path: DecodePath) -> Self {
        if let Operation::Set(name, Value::Text(value)) = &mut self.op
            && name == "hwdec"
            && value == crate::AUTO_HWDEC
        {
            *value = path.hwdec().into();
        }
        self
    }

    #[cfg(target_os = "macos")]
    pub fn with_videotoolbox(self) -> Self {
        self.with_automatic_decoder(DecodePath::VideoToolbox)
    }

    #[cfg(target_os = "linux")]
    pub fn with_vulkan_decode(self, decoder: VulkanDecoder) -> Self {
        self.with_automatic_decoder(DecodePath::Vulkan(decoder))
    }
}

#[derive(Serialize, Deserialize)]
enum Operation {
    Clock(bool),
    DecodeMetrics,
    CaptionSample { speech: bool },
    Tracks,
    Get(String, Kind),
    Set(String, Value),
    Command(String, Vec<String>),
    Load(String, input::Input, Vec<String>),
    Events,
    Observe(String, Kind, u64),
    Signal(usize),
    Client,
    Close,
    Measure(Vec<String>),
}

#[derive(Serialize, Deserialize)]
pub enum Value {
    CaptionSample(Option<crate::CaptionSample>),
    DecodeMetrics(crate::DecodeMetrics),
    Clock {
        eof: bool,
        paused: bool,
        buffering: bool,
        seeking: bool,
        position: Option<f64>,
        duration: Option<f64>,
    },
    Tracks(Vec<WireTrack>),
    Number(f64),
    Integer(i64),
    Flag(bool),
    Text(String),
    Changes(Vec<Change>),
    Bounds([f64; 4]),
    Done,
}

// Keep the internal IPC representation out of the public media model.
#[derive(Serialize, Deserialize)]
pub struct WireTrack(#[serde(with = "TrackFields")] crate::Track);

#[derive(Serialize, Deserialize)]
#[serde(remote = "crate::Track")]
struct TrackFields {
    id: i32,
    kind: String,
    title: Option<String>,
    language: Option<String>,
    codec: Option<String>,
    selected: bool,
}

#[derive(Serialize, Deserialize)]
pub enum Kind {
    Number,
    Integer,
    Flag,
    Text,
}

impl Kind {
    fn raw(self) -> Format {
        match self {
            Self::Number => Format::Double,
            Self::Integer => Format::Int64,
            Self::Flag => Format::Flag,
            Self::Text => Format::String,
        }
    }
}

pub trait ReadValue: libmpv2::GetData {
    const KIND: Kind;
    fn from_value(value: Value) -> Result<Self>;
}

pub trait WriteValue: libmpv2::SetData {
    fn into_value(self) -> Value;
}

macro_rules! scalar {
    ($type:ty, $variant:ident) => {
        impl ReadValue for $type {
            const KIND: Kind = Kind::$variant;
            fn from_value(value: Value) -> Result<Self> {
                if let Value::$variant(v) = value {
                    Ok(v)
                } else {
                    Err(failed())
                }
            }
        }
        impl WriteValue for $type {
            fn into_value(self) -> Value {
                Value::$variant(self)
            }
        }
    };
}
scalar!(f64, Number);
scalar!(i64, Integer);
scalar!(bool, Flag);
scalar!(String, Text);
impl WriteValue for &str {
    fn into_value(self) -> Value {
        Value::Text(self.into())
    }
}

#[derive(Serialize, Deserialize)]
pub enum Change {
    Start,
    End(u32),
    Loaded,
    Video,
    Audio,
    Seek,
    Restart,
    Overflow,
    Shutdown,
    Property(String, u64),
    Error(i32),
}

impl Change {
    // Return only the fixed set of property names observed by the UI.
    // The host coalesces notifications, then reads the current value once.
    fn event(self) -> Result<Event<'static>> {
        Ok(match self {
            Self::Start => Event::StartFile,
            Self::End(reason) => Event::EndFile(reason),
            Self::Loaded => Event::FileLoaded,
            Self::Video => Event::VideoReconfig,
            Self::Audio => Event::AudioReconfig,
            Self::Seek => Event::Seek,
            Self::Restart => Event::PlaybackRestart,
            Self::Shutdown => Event::Shutdown,
            Self::Overflow => Event::QueueOverflow,
            Self::Error(code) => return Err(Error::Raw(code)),
            Self::Property(name, reply_userdata) => {
                let name = [
                    "sid",
                    "current-tracks/sub/codec",
                    "sub-text",
                    "sub-visibility",
                    "seeking",
                    "osd-width",
                    "osd-height",
                ]
                .into_iter()
                .find(|n| *n == name)
                .unwrap_or("changed");
                Event::PropertyChange {
                    name,
                    change: PropertyData::None,
                    reply_userdata,
                }
            }
        })
    }
}

struct GrantedPath {
    path: String,
    #[cfg(target_os = "linux")]
    media: Option<std::fs::File>,
}

struct Connection {
    worker: Arc<Worker>,
    // Map worker-only stream IDs to host-authorized paths. Never interpret a
    // string supplied by a decoder as permission to open another local file.
    paths: Mutex<HashMap<String, GrantedPath>>,
}

struct Remote {
    shared: Arc<Connection>,
    client: u32,
    notices: Option<Subscription>,
    pending: Mutex<VecDeque<Change>>,
}

impl Remote {
    fn new(shared: Arc<Connection>, client: u32) -> Self {
        Self {
            shared,
            client,
            notices: None,
            pending: Mutex::default(),
        }
    }
    fn call(&self, op: Operation) -> Result<Value> {
        let request = Message::<()>::Control(Control {
            client: self.client,
            op,
        });
        self.shared
            .worker
            .request::<std::result::Result<Value, i32>>(&request)
            .map_err(|_| failed())?
            .map_err(Error::Raw)
    }
    fn command(&self, name: &str, args: &[&str]) -> Result<()> {
        if matches!(name, "loadfile" | "sub-add" | "audio-add") {
            let (path, rest) = args.split_first().ok_or_else(failed)?;
            #[cfg(target_os = "linux")]
            let (input, file) =
                input::Input::playback(&self.shared.worker.process, Path::new(path))
                    .map_err(|_| Error::Raw(libmpv2::mpv_error::LoadingFailed))?;
            #[cfg(not(target_os = "linux"))]
            let input = input::Input::open(&self.shared.worker.process, Path::new(path))
                .map_err(|_| Error::Raw(libmpv2::mpv_error::LoadingFailed))?;
            let response = self.call(Operation::Load(
                name.into(),
                input,
                rest.iter().map(|s| s.to_string()).collect(),
            ))?;
            let Value::Text(url) = response else {
                return Err(failed());
            };
            let mut paths = self.shared.paths.lock().map_err(|_| failed())?;
            if name == "loadfile" {
                paths.clear()
            }
            paths.insert(
                url,
                GrantedPath {
                    path: path.to_string(),
                    #[cfg(target_os = "linux")]
                    media: (name == "loadfile").then_some(file),
                },
            );
        } else {
            self.call(Operation::Command(
                name.into(),
                args.iter().map(|s| s.to_string()).collect(),
            ))?;
        }
        Ok(())
    }

    fn property<T: ReadValue>(&self, name: &str) -> Result<T> {
        let mut result = self.call(Operation::Get(name.into(), T::KIND))?;
        if (name == "path" || name.ends_with("/external-filename"))
            && let Value::Text(value) = &mut result
        {
            *value = self
                .shared
                .paths
                .lock()
                .map_err(|_| failed())?
                .get(value)
                .map(|grant| grant.path.clone())
                .ok_or_else(failed)?;
        }
        T::from_value(result)
    }

    fn event(&self) -> Result<Option<Change>> {
        let mut queue = self.pending.lock().map_err(|_| failed())?;
        if queue.is_empty() {
            let Value::Changes(batch) = self.call(Operation::Events)? else {
                return Err(failed());
            };
            queue.extend(batch.into_iter().take(48));
        }
        Ok(queue.pop_front())
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        if self.client != 0 && self.shared.worker.process.running() {
            let _ = self.call(Operation::Close);
        }
    }
}

enum Inner {
    Local(Direct),
    Remote(Box<Remote>),
}

pub struct Mpv(Inner);

impl Mpv {
    // A normal file needs one round trip instead of six per track. Large
    // metadata can still use the existing bounded single-property protocol.
    pub(crate) fn remote_tracks(&self) -> Option<Vec<crate::Track>> {
        let Inner::Remote(remote) = &self.0 else {
            return None;
        };
        if remote.client != 0 {
            return None;
        }
        let Value::Tracks(tracks) = remote.call(Operation::Tracks).ok()? else {
            return None;
        };
        (tracks.len() <= crate::MAX_TRACKS as usize)
            .then(|| tracks.into_iter().map(|t| t.0).collect())
    }

    pub(crate) fn remote_decode_metrics(&self) -> Option<crate::DecodeMetrics> {
        let Inner::Remote(remote) = &self.0 else {
            return None;
        };
        match remote.call(Operation::DecodeMetrics).ok()? {
            Value::DecodeMetrics(metrics) => Some(metrics),
            _ => None,
        }
    }

    pub(crate) fn remote_caption_sample(&self, speech: bool) -> Option<crate::CaptionSample> {
        let Inner::Remote(remote) = &self.0 else {
            return None;
        };
        match remote.call(Operation::CaptionSample { speech }).ok()? {
            Value::CaptionSample(sample) => sample,
            _ => None,
        }
    }

    // A single clock sample per poll avoids six synchronous IPC round trips.
    pub(crate) fn remote_clock(&self, ended: bool) -> Result<crate::ClockSample> {
        let Inner::Remote(remote) = &self.0 else {
            return Err(failed());
        };
        let Value::Clock {
            eof,
            paused,
            buffering,
            seeking,
            position,
            duration,
        } = remote.call(Operation::Clock(ended))?
        else {
            return Err(failed());
        };
        Ok(crate::ClockSample {
            eof,
            paused,
            buffering,
            seeking,
            position,
            duration,
        })
    }

    pub fn local(&self) -> Option<&Direct> {
        match &self.0 {
            Inner::Local(mpv) => Some(mpv),
            Inner::Remote(_) => None,
        }
    }

    pub fn remote(worker: Arc<Worker>) -> Self {
        let connection = Arc::new(Connection {
            worker,
            paths: Mutex::default(),
        });
        Self(Inner::Remote(Box::new(Remote::new(connection, 0))))
    }

    pub fn isolated(&self) -> bool {
        matches!(self.0, Inner::Remote(_))
    }

    /// Clone the existing read grant, never a path returned by the decoder.
    #[cfg(target_os = "linux")]
    pub fn recording_input(&self, source: &str) -> Option<std::fs::File> {
        let Inner::Remote(remote) = &self.0 else {
            return None;
        };
        let paths = remote.shared.paths.lock().ok()?;
        paths
            .values()
            .find(|g| g.media.is_some() && g.path == source)?
            .media
            .as_ref()?
            .try_clone()
            .ok()
    }

    /// Share the playback connection with the Unix software renderer.
    #[cfg(unix)]
    pub fn worker(&self) -> Option<Arc<Worker>> {
        match &self.0 {
            Inner::Local(_) => None,
            Inner::Remote(client) => Some(client.shared.worker.clone()),
        }
    }

    pub fn alive(&self) -> bool {
        match &self.0 {
            Inner::Local(_) => true,
            Inner::Remote(client) => client.shared.worker.process.running(),
        }
    }

    pub fn with_initializer(f: impl FnOnce(libmpv2::MpvInitializer) -> Result<()>) -> Result<Self> {
        Direct::with_initializer(f).map(|m| Self(Inner::Local(m)))
    }

    pub fn command(&self, name: &str, args: &[&str]) -> Result<()> {
        match &self.0 {
            Inner::Local(mpv) => mpv.command(name, args),
            Inner::Remote(client) => client.command(name, args),
        }
    }

    pub fn set_property<T: WriteValue>(&self, name: &str, value: T) -> Result<()> {
        match &self.0 {
            Inner::Local(mpv) => mpv.set_property(name, value),
            Inner::Remote(client) => client
                .call(Operation::Set(name.into(), value.into_value()))
                .map(drop),
        }
    }

    pub fn get_property<T: ReadValue>(&self, name: &str) -> Result<T> {
        match &self.0 {
            Inner::Local(mpv) => mpv.get_property(name),
            Inner::Remote(client) => client.property(name),
        }
    }

    pub fn create_client(&self, name: Option<&str>) -> Result<Self> {
        match &self.0 {
            Inner::Local(mpv) => mpv.create_client(name).map(|m| Self(Inner::Local(m))),
            Inner::Remote(remote) => {
                let Value::Integer(id) = remote.call(Operation::Client)? else {
                    return Err(failed());
                };
                let id = u32::try_from(id).map_err(|_| failed())?;
                Ok(Self(Inner::Remote(Box::new(Remote::new(
                    remote.shared.clone(),
                    id,
                )))))
            }
        }
    }

    pub fn wait_event(&self, timeout: f64) -> Option<Result<Event<'_>>> {
        match &self.0 {
            Inner::Local(mpv) => mpv.wait_event(timeout),
            Inner::Remote(client) => client
                .event()
                .transpose()
                .map(|e| e.and_then(Change::event)),
        }
    }

    pub fn observe_property(&self, name: &str, format: Format, id: u64) -> Result<()> {
        match &self.0 {
            Inner::Local(mpv) => mpv.observe_property(name, format, id),
            Inner::Remote(client) => {
                let kind = match format {
                    Format::String => Kind::Text,
                    Format::Flag => Kind::Flag,
                    Format::Double => Kind::Number,
                    Format::Int64 => Kind::Integer,
                    _ => return Err(failed()),
                };
                client
                    .call(Operation::Observe(name.into(), kind, id))
                    .map(drop)
            }
        }
    }

    pub fn set_wakeup_callback(&mut self, callback: impl Fn() + Send + 'static) {
        match &mut self.0 {
            Inner::Local(mpv) => mpv.set_wakeup_callback(callback),
            Inner::Remote(client) => {
                if let Ok((subscription, signal)) =
                    Subscription::new(&client.shared.worker.process, callback)
                    && client.call(Operation::Signal(signal)).is_ok()
                {
                    client.notices = Some(subscription);
                }
            }
        }
    }

    pub fn overlay_bounds(&self, args: &[&str]) -> Option<[f64; 4]> {
        match &self.0 {
            Inner::Local(mpv) => crate::overlay::bounds(mpv, args),
            Inner::Remote(client) => {
                let Value::Bounds(values) = client
                    .call(Operation::Measure(
                        args.iter().map(|s| s.to_string()).collect(),
                    ))
                    .ok()?
                else {
                    return None;
                };
                values
                    .iter()
                    .all(|x| x.is_finite() && x.abs() < 1e6)
                    .then_some(values)
            }
        }
    }
}
