//! Minimal, allocation-light OSC 1.0 codec.
//!
//! Only what the Behringer X32/M32 uses: messages with `i` `f` `s` `b` arguments and
//! `#bundle` packets. All wire integers and floats are big-endian; OSC strings are
//! NUL-terminated and padded to a 4-byte boundary.

use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i32),
    Float(f32),
    Str(String),
    Blob(Vec<u8>),
}

impl Value {
    pub fn as_f32(&self) -> Option<f32> {
        match self {
            Value::Float(f) => Some(*f),
            Value::Int(i) => Some(*i as f32),
            _ => None,
        }
    }
    pub fn as_i32(&self) -> Option<i32> {
        match self {
            Value::Int(i) => Some(*i),
            Value::Float(f) => Some(*f as i32),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_blob(&self) -> Option<&[u8]> {
        match self {
            Value::Blob(b) => Some(b),
            _ => None,
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Int(i) => write!(f, "{i}"),
            Value::Float(x) => write!(f, "{x:.4}"),
            Value::Str(s) => write!(f, "\"{s}\""),
            Value::Blob(b) => write!(f, "<blob {} bytes>", b.len()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Message {
    pub addr: String,
    pub args: Vec<Value>,
}

impl Message {
    pub fn new(addr: impl Into<String>) -> Self {
        Self { addr: addr.into(), args: Vec::new() }
    }
    pub fn with(addr: impl Into<String>, args: Vec<Value>) -> Self {
        Self { addr: addr.into(), args }
    }
    pub fn f(addr: impl Into<String>, v: f32) -> Self {
        Self::with(addr, vec![Value::Float(v)])
    }
    pub fn i(addr: impl Into<String>, v: i32) -> Self {
        Self::with(addr, vec![Value::Int(v)])
    }
    pub fn s(addr: impl Into<String>, v: impl Into<String>) -> Self {
        Self::with(addr, vec![Value::Str(v.into())])
    }
    pub fn first_f32(&self) -> Option<f32> {
        self.args.first().and_then(|v| v.as_f32())
    }
    pub fn first_i32(&self) -> Option<i32> {
        self.args.first().and_then(|v| v.as_i32())
    }
    pub fn first_str(&self) -> Option<&str> {
        self.args.first().and_then(|v| v.as_str())
    }
}

fn write_string(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(s.as_bytes());
    out.push(0);
    while out.len() % 4 != 0 {
        out.push(0);
    }
}

fn pad4(out: &mut Vec<u8>) {
    while out.len() % 4 != 0 {
        out.push(0);
    }
}

/// Encode a message (address + type tag + arguments).
pub fn encode(msg: &Message) -> Vec<u8> {
    let mut out = Vec::with_capacity(64 + msg.args.len() * 8);
    write_string(&mut out, &msg.addr);
    let mut tags = String::from(",");
    for a in &msg.args {
        tags.push(match a {
            Value::Int(_) => 'i',
            Value::Float(_) => 'f',
            Value::Str(_) => 's',
            Value::Blob(_) => 'b',
        });
    }
    write_string(&mut out, &tags);
    for a in &msg.args {
        match a {
            Value::Int(i) => out.extend_from_slice(&i.to_be_bytes()),
            Value::Float(f) => out.extend_from_slice(&f.to_be_bytes()),
            Value::Str(s) => write_string(&mut out, s),
            Value::Blob(b) => {
                out.extend_from_slice(&(b.len() as i32).to_be_bytes());
                out.extend_from_slice(b);
                pad4(&mut out);
            }
        }
    }
    out
}

fn read_string(buf: &[u8], pos: &mut usize) -> Option<String> {
    let start = *pos;
    let mut end = start;
    while end < buf.len() && buf[end] != 0 {
        end += 1;
    }
    if end >= buf.len() {
        return None;
    }
    let s = String::from_utf8_lossy(&buf[start..end]).into_owned();
    *pos = (end + 4) & !3; // skip terminator, align to 4
    Some(s)
}

/// Decode a single message starting at `buf`, returning the message and bytes consumed.
fn decode_one(buf: &[u8]) -> Option<(Message, usize)> {
    let mut pos = 0usize;
    let addr = read_string(buf, &mut pos)?;
    if addr.is_empty() {
        return None;
    }
    let mut args = Vec::new();
    if pos >= buf.len() {
        return Some((Message { addr, args }, pos));
    }
    let tag_pos = pos;
    let tags = read_string(buf, &mut pos)?;
    if !tags.starts_with(',') {
        // No type tag: treat as a bare message (query with no arguments).
        pos = tag_pos;
        return Some((Message { addr, args }, pos));
    }
    for ch in tags.chars().skip(1) {
        match ch {
            'i' | 'r' => {
                if pos + 4 > buf.len() {
                    break;
                }
                let v = i32::from_be_bytes(buf[pos..pos + 4].try_into().ok()?);
                pos += 4;
                args.push(Value::Int(v));
            }
            'f' => {
                if pos + 4 > buf.len() {
                    break;
                }
                let v = f32::from_be_bytes(buf[pos..pos + 4].try_into().ok()?);
                pos += 4;
                args.push(Value::Float(v));
            }
            's' | 'S' => {
                let s = read_string(buf, &mut pos)?;
                args.push(Value::Str(s));
            }
            'b' => {
                if pos + 4 > buf.len() {
                    break;
                }
                let len = i32::from_be_bytes(buf[pos..pos + 4].try_into().ok()?) as usize;
                pos += 4;
                if pos + len > buf.len() {
                    break;
                }
                args.push(Value::Blob(buf[pos..pos + len].to_vec()));
                pos += (len + 3) & !3;
            }
            'T' => args.push(Value::Int(1)),
            'F' => args.push(Value::Int(0)),
            'N' | 'I' => {}
            _ => break,
        }
    }
    Some((Message { addr, args }, pos.min(buf.len())))
}

/// Decode a datagram: either a single message or a `#bundle` containing several.
pub fn decode_packet(buf: &[u8]) -> Vec<Message> {
    if buf.len() >= 8 && &buf[..8] == b"#bundle\0" {
        let mut out = Vec::new();
        let mut pos = 16usize; // 8 byte header + 8 byte timetag
        while pos + 4 <= buf.len() {
            let len = i32::from_be_bytes(buf[pos..pos + 4].try_into().unwrap()) as usize;
            pos += 4;
            if pos + len > buf.len() {
                break;
            }
            if let Some((m, _)) = decode_one(&buf[pos..pos + len]) {
                out.push(m);
            }
            pos += len;
        }
        out
    } else {
        match decode_one(buf) {
            Some((m, _)) => vec![m],
            None => Vec::new(),
        }
    }
}

/// Parse the float array carried in an X32 `/meters` blob.
///
/// Wire layout (little-endian payload wrapped in an OSC blob):
/// `int32 len_be (= 4 + 4*n)` | `int32 count_le` | `f32[count]` little-endian.
pub fn decode_meter_blob(blob: &[u8]) -> Option<Vec<f32>> {
    if blob.len() < 8 {
        return None;
    }
    let len = i32::from_be_bytes(blob[0..4].try_into().ok()?);
    if len < 8 || (len as usize) > blob.len() {
        return None;
    }
    let count = i32::from_le_bytes(blob[4..8].try_into().ok()?) as usize;
    if 8 + count * 4 > blob.len() {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let o = 8 + i * 4;
        out.push(f32::from_le_bytes(blob[o..o + 4].try_into().ok()?));
    }
    Some(out)
}
