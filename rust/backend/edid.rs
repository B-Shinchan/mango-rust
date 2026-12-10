use smithay::reexports::drm::control::{Device, connector};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Identity {
    pub(super) make: String,
    pub(super) model: String,
    pub(super) serial: Option<String>,
}

impl Identity {
    pub(super) fn for_connector(
        device: &impl Device,
        connector: connector::Handle,
    ) -> Option<Self> {
        let properties = device.get_properties(connector).ok()?;
        let (handles, values) = properties.as_props_and_values();
        let blob = handles.iter().zip(values).find_map(|(&handle, &value)| {
            let info = device.get_property(handle).ok()?;
            (info.name().to_bytes() == b"EDID" && value != 0).then_some(value)
        })?;
        Self::parse(&device.get_property_blob(blob).ok()?)
    }

    pub(super) fn parse(edid: &[u8]) -> Option<Self> {
        let block = edid.get(..128)?;
        if !block.starts_with(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00])
            || block.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)) != 0
        {
            return None;
        }
        let manufacturer = u16::from_be_bytes([block[8], block[9]]);
        let letters = [
            (manufacturer >> 10) & 31,
            (manufacturer >> 5) & 31,
            manufacturer & 31,
        ];
        let make = letters
            .into_iter()
            .map(|letter| {
                if (1..=26).contains(&letter) {
                    char::from(b'A' + letter as u8 - 1)
                } else {
                    '?'
                }
            })
            .collect();
        let product = u16::from_le_bytes([block[10], block[11]]);
        let number = u32::from_le_bytes(block[12..16].try_into().ok()?);
        let text = |code| {
            block[54..126]
                .as_chunks::<18>()
                .0
                .iter()
                .find_map(|descriptor| {
                    if descriptor[..5] != [0, 0, 0, code, 0] {
                        return None;
                    }
                    let value = descriptor[5..]
                        .split(|byte| *byte == b'\n' || *byte == 0)
                        .next()?;
                    if !value.iter().all(|byte| (b' '..=b'~').contains(byte)) {
                        return None;
                    }
                    let value = std::str::from_utf8(value).ok()?.trim();
                    (!value.is_empty()).then(|| value.to_owned())
                })
        };
        Some(Self {
            make,
            model: text(0xfc).unwrap_or_else(|| format!("0x{product:04X}")),
            serial: text(0xff)
                .or_else(|| (number != 0 && number != u32::MAX).then(|| number.to_string())),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Identity;

    #[test]
    fn reads_display_descriptors_and_rejects_corrupt_edid() {
        let mut block = [0u8; 128];
        block[..8].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0]);
        block[8..10].copy_from_slice(&((4u16 << 10) | (5 << 5) | 12).to_be_bytes());
        block[10..12].copy_from_slice(&0xabcd_u16.to_le_bytes());
        block[12..16].copy_from_slice(&202_u32.to_le_bytes());
        block[57] = 0xfc;
        block[59..66].copy_from_slice(b"Monitor");
        block[75] = 0xff;
        block[77..83].copy_from_slice(b" SN42\n");
        block[127] = 0u8.wrapping_sub(
            block[..127]
                .iter()
                .fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
        );
        assert_eq!(
            Identity::parse(&block),
            Some(Identity {
                make: "DEL".into(),
                model: "Monitor".into(),
                serial: Some("SN42".into()),
            })
        );
        assert!(Identity::parse(&block[..127]).is_none());
        block[127] ^= 1;
        assert!(Identity::parse(&block).is_none());
    }
}
