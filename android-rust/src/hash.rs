use sha2::{Digest, Sha256};
use std::io::{self, Read, Seek, SeekFrom};

const BUFFER_SIZE: usize = 128 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamDigest {
    pub sha256: [u8; 32],
    pub bytes_read: u64,
}

/// Hash a seekable file from its beginning without cloning its file descriptor.
/// Cloned Unix file descriptors share an offset, which can make a second hash
/// incorrectly read zero bytes. Rewinding the same descriptor avoids that trap.
pub fn sha256_seekable(reader: &mut (impl Read + Seek)) -> io::Result<StreamDigest> {
    reader.seek(SeekFrom::Start(0))?;
    sha256_reader(reader)
}

/// Hashes any readable stream in bounded memory. Media is never buffered in full.
pub fn sha256_reader(mut reader: impl Read) -> io::Result<StreamDigest> {
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; BUFFER_SIZE];
    let mut bytes_read = 0u64;

    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
        bytes_read = bytes_read.checked_add(count as u64)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "stream length overflow"))?;
    }

    Ok(StreamDigest {
        sha256: hasher.finalize().into(),
        bytes_read,
    })
}

pub fn hex_digest(digest: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn hashes_empty_and_known_content() {
        let empty = sha256_reader(Cursor::new([])).unwrap();
        assert_eq!(empty.bytes_read, 0);
        assert_eq!(hex_digest(&empty.sha256), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");

        let sample = sha256_reader(Cursor::new(b"abc")).unwrap();
        assert_eq!(sample.bytes_read, 3);
        assert_eq!(hex_digest(&sample.sha256), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn repeated_seekable_hashes_start_at_the_beginning() {
        let mut stream = Cursor::new(b"same media bytes".to_vec());
        let first = sha256_seekable(&mut stream).unwrap();
        let second = sha256_seekable(&mut stream).unwrap();
        assert_eq!(first, second);
        assert_eq!(second.bytes_read, b"same media bytes".len() as u64);
    }

    #[test]
    fn streams_large_content_across_multiple_buffers() {
        let bytes = vec![0x5A; BUFFER_SIZE * 4 + 73];
        let digest = sha256_reader(Cursor::new(&bytes)).unwrap();
        assert_eq!(digest.bytes_read, bytes.len() as u64);
        let expected: [u8; 32] = Sha256::digest(&bytes).into();
        assert_eq!(digest.sha256, expected);
    }
}
