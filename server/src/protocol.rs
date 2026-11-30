use std::io::{self, Read, Write};

pub const MSG_HELLO: u8 = 0x01;
pub const MSG_WELCOME: u8 = 0x02;
pub const MSG_VIDEO_FRAME: u8 = 0x03;
pub const MSG_MOUSE_EVENT: u8 = 0x04;
pub const MSG_KEY_EVENT: u8 = 0x05;
pub const MSG_GET_CONFIG: u8 = 0x06;
pub const MSG_CONFIG_STATE: u8 = 0x07;
pub const MSG_UPDATE_CONFIG: u8 = 0x08;
pub const MSG_DRIVER_ACTION: u8 = 0x09;
pub const MSG_PING: u8 = 0x0A;
pub const MSG_PONG: u8 = 0x0B;
pub const MSG_VIDEO_FRAME_V2: u8 = 0x0C;
pub const MSG_FRAME_ACK: u8 = 0x0D;

pub const DISCOVERY_MAGIC: &[u8] = b"MYIDD_DISCOVER_V1";
const MAX_FRAME_LEN: usize = 32 * 1024 * 1024;

pub fn read_frame<R: Read>(reader: &mut R) -> io::Result<(u8, Vec<u8>)> {
    let mut header = [0u8; 5];
    // Read the first byte separately so a read timeout while idle (0 bytes read)
    // can safely be retried by the caller without desynchronizing the stream.
    loop {
        match reader.read(&mut header[..1]) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "connection closed by peer",
                ));
            }
            Ok(_) => break,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    // Once the first byte of a frame has arrived, read the rest of the frame completely,
    // retrying transient timeouts so we never leave partial frame bytes in the stream.
    read_exact_retry(reader, &mut header[1..5])?;
    let msg_type = header[0];
    let len = u32::from_be_bytes([header[1], header[2], header[3], header[4]]) as usize;
    if len > MAX_FRAME_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Frame too large: {} bytes", len),
        ));
    }
    let mut payload = vec![0u8; len];
    if len > 0 {
        read_exact_retry(reader, &mut payload)?;
    }
    Ok((msg_type, payload))
}

fn read_exact_retry<R: Read>(reader: &mut R, mut buf: &mut [u8]) -> io::Result<()> {
    let mut timeout_retries = 0u32;
    while !buf.is_empty() {
        match reader.read(buf) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "connection closed mid-frame",
                ));
            }
            Ok(n) => {
                buf = &mut buf[n..];
                timeout_retries = 0;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e)
                if (e.kind() == io::ErrorKind::TimedOut
                    || e.kind() == io::ErrorKind::WouldBlock)
                    && timeout_retries < 3 =>
            {
                timeout_retries += 1;
                continue;
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

pub fn write_frame<W: Write>(writer: &mut W, msg_type: u8, payload: &[u8]) -> io::Result<()> {
    let mut header = [0u8; 5];
    header[0] = msg_type;
    let len_bytes = (payload.len() as u32).to_be_bytes();
    header[1..5].copy_from_slice(&len_bytes);
    writer.write_all(&header)?;
    if !payload.is_empty() {
        writer.write_all(payload)?;
    }
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn frame_roundtrip_and_limits() {
        let mut buf = Vec::new();
        write_frame(&mut buf, MSG_HELLO, b"hello-world").unwrap();
        write_frame(&mut buf, MSG_GET_CONFIG, b"").unwrap();

        let mut cur = Cursor::new(buf);
        let (t1, p1) = read_frame(&mut cur).unwrap();
        assert_eq!(t1, MSG_HELLO);
        assert_eq!(p1, b"hello-world");

        let (t2, p2) = read_frame(&mut cur).unwrap();
        assert_eq!(t2, MSG_GET_CONFIG);
        assert!(p2.is_empty());

        // Oversized frame must be rejected without allocating
        let bad_hdr = [MSG_VIDEO_FRAME, 0xFF, 0xFF, 0xFF, 0xFF];
        let mut bad_cur = Cursor::new(bad_hdr);
        assert!(read_frame(&mut bad_cur).is_err());
    }
}
