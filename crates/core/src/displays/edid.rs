//! The little we need from a monitor's EDID.

use super::Monitor;

pub fn parse(e: &[u8]) -> Option<Monitor> {
    if e.len() < 128 || e[..8] != [0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0] {
        return None;
    }
    let id = u16::from_be_bytes([e[8], e[9]]);
    let vendor: String = [10, 5, 0].map(|s| (b'@' + (id >> s & 0x1f) as u8) as char).iter().collect();
    let number = u32::from_le_bytes([e[12], e[13], e[14], e[15]]);
    // Four 18-byte descriptors; text ones start 00 00 00 <tag> 00.
    let text = |tag: u8| {
        e[54..126].chunks(18).find(|d| d[..3] == [0, 0, 0] && d[3] == tag).map(|d| {
            let s = d[5..].split(|&b| b == b'\n').next().unwrap_or_default();
            String::from_utf8_lossy(s).trim().to_owned()
        })
    };
    let serial = text(0xff).filter(|s| !s.is_empty()).unwrap_or_else(|| number.to_string());
    Some(Monitor {
        vendor,
        product: u16::from_le_bytes([e[10], e[11]]),
        serial,
        name: text(0xfc).unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<u8> {
        let mut e = vec![0u8; 128];
        e[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
        // "HKC" = 8, 11, 3 in five bits each
        let id: u16 = 8 << 10 | 11 << 5 | 3;
        e[8..10].copy_from_slice(&id.to_be_bytes());
        e[10..12].copy_from_slice(&10038u16.to_le_bytes());
        e[12..16].copy_from_slice(&7u32.to_le_bytes());
        e[72..77].copy_from_slice(&[0, 0, 0, 0xfc, 0]);
        e[77..84].copy_from_slice(b"27E6QC\n");
        e
    }

    #[test]
    fn reads_vendor_product_name_and_serial() {
        let m = parse(&sample()).unwrap();
        assert_eq!((m.vendor.as_str(), m.product, m.name.as_str(), m.serial.as_str()), ("HKC", 10038, "27E6QC", "7"));
        let mut e = sample();
        e[90..95].copy_from_slice(&[0, 0, 0, 0xff, 0]);
        e[95..101].copy_from_slice(b"SN-42\n");
        assert_eq!(parse(&e).unwrap().serial, "SN-42");
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse(&[]).is_none());
        assert!(parse(&[0xff; 128]).is_none());
    }
}
