use serde_json::Value;
use std::io::{self, Read, Write};

pub const PROTOCOL: u64 = 1;
const INBOUND_LIMIT: usize = 64 * 1024 * 1024;
pub(crate) const OUTBOUND_LIMIT: usize = 1_000_000;

pub fn read_frame(input: &mut impl Read) -> io::Result<Option<Value>> {
    let mut header = [0u8; 4];
    match input.read(&mut header[..1]) {
        Ok(0) => return Ok(None),
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    input.read_exact(&mut header[1..])?;
    let length = u32::from_le_bytes(header) as usize;
    if length > INBOUND_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "incoming frame too large",
        ));
    }
    let mut body = vec![0u8; length];
    input.read_exact(&mut body)?;
    let document: Value = serde_json::from_slice(&body).map_err(io::Error::other)?;
    if !document.is_object() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected a JSON object",
        ));
    }
    Ok(Some(document))
}

pub fn send_frame(output: &mut impl Write, message: &Value) -> io::Result<()> {
    let payload = serde_json::to_vec(message).map_err(io::Error::other)?;
    if payload.len() > OUTBOUND_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "outgoing frame too large",
        ));
    }
    output.write_all(&(payload.len() as u32).to_le_bytes())?;
    output.write_all(&payload)
}
