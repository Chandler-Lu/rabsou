// SPDX-License-Identifier: AGPL-3.0-only
//! 帧由四字节小端长度和 MessagePack 数据组成。错误不包含输入内容。
use serde::{Serialize, de::DeserializeOwned};
use std::io::{self, Read, Write};

const MAX_FRAME: usize = 256 * 1024 * 1024;

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

pub fn send(out: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
    let bytes = rmp_serde::to_vec(value).map_err(|_| invalid())?;
    if bytes.len() > MAX_FRAME {
        return Err(invalid());
    }
    out.write_all(&(bytes.len() as u32).to_le_bytes())?;
    out.write_all(&bytes)?;
    out.flush()
}

pub fn receive<T: DeserializeOwned>(input: &mut impl Read) -> io::Result<T> {
    let mut header = [0; 4];
    input.read_exact(&mut header)?;
    let len = u32::from_le_bytes(header) as usize;
    if len == 0 || len > MAX_FRAME {
        return Err(invalid());
    }
    let mut bytes = vec![0; len];
    input.read_exact(&mut bytes)?;
    rmp_serde::from_slice(&bytes).map_err(|_| invalid())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_independent_and_little_endian() {
        let mut buf = Vec::new();
        send(&mut buf, &"兔").unwrap();
        assert_eq!(&buf[..4], &[4, 0, 0, 0]);
        send(&mut buf, &23u32).unwrap();
        let mut input = &buf[..];
        assert_eq!(receive::<String>(&mut input).unwrap(), "兔");
        assert_eq!(receive::<u32>(&mut input).unwrap(), 23);
        assert!(input.is_empty());
    }

    #[test]
    fn rejects_truncated_and_oversized_frames() {
        for bytes in [&[1, 0, 0, 0][..], &[0, 0, 0, 0], &[255; 4], &[3, 1]] {
            assert!(receive::<String>(&mut &*bytes).is_err());
        }
    }
}
