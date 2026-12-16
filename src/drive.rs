//! The optical drive: is there a disc, which one, and eject.
//!
//! Uses the kernel's CDROM ioctls directly. util-linux `eject` fails in the
//! container, where the passed-in drive shows up as a mount.
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};

const CDROMEJECT: libc::c_ulong = 0x5309;
const CDROM_DRIVE_STATUS: libc::c_ulong = 0x5326;
const CDROM_LOCKDOOR: libc::c_ulong = 0x5329;

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Status { Empty, Busy, Disc }

/// O_NONBLOCK opens the drive without a disc, and without pulling an open tray shut.
fn open(dev: &str) -> std::io::Result<File> {
    OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(dev)
}

pub fn exists(dev: &str) -> bool {
    std::fs::metadata(dev).is_ok_and(|m| m.file_type().is_block_device())
}

pub fn status(dev: &str) -> Status {
    let Ok(f) = open(dev) else { return Status::Busy };
    match unsafe { libc::ioctl(f.as_raw_fd(), CDROM_DRIVE_STATUS as _, 0x7fffffff as libc::c_int) } {
        1 | 2 => Status::Empty,
        4 => Status::Disc,
        _ => Status::Busy,
    }
}

pub fn eject(dev: &str) -> std::io::Result<()> {
    let f = open(dev)?;
    unsafe {
        libc::ioctl(f.as_raw_fd(), CDROM_LOCKDOOR as _, 0);
        if libc::ioctl(f.as_raw_fd(), CDROMEJECT as _, 0) < 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

#[derive(Debug, PartialEq, Clone)]
pub struct DiscId { pub label: String, pub id: String }

/// Label and identity from the disc's ISO 9660 header (a disc image works too).
pub fn identify(path: &str) -> Option<DiscId> {
    let mut f = File::open(path).ok()?;
    let mut s = [0u8; 2048];
    f.seek(SeekFrom::Start(16 * 2048)).ok()?;
    f.read_exact(&mut s).ok()?;
    parse_header(&s)
}

fn parse_header(s: &[u8; 2048]) -> Option<DiscId> {
    if &s[1..6] != b"CD001" {
        return None;
    }
    let text = |r: std::ops::Range<usize>| {
        s[r].iter().map(|&b| if (0x20..0x7F).contains(&b) { b as char } else { ' ' }).collect::<String>().trim().to_string()
    };
    let label = text(40..72);
    let sectors = u32::from_le_bytes([s[80], s[81], s[82], s[83]]);
    Some(DiscId { id: format!("{label}|{}|{sectors}", text(813..829)), label })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header() {
        let mut s = [0u8; 2048];
        assert_eq!(parse_header(&s), None);
        s[1..6].copy_from_slice(b"CD001");
        s[40..72].copy_from_slice(b"HOTEL_TRANSYLVANIA_3            ");
        s[80] = 7;
        s[813..829].copy_from_slice(b"2018081512345600");
        assert_eq!(parse_header(&s), Some(DiscId {
            label: "HOTEL_TRANSYLVANIA_3".into(),
            id: "HOTEL_TRANSYLVANIA_3|2018081512345600|7".into(),
        }));
    }
}
