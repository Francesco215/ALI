//! Read-only USB subset of the published ZMK Studio protobuf API.
//! https://github.com/zmkfirmware/zmk-studio-messages/tree/main/proto/zmk

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{BufReader, ErrorKind, Read as _, Write as _};
use std::os::fd::AsRawFd as _;
use std::time::{Duration, Instant};

use prost::Message;
use serde::{Deserialize, Serialize};

use crate::{Error, usb};

const START: u8 = 0xab;
const ESCAPE: u8 = 0xac;
const END: u8 = 0xad;
const MAX_FRAME: usize = 64 * 1024;

#[derive(Deserialize, Serialize)]
pub struct Snapshot {
    pub name: String,
    pub layers: Vec<Layer>,
    pub layout: Option<Layout>,
    pub behaviors: BTreeMap<i32, String>,
    #[serde(default)]
    pub layer_chords: Vec<LayerChord>,
}

#[derive(Message, Deserialize, Serialize)]
pub struct LayerChord {
    #[prost(uint32, tag = "1")]
    pub layer: u32,
    #[prost(uint32, repeated, tag = "2")]
    pub positions: Vec<u32>,
}

#[derive(Message)]
struct LayerChords {
    #[prost(message, repeated, tag = "1")]
    chords: Vec<LayerChord>,
}

#[derive(Message, Deserialize, Serialize)]
pub struct Layer {
    #[prost(uint32, tag = "1")]
    pub id: u32,
    #[prost(string, tag = "2")]
    pub name: String,
    #[prost(message, repeated, tag = "3")]
    pub bindings: Vec<Binding>,
}

#[derive(Message, Deserialize, Serialize)]
pub struct Binding {
    #[prost(sint32, tag = "1")]
    pub behavior_id: i32,
    #[prost(uint32, tag = "2")]
    pub param1: u32,
    #[prost(uint32, tag = "3")]
    pub param2: u32,
}

#[derive(Message, Deserialize, Serialize)]
pub struct Layout {
    #[prost(string, tag = "1")]
    pub name: String,
    #[prost(message, repeated, tag = "2")]
    pub keys: Vec<Key>,
}

#[derive(Message, Deserialize, Serialize)]
pub struct Key {
    #[prost(sint32, tag = "1")]
    pub width: i32,
    #[prost(sint32, tag = "2")]
    pub height: i32,
    #[prost(sint32, tag = "3")]
    pub x: i32,
    #[prost(sint32, tag = "4")]
    pub y: i32,
    #[prost(sint32, tag = "5")]
    pub rotation: i32,
    #[prost(sint32, tag = "6")]
    pub origin_x: i32,
    #[prost(sint32, tag = "7")]
    pub origin_y: i32,
}

#[derive(Message)]
struct Envelope {
    #[prost(message, optional, tag = "1")]
    response: Option<Response>,
    #[prost(message, optional, tag = "2")]
    notification: Option<Notification>,
}

#[derive(Message)]
struct Notification {
    #[prost(message, optional, tag = "5")]
    keymap: Option<LayerNotification>,
}

#[derive(Message)]
struct LayerNotification {
    #[prost(uint32, optional, tag = "100")]
    active_layer: Option<u32>,
}

#[derive(Message)]
struct Response {
    #[prost(uint32, tag = "1")]
    id: u32,
    #[prost(message, optional, tag = "2")]
    meta: Option<Meta>,
    #[prost(message, optional, tag = "3")]
    core: Option<Core>,
    #[prost(message, optional, tag = "4")]
    behaviors: Option<Behaviors>,
    #[prost(message, optional, tag = "5")]
    keymap: Option<KeymapResponse>,
}

#[derive(Message)]
struct Meta {
    #[prost(uint32, optional, tag = "2")]
    error: Option<u32>,
}

#[derive(Message)]
struct Core {
    #[prost(message, optional, tag = "1")]
    device: Option<Device>,
}

#[derive(Message)]
struct Device {
    #[prost(string, tag = "1")]
    name: String,
}

#[derive(Message)]
struct Behaviors {
    #[prost(message, optional, tag = "2")]
    details: Option<BehaviorDetails>,
}

#[derive(Message)]
struct BehaviorDetails {
    #[prost(string, tag = "2")]
    name: String,
}

#[derive(Message)]
struct KeymapResponse {
    #[prost(message, optional, tag = "1")]
    keymap: Option<Keymap>,
    #[prost(message, optional, tag = "6")]
    layouts: Option<Layouts>,
    #[prost(uint32, optional, tag = "100")]
    active_layer: Option<u32>,
    #[prost(message, optional, tag = "101")]
    layer_chords: Option<LayerChords>,
}

#[derive(Message)]
struct Keymap {
    #[prost(message, repeated, tag = "1")]
    layers: Vec<Layer>,
}

#[derive(Message)]
struct Layouts {
    #[prost(uint32, tag = "1")]
    active: u32,
    #[prost(message, repeated, tag = "2")]
    layouts: Vec<Layout>,
}

/// Query the connected keyboard over USB. No settings are written to the device.
pub fn read() -> Result<Snapshot, Error> {
    connect(&usb::UsbIds::default(), false)?.read_snapshot()
}

/// Read the installed keymap and receive live layer IDs for a bounded time.
/// On stock firmware the initial layer is unknown and the stream ends after the snapshot.
pub fn watch_layout(
    ids: &usb::UsbIds,
    visible_for: Duration,
    snapshot_ready: impl FnOnce(Snapshot, Option<u32>),
    mut layer_changed: impl FnMut(u32),
) -> Result<(), Error> {
    let mut connection = connect(ids, true)?;
    let mut snapshot = connection.read_snapshot()?;
    snapshot.layer_chords = connection.layer_chords();
    let active = connection.active_layer();
    snapshot_ready(snapshot, active);
    if let Some(mut current) = active {
        let end = Instant::now() + visible_for;
        while let Some(layer) = connection.next_layer(end)? {
            if layer != current {
                current = layer;
                layer_changed(layer);
            }
        }
    }
    Ok(())
}

fn connect(ids: &usb::UsbIds, require_unique: bool) -> Result<Connection, Error> {
    let mut ports = usb::find_ports(ids).into_iter();
    let port = ports.next().ok_or_else(|| Error::new(
        "Connect your keyboard with a USB data cable, then try again. For a split keyboard, use the main half."
    ))?;
    if require_unique && ports.next().is_some() {
        return Err(Error::new("More than one matching keyboard is connected. Disconnect the other keyboard and try again."));
    }
    if !port.accessible {
        return Err(Error::new("Couldn't open the keyboard over USB. Close other keyboard apps and try again."));
    }
    let file = usb::open_serial(&port.tty).map_err(|_| Error::new("Couldn't open the keyboard over USB."))?;
    Connection::new(file).map_err(|_| Error::new("Couldn't connect to the keyboard over USB."))
}

struct Connection {
    io: BufReader<File>,
    original: libc::termios,
    next_id: u32,
    deadline: Instant,
}

impl Drop for Connection {
    fn drop(&mut self) {
        // SAFETY: the serial file and saved terminal settings are still alive.
        unsafe { libc::tcsetattr(self.io.get_ref().as_raw_fd(), libc::TCSANOW, &self.original) };
    }
}

impl Connection {
    fn new(file: File) -> std::io::Result<Self> {
        file.try_lock()?;
        let fd = file.as_raw_fd();
        // SAFETY: tcgetattr initializes the terminal settings for this file descriptor.
        let original = unsafe {
            let mut original = std::mem::MaybeUninit::uninit();
            if libc::tcgetattr(fd, original.as_mut_ptr()) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            original.assume_init()
        };
        let mut raw = original;
        // SAFETY: raw is an initialized terminal settings structure and fd is open.
        unsafe {
            libc::cfmakeraw(&mut raw);
            if libc::cfsetspeed(&mut raw, libc::B115200) != 0 || libc::tcsetattr(fd, libc::TCSANOW, &raw) != 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(Self { io: BufReader::new(file), original, next_id: 0, deadline: Instant::now() + Duration::from_secs(8) })
    }

    fn read_snapshot(&mut self) -> Result<Snapshot, Error> {
        let device = self.request(3, &[8, 1])?.core.and_then(|core| core.device)
            .ok_or_else(|| Error::new("The keyboard didn't return its name."))?;
        let keymap = self.request(5, &[8, 1])?.keymap.and_then(|response| response.keymap)
            .filter(|keymap| !keymap.layers.is_empty() && keymap.layers.iter().any(|layer| !layer.bindings.is_empty()))
            .ok_or_else(|| Error::new("The keyboard didn't return any key bindings."))?;
        let layout = self.request(5, &[48, 1]).ok().and_then(|r| r.keymap).and_then(|r| r.layouts)
            .and_then(|layouts| layouts.layouts.into_iter().nth(layouts.active as usize));
        let behavior_ids = keymap.layers.iter().flat_map(|layer| &layer.bindings)
            .map(|binding| binding.behavior_id).filter(|id| *id >= 0).collect::<BTreeSet<_>>();
        let mut behaviors = BTreeMap::new();
        for id in behavior_ids {
            let mut nested = vec![8];
            prost::encoding::encode_varint(id as u64, &mut nested);
            let mut payload = vec![18];
            prost::encoding::encode_varint(nested.len() as u64, &mut payload);
            payload.extend(nested);
            let Ok(response) = self.request(4, &payload) else { break };
            if let Some(details) = response.behaviors.and_then(|response| response.details) {
                behaviors.insert(id, details.name);
            }
        }
        Ok(Snapshot { name: device.name, layers: keymap.layers, layout, behaviors, layer_chords: Vec::new() })
    }

    fn active_layer(&mut self) -> Option<u32> {
        // Field 100 in zmk.keymap.Request. Stock firmware replies RPC_NOT_FOUND.
        self.request(5, &[0xa0, 0x06, 1]).ok()
            .and_then(|response| response.keymap).and_then(|response| response.active_layer)
    }

    fn layer_chords(&mut self) -> Vec<LayerChord> {
        self.request(5, &[0xa8, 0x06, 1]).ok()
            .and_then(|response| response.keymap).and_then(|response| response.layer_chords)
            .map(|report| report.chords).unwrap_or_default()
    }

    fn next_layer(&mut self, deadline: Instant) -> Result<Option<u32>, Error> {
        while let Some(message) = self.receive(deadline)? {
            if let Some(id) = message.notification.and_then(|n| n.keymap).and_then(|n| n.active_layer) {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    fn request(&mut self, subsystem: u8, payload: &[u8]) -> Result<Response, Error> {
        self.next_id += 1;
        let mut message = vec![8];
        prost::encoding::encode_varint(self.next_id.into(), &mut message);
        message.extend([subsystem * 8 + 2, payload.len() as u8]);
        message.extend(payload);
        let timeout = self.deadline.min(Instant::now() + Duration::from_millis(1800));
        let wire = frame(&message);
        let mut pending = wire.as_slice();
        while !pending.is_empty() && wait_fd(self.io.get_ref(), libc::POLLOUT, timeout)? {
            match self.io.get_mut().write(pending) {
                Ok(0) => break,
                Ok(written) => pending = &pending[written..],
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => (),
                Err(_) => break,
            }
        }
        while pending.is_empty() {
            let Some(message) = self.receive(timeout)? else { break };
            let Some(response) = message.response.filter(|r| r.id == self.next_id) else { continue };
            if let Some(code) = response.meta.as_ref().and_then(|meta| meta.error) {
                return Err(Error::new(if code == 1 {
                    "Unlock ZMK Studio on your keyboard, then try again."
                } else {
                    "The keyboard couldn't provide those settings. You can open its config instead."
                }));
            }
            return Ok(response);
        }
        Err(Error::new("The keyboard didn't respond. Check the USB cable and that ZMK Studio is enabled, or open its config."))
    }

    fn receive(&mut self, timeout: Instant) -> Result<Option<Envelope>, Error> {
        let mut received = Vec::new();
        let mut framing = false;
        let mut escaped = false;
        while Instant::now() < timeout {
            if self.io.buffer().is_empty() && !wait_fd(self.io.get_ref(), libc::POLLIN, timeout)? {
                break;
            }
            let mut byte = [0];
            match self.io.read(&mut byte) {
                Ok(0) => break,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    if !wait_fd(self.io.get_ref(), libc::POLLIN, timeout)? { break }
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => (),
                Err(_) => break,
                Ok(_) => match byte[0] {
                    value if escaped => { received.push(value); escaped = false; }
                    START => { received.clear(); framing = true; }
                    ESCAPE if framing => escaped = true,
                    END if framing => {
                        framing = false;
                        if let Ok(message) = Envelope::decode(received.as_slice()) {
                            return Ok(Some(message));
                        }
                    }
                    value if framing => received.push(value),
                    _ => (),
                },
            }
            if received.len() > MAX_FRAME {
                return Err(Error::new("The keyboard sent more data than ALI can read."));
            }
        }
        Ok(None)
    }
}

fn wait_fd(file: &File, events: libc::c_short, deadline: Instant) -> Result<bool, Error> {
    let mut fd = libc::pollfd { fd: file.as_raw_fd(), events, revents: 0 };
    while let Some(time) = deadline.checked_duration_since(Instant::now()) {
        // SAFETY: fd is initialized and the file owns the descriptor during poll.
        let result = unsafe { libc::poll(&mut fd, 1, (time.as_millis() + 1).min(i32::MAX as u128) as i32) };
        if result >= 0 {
            return Ok(result > 0 && fd.revents & events != 0);
        }
        let error = std::io::Error::last_os_error();
        if error.kind() != ErrorKind::Interrupted {
            return Err(Error::new(format!("Couldn't read the keyboard: {error}")));
        }
    }
    Ok(false)
}

fn frame(message: &[u8]) -> Vec<u8> {
    let mut frame = vec![START];
    for &byte in message {
        if matches!(byte, START | ESCAPE | END) {
            frame.push(ESCAPE);
        }
        frame.push(byte);
    }
    frame.push(END);
    frame
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::FromRawFd as _;

    #[test]
    fn reads_a_snapshot_from_a_serial_keyboard() {
        let (mut master, mut slave) = (0, 0);
        // SAFETY: both descriptor slots are writable. The optional settings are null.
        assert_eq!(unsafe {
            libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut())
        }, 0);
        // SAFETY: openpty returned two owned descriptors.
        let (mut master, slave) = unsafe { (File::from_raw_fd(master), File::from_raw_fd(slave)) };
        let mut connection = Connection::new(slave).unwrap();
        let device = std::thread::spawn(move || {
            let requests = [[0xab, 8, 1, 26, 2, 8, 1, 0xad], [0xab, 8, 2, 42, 2, 8, 1, 0xad],
                [0xab, 8, 3, 42, 2, 48, 1, 0xad]];
            let replies = [
                Response { id: 1, core: Some(Core { device: Some(Device { name: "Corne".into() }) }), ..Default::default() },
                Response { id: 2, keymap: Some(KeymapResponse { keymap: Some(Keymap { layers: vec![Layer {
                    id: 5, name: "Base".into(), bindings: vec![Binding { behavior_id: 7, param1: 0x070004, param2: 0 }],
                }] }), ..Default::default() }), ..Default::default() },
                Response { id: 3, keymap: Some(KeymapResponse { layouts: Some(Layouts { active: 0, layouts: vec![Layout {
                    name: "Device".into(), keys: vec![Key { width: 100, height: 100, x: 0xab, ..Default::default() }],
                }] }), ..Default::default() }), ..Default::default() },
            ];
            for (request, response) in requests.into_iter().zip(replies) {
                let mut wire = [0; 8];
                master.read_exact(&mut wire).unwrap();
                assert_eq!(wire, request);
                master.write_all(&frame(&Envelope { response: Some(response), ..Default::default() }.encode_to_vec())).unwrap();
            }
            let mut wire = [0; 10];
            master.read_exact(&mut wire).unwrap();
            assert_eq!(wire, [0xab, 8, 4, 34, 4, 18, 2, 8, 7, 0xad]);
            let response = Response { id: 4, behaviors: Some(Behaviors { details: Some(BehaviorDetails {
                name: "Key Press".into(),
            }) }), ..Default::default() };
            master.write_all(&frame(&Envelope { response: Some(response), ..Default::default() }.encode_to_vec())).unwrap();
            let mut query = [0; 9];
            master.read_exact(&mut query).unwrap();
            assert_eq!(query, [0xab, 8, 5, 42, 3, 0xa0, 0x06, 1, 0xad]);
            let response = Response {
                id: 5,
                keymap: Some(KeymapResponse { active_layer: Some(0), ..Default::default() }),
                ..Default::default()
            };
            master.write_all(&frame(&Envelope { response: Some(response), ..Default::default() }.encode_to_vec())).unwrap();
            master.read_exact(&mut query).unwrap();
            assert_eq!(query, [0xab, 8, 6, 42, 3, 0xa8, 0x06, 1, 0xad]);
            let response = Response {
                id: 6,
                keymap: Some(KeymapResponse { layer_chords: Some(LayerChords {
                    chords: vec![LayerChord { layer: 5, positions: vec![16, 17, 37] }],
                }), ..Default::default() }),
                ..Default::default()
            };
            master.write_all(&frame(&Envelope { response: Some(response), ..Default::default() }.encode_to_vec())).unwrap();
            let event = Envelope {
                notification: Some(Notification { keymap: Some(LayerNotification { active_layer: Some(5) }) }),
                ..Default::default()
            };
            master.write_all(&frame(&event.encode_to_vec())).unwrap();
            // Keep the master alive until the reader has consumed the reply.
            master
        });
        let snapshot = connection.read_snapshot().unwrap();
        assert_eq!(connection.active_layer(), Some(0));
        let chords = connection.layer_chords();
        assert_eq!(chords[0].layer, 5);
        assert_eq!(chords[0].positions, [16, 17, 37]);
        assert_eq!(connection.next_layer(Instant::now() + Duration::from_secs(1)).unwrap(), Some(5));
        let _master = device.join().unwrap();
        assert_eq!(snapshot.name, "Corne");
        assert_eq!(snapshot.layers[0].bindings[0].param1, 0x070004);
        assert_eq!(snapshot.behaviors.get(&7).map(String::as_str), Some("Key Press"));
        assert_eq!(snapshot.layout.unwrap().keys[0].x, 0xab);
    }
}
