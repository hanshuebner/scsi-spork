//! INQUIRY data (SCSI-2 8.2.5).

/// Peripheral device types (byte 0, bits 4–0).
pub mod device_type {
    pub const DIRECT_ACCESS: u8 = 0x00;
    pub const SEQUENTIAL_ACCESS: u8 = 0x01;
    pub const PRINTER: u8 = 0x02;
    pub const PROCESSOR: u8 = 0x03;
    pub const WRITE_ONCE: u8 = 0x04;
    pub const CD_ROM: u8 = 0x05;
    pub const SCANNER: u8 = 0x06;
    pub const OPTICAL_MEMORY: u8 = 0x07;
    pub const MEDIUM_CHANGER: u8 = 0x08;
    pub const COMMUNICATIONS: u8 = 0x09;
    pub const ENCLOSURE_SERVICES: u8 = 0x0D;
    pub const UNKNOWN: u8 = 0x1F;
}

/// Byte 0 for a LUN the target does not support: qualifier 011b, type 1Fh.
pub const UNSUPPORTED_LUN: u8 = 0x7F;

/// Length of the standard INQUIRY data up to and including the revision.
pub const STANDARD_LEN: usize = 36;

/// Capability bits of byte 7.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Capabilities {
    pub relative_addressing: bool,
    pub wide_32: bool,
    pub wide_16: bool,
    pub synchronous: bool,
    pub linked: bool,
    pub command_queuing: bool,
    pub soft_reset: bool,
}

impl Capabilities {
    pub const fn byte(&self) -> u8 {
        (self.relative_addressing as u8) << 7
            | (self.wide_32 as u8) << 6
            | (self.wide_16 as u8) << 5
            | (self.synchronous as u8) << 4
            | (self.linked as u8) << 3
            | (self.command_queuing as u8) << 1
            | (self.soft_reset as u8)
    }
}

/// Standard INQUIRY data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StandardInquiry<'a> {
    pub device_type: u8,
    pub removable: bool,
    pub device_type_modifier: u8,
    /// ANSI version: 1 = SCSI-1, 2 = SCSI-2, 0 = no claim.
    pub version: u8,
    /// Response data format: 0 = SCSI-1, 1 = CCS, 2 = SCSI-2.
    pub response_format: u8,
    pub capabilities: Capabilities,
    pub vendor: &'a [u8],
    pub product: &'a [u8],
    pub revision: &'a [u8],
    /// Vendor-specific bytes from offset 36 on.
    pub vendor_specific: &'a [u8],
    /// Byte 4 as the device reports it, when it differs from the length
    /// sent (the Apple printer of PRN-2 says 1Fh and sends 44 bytes).
    pub additional_length: Option<u8>,
}

impl StandardInquiry<'_> {
    /// Total length of the encoded data.
    pub fn len(&self) -> usize {
        STANDARD_LEN + self.vendor_specific.len()
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    /// Encodes the data into `out` and returns the number of bytes written,
    /// which is `min(out.len(), self.len())`. Text fields are left-aligned,
    /// padded with spaces and truncated to their field width.
    pub fn encode(&self, out: &mut [u8]) -> usize {
        let mut b = [0u8; STANDARD_LEN];
        b[0] = self.device_type & 0x1F;
        b[1] = (self.removable as u8) << 7 | (self.device_type_modifier & 0x7F);
        b[2] = self.version;
        b[3] = self.response_format & 0x0F;
        b[4] = self
            .additional_length
            .unwrap_or((self.len() - 5).min(255) as u8);
        b[7] = self.capabilities.byte();
        text(&mut b[8..16], self.vendor);
        text(&mut b[16..32], self.product);
        text(&mut b[32..36], self.revision);
        let n = out.len().min(self.len());
        let head = n.min(STANDARD_LEN);
        out[..head].copy_from_slice(&b[..head]);
        if n > STANDARD_LEN {
            out[STANDARD_LEN..n].copy_from_slice(&self.vendor_specific[..n - STANDARD_LEN]);
        }
        n
    }
}

/// CmdQue bit of byte 7 of the standard INQUIRY data.
pub const CMDQUE: u8 = 0x02;

/// Prepares custom standard INQUIRY data (TGT-158) for the host: CmdQue
/// stays set only when the target accepts queue tags, which it does under
/// the AS/400 quirk (TGT-55). Without it the target answers every tag with
/// MESSAGE REJECT, and hosts that saw CmdQue = 1 tag their commands
/// (TGT-173).
pub fn custom_standard(data: &mut [u8], accepts_tags: bool) {
    if accepts_tags {
        return;
    }
    if let Some(b) = data.get_mut(7) {
        *b &= !CMDQUE;
    }
}

fn text(field: &mut [u8], value: &[u8]) {
    field.fill(b' ');
    let n = value.len().min(field.len());
    field[..n].copy_from_slice(&value[..n]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk() -> StandardInquiry<'static> {
        StandardInquiry {
            device_type: device_type::DIRECT_ACCESS,
            removable: false,
            device_type_modifier: 0,
            version: 2,
            response_format: 2,
            capabilities: Capabilities {
                synchronous: true,
                ..Default::default()
            },
            vendor: b"SPORK",
            product: b"DISK",
            revision: b"1.0",
            vendor_specific: &[],
            additional_length: None,
        }
    }

    #[test]
    fn standard_layout() {
        let mut out = [0xAAu8; 64];
        let n = disk().encode(&mut out);
        assert_eq!(n, 36);
        assert_eq!(&out[0..5], &[0x00, 0x00, 0x02, 0x02, 31]);
        assert_eq!(out[7], 0x10);
        assert_eq!(&out[8..16], b"SPORK   ");
        assert_eq!(&out[16..32], b"DISK            ");
        assert_eq!(&out[32..36], b"1.0 ");
        assert_eq!(out[36], 0xAA);
    }

    #[test]
    fn truncated_to_allocation() {
        let mut out = [0u8; 5];
        assert_eq!(disk().encode(&mut out), 5);
        assert_eq!(out[4], 31);
    }

    #[test]
    fn vendor_specific_tail_and_removable() {
        let mut d = disk();
        d.removable = true;
        d.device_type = device_type::SEQUENTIAL_ACCESS;
        d.vendor_specific = &[1, 2, 3];
        let mut out = [0u8; 40];
        assert_eq!(d.encode(&mut out), 39);
        assert_eq!(&out[0..2], &[0x01, 0x80]);
        assert_eq!(out[4], 34);
        assert_eq!(&out[36..39], &[1, 2, 3]);
    }

    #[test]
    fn tgt_173_custom_inquiry_clears_cmdque_outside_as400() {
        // Byte 7 of a drive that queues commands: WBus16, Sync, Linked,
        // CmdQue.
        let drive = [
            0x00, 0x00, 0x02, 0x02, 0x1F, 0x00, 0x00, 0x3A, b'I', b'B', b'M',
        ];
        let mut d = drive;
        custom_standard(&mut d, false);
        assert_eq!(d[7], 0x38);
        assert_eq!(d[..7], drive[..7]);
        assert_eq!(d[8..], drive[8..]);
        let mut d = drive;
        custom_standard(&mut d, true);
        assert_eq!(d, drive);
        // Data that ends before byte 7 stays as it is.
        let mut short = [0x00, 0x80, 0x02];
        custom_standard(&mut short, false);
        assert_eq!(short, [0x00, 0x80, 0x02]);
    }

    #[test]
    fn long_text_truncated() {
        let mut d = disk();
        d.vendor = b"TANDBERG_EXTRA";
        d.product = b" TDC 3820";
        let mut out = [0u8; 36];
        d.encode(&mut out);
        assert_eq!(&out[8..16], b"TANDBERG");
        assert_eq!(&out[16..25], b" TDC 3820");
    }
}
