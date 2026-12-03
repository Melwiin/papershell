//! Is an NTFS volume marked for a check? Windows' mark ("dirty") is one bit in the
//! volume's third record. Only read here, straight from the device.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

const DIRTY: u16 = 1;
const VOLUME_INFORMATION: u32 = 0x70;

fn number(b: &[u8], at: usize, len: usize) -> Option<u64> {
    let mut n = [0u8; 8];
    n[..len].copy_from_slice(b.get(at..at + len)?);
    Some(u64::from_le_bytes(n))
}

/// Where record 3 is, and how long records are.
fn volume_record(boot: &[u8]) -> Option<(u64, usize)> {
    if boot.get(3..11)? != b"NTFS    " {
        return None;
    }
    let sector = number(boot, 0x0b, 2)?;
    let per_cluster = match boot.get(0x0d)? {
        // Big clusters are written as a power of two.
        n @ 1..=128 => *n as u64,
        n => 1u64.checked_shl(256 - *n as u32)?,
    };
    let cluster = sector.checked_mul(per_cluster)?;
    let mft = number(boot, 0x30, 8)?.checked_mul(cluster)?;
    let record = match *boot.get(0x40)? as i8 {
        n if n > 0 => cluster.checked_mul(n as u64)?,
        n => 1u64.checked_shl(-(n as i32) as u32)?,
    };
    let sane = [512, 1024, 2048, 4096].contains(&sector) && (512..=65_536).contains(&record);
    sane.then_some(())?;
    Some((mft.checked_add(record.checked_mul(3)?)?, record as usize))
}

/// The flags in the record. The last two bytes of every 512 are kept elsewhere.
fn flags(record: &mut [u8]) -> Option<u16> {
    if record.get(..4)? != b"FILE" {
        return None;
    }
    let (at, count) = (number(record, 4, 2)? as usize, number(record, 6, 2)? as usize);
    let mark = [*record.get(at)?, *record.get(at + 1)?];
    for i in 1..count {
        let end = i * 512;
        if record.get(end - 2..end)? != mark {
            return None;
        }
        let real = [*record.get(at + 2 * i)?, *record.get(at + 2 * i + 1)?];
        record[end - 2..end].copy_from_slice(&real);
    }
    let mut a = number(record, 0x14, 2)? as usize;
    // Attributes follow each other; four F's end them.
    for _ in 0..64 {
        let kind = number(record, a, 4)? as u32;
        if kind == u32::MAX {
            return None;
        }
        let len = number(record, a + 4, 4)? as usize;
        if kind == VOLUME_INFORMATION && *record.get(a + 8)? == 0 {
            let content = a + number(record, a + 0x14, 2)? as usize;
            return number(record, content + 10, 2).map(|f| f as u16);
        }
        if len < 8 {
            return None;
        }
        a = a.checked_add(len)?;
    }
    None
}

/// `None`: it can't be told.
pub fn marked(device: &str) -> Option<bool> {
    let mut f = File::open(device).ok()?;
    let mut boot = [0u8; 512];
    f.read_exact(&mut boot).ok()?;
    let (at, len) = volume_record(&boot)?;
    f.seek(SeekFrom::Start(at)).ok()?;
    let mut record = vec![0u8; len];
    f.read_exact(&mut record).ok()?;
    flags(&mut record).map(|f| f & DIRTY != 0)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The smallest "volume" that has the mark.
    pub fn image(dirty: bool) -> Vec<u8> {
        let mut b = vec![0u8; 4096 * 4 + 4096];
        b[3..11].copy_from_slice(b"NTFS    ");
        b[0x0b..0x0d].copy_from_slice(&512u16.to_le_bytes());
        b[0x0d] = 8; // clusters of 4096
        b[0x30..0x38].copy_from_slice(&4u64.to_le_bytes());
        b[0x40] = (-10i8) as u8; // records of 1024
        let r = &mut b[4 * 4096 + 3 * 1024..][..1024];
        r[..4].copy_from_slice(b"FILE");
        r[4..6].copy_from_slice(&0x30u16.to_le_bytes());
        r[6..8].copy_from_slice(&3u16.to_le_bytes());
        r[0x14..0x16].copy_from_slice(&0x38u16.to_le_bytes());
        // The mark of the record: 0x0007; the real bytes: zeros.
        r[0x30] = 7;
        r[510] = 7;
        r[1022] = 7;
        // Some other attribute, then the one.
        r[0x38..0x3c].copy_from_slice(&0x10u32.to_le_bytes());
        r[0x3c..0x40].copy_from_slice(&0x60u32.to_le_bytes());
        let a = 0x98;
        r[a..a + 4].copy_from_slice(&VOLUME_INFORMATION.to_le_bytes());
        r[a + 4..a + 8].copy_from_slice(&0x28u32.to_le_bytes());
        r[a + 0x14..a + 0x16].copy_from_slice(&0x18u16.to_le_bytes());
        r[a + 0x18 + 8] = 3;
        r[a + 0x18 + 9] = 1;
        r[a + 0x18 + 10] = u8::from(dirty);
        r[a + 0x28..a + 0x2c].copy_from_slice(&u32::MAX.to_le_bytes());
        b
    }

    #[test]
    fn the_mark() {
        let p = std::env::temp_dir().join(format!("papershell-ntfs-{}", std::process::id()));
        let of = |b: &[u8]| {
            std::fs::write(&p, b).unwrap();
            marked(p.to_str().unwrap())
        };
        assert_eq!((of(&image(true)), of(&image(false))), (Some(true), Some(false)));
        // Not NTFS, cut off, torn, or nonsense: it can't be told.
        assert_eq!((of(b"short"), of(&[0; 4096])), (None, None));
        assert_eq!(of(&image(true)[..4 * 4096 + 2000]), None);
        let mut torn = image(true);
        torn[4 * 4096 + 3 * 1024 + 510] = 9;
        assert_eq!(of(&torn), None);
        // Random bytes never crash it.
        let mut seed = 1u64;
        for _ in 0..3000 {
            let mut b = image(true);
            for _ in 0..12 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let place = [(seed >> 33) as usize % 512, 4 * 4096 + 3 * 1024 + (seed >> 33) as usize % 1024][(seed >> 60) as usize & 1];
                b[place] = (seed >> 20) as u8;
            }
            let _ = of(&b);
        }
        assert_eq!(marked("/no/such/device"), None);
        let _ = std::fs::remove_file(p);
    }
}
