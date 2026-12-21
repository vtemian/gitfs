//! Linux restricted directory ioctl. Also compiled by the standalone lab.
use std::io;

pub(crate) type Frame = [u8; 4096];
// _IOWR('G', 'S', unsigned char[4096]) on Linux. No native pointers.
pub(crate) const COMMAND: u32 = 0xd000_4753;
pub(crate) const REQUEST: &[u8; 4] = b"GFS1";
pub(crate) const REPLY: &[u8; 4] = b"GFR1";
pub(crate) const HEADER: usize = 4 + 32;
pub(crate) const PAYLOAD: usize = size_of::<Frame>() - HEADER;

// Bytes 4 and 5 carry the zero-based page and UTF-8 byte count. The return
// value is the full JSON length. Multi-page replies carry a digest so an
// edit between calls cannot splice two different results together.
pub(super) fn fetch(
    query: &[u8],
    buf: &mut Vec<u8>,
    mut send: impl FnMut(&mut Frame) -> io::Result<usize>,
) -> io::Result<usize> {
    if !(1..=237).contains(&query.len()) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut tag = [0; 32];
    let mut total = 0;
    for offset in (0..super::MAX_RESULT).step_by(PAYLOAD) {
        let mut frame = [0; 4096];
        frame[..4].copy_from_slice(REQUEST);
        frame[4] = (offset / PAYLOAD) as u8;
        frame[5] = query.len() as u8;
        frame[6..6 + query.len()].copy_from_slice(query);
        let n = send(&mut frame)?;
        if &frame[..4] != REPLY || !(2..=super::MAX_RESULT).contains(&n) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if offset == 0 {
            tag.copy_from_slice(&frame[4..HEADER]);
            total = n;
            buf.resize(total, 0);
        } else if total != n || tag != frame[4..HEADER] {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "search result changed, retry",
            ));
        }
        let end = (offset + PAYLOAD).min(total);
        buf[offset..end].copy_from_slice(&frame[HEADER..HEADER + end - offset]);
        if end == total {
            return Ok(total);
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_up_to_64k_and_reject_mixed_or_invalid_replies() {
        let mut buf = Vec::new();
        for size in [2, PAYLOAD, PAYLOAD + 1, 65536] {
            let expected: Vec<_> = (0..size).map(|i| (i % 251) as u8).collect();
            let len = fetch(b"abc", &mut buf, |page| {
                assert_eq!(&page[..4], REQUEST);
                assert_eq!(&page[5..9], b"\x03abc");
                let offset = usize::from(page[4]) * PAYLOAD;
                let n = PAYLOAD.min(size - offset);
                page[..4].copy_from_slice(REPLY);
                page[4..HEADER].fill(42);
                page[HEADER..HEADER + n].copy_from_slice(&expected[offset..offset + n]);
                Ok(size)
            })
            .unwrap();
            assert_eq!(len, size);
            assert_eq!(buf, expected);
        }
        let changed = fetch(b"a", &mut buf, |frame| {
            frame[..4].copy_from_slice(REPLY);
            // Different tag on the second page, same length.
            frame[4] += 1;
            Ok(6000)
        });
        assert_eq!(changed.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        for size in [0, 1, 65537] {
            assert!(
                fetch(b"a", &mut buf, |frame| {
                    frame[..4].copy_from_slice(REPLY);
                    Ok(size)
                })
                .is_err()
            );
        }
        assert!(fetch(b"a", &mut buf, |_| Ok(2)).is_err());
    }
}
