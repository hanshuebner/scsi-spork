//! Message system (SCSI-2 6.5).

/// Message codes.
pub mod code {
    pub const COMMAND_COMPLETE: u8 = 0x00;
    pub const EXTENDED: u8 = 0x01;
    pub const SAVE_DATA_POINTER: u8 = 0x02;
    pub const RESTORE_POINTERS: u8 = 0x03;
    pub const DISCONNECT: u8 = 0x04;
    pub const INITIATOR_DETECTED_ERROR: u8 = 0x05;
    pub const ABORT: u8 = 0x06;
    pub const MESSAGE_REJECT: u8 = 0x07;
    pub const NO_OPERATION: u8 = 0x08;
    pub const MESSAGE_PARITY_ERROR: u8 = 0x09;
    pub const LINKED_COMMAND_COMPLETE: u8 = 0x0A;
    pub const LINKED_COMMAND_COMPLETE_WITH_FLAG: u8 = 0x0B;
    pub const BUS_DEVICE_RESET: u8 = 0x0C;
    pub const ABORT_TAG: u8 = 0x0D;
    pub const CLEAR_QUEUE: u8 = 0x0E;
    pub const INITIATE_RECOVERY: u8 = 0x0F;
    pub const RELEASE_RECOVERY: u8 = 0x10;
    pub const TERMINATE_IO_PROCESS: u8 = 0x11;
    pub const SIMPLE_QUEUE_TAG: u8 = 0x20;
    pub const HEAD_OF_QUEUE_TAG: u8 = 0x21;
    pub const ORDERED_QUEUE_TAG: u8 = 0x22;
    pub const IGNORE_WIDE_RESIDUE: u8 = 0x23;
    pub const IDENTIFY: u8 = 0x80;
}

/// Extended message codes (byte 2 of an extended message).
pub mod ext {
    pub const MODIFY_DATA_POINTER: u8 = 0x00;
    pub const SYNCHRONOUS_DATA_TRANSFER_REQUEST: u8 = 0x01;
    pub const WIDE_DATA_TRANSFER_REQUEST: u8 = 0x03;
    pub const PARALLEL_PROTOCOL_REQUEST: u8 = 0x04;
}

/// How many bytes a message has, judged from the bytes received so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Length {
    /// The message is this many bytes long.
    Complete(usize),
    /// At least this many bytes are needed to tell the length.
    NeedAtLeast(usize),
}

/// Length of the message starting at `bytes[0]`.
pub fn length(bytes: &[u8]) -> Length {
    match bytes {
        [] => Length::NeedAtLeast(1),
        [code::EXTENDED] => Length::NeedAtLeast(2),
        [code::EXTENDED, n, ..] => Length::Complete(if *n == 0 { 256 } else { *n as usize } + 2),
        [0x20..=0x2F, ..] => Length::Complete(2),
        _ => Length::Complete(1),
    }
}

/// A decoded message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Message {
    Identify {
        disconnect_allowed: bool,
        /// LUNTAR: the message addresses a target routine.
        target_routine: bool,
        lun: u8,
    },
    Simple(u8),
    QueueTag {
        kind: u8,
        tag: u8,
    },
    IgnoreWideResidue(u8),
    SynchronousDataTransferRequest {
        period: u8,
        offset: u8,
    },
    WideDataTransferRequest {
        width_exponent: u8,
    },
    /// Any other complete extended message.
    Extended {
        code: u8,
    },
    /// Fewer bytes than the message's length.
    Truncated,
}

impl Message {
    pub fn parse(bytes: &[u8]) -> Message {
        match bytes {
            [] => Message::Truncated,
            [b, ..] if *b & 0x80 != 0 => Message::Identify {
                disconnect_allowed: b & 0x40 != 0,
                target_routine: b & 0x20 != 0,
                lun: b & 0x07,
            },
            [code::EXTENDED, ..] => match bytes {
                [
                    _,
                    3,
                    ext::SYNCHRONOUS_DATA_TRANSFER_REQUEST,
                    period,
                    offset,
                    ..,
                ] => Message::SynchronousDataTransferRequest {
                    period: *period,
                    offset: *offset,
                },
                [_, 2, ext::WIDE_DATA_TRANSFER_REQUEST, width, ..] => {
                    Message::WideDataTransferRequest {
                        width_exponent: *width,
                    }
                }
                [_, n, c, ..] if bytes.len() >= *n as usize + 2 => Message::Extended { code: *c },
                _ => Message::Truncated,
            },
            [code::IGNORE_WIDE_RESIDUE, n, ..] => Message::IgnoreWideResidue(*n),
            [k @ 0x20..=0x22, tag, ..] => Message::QueueTag {
                kind: *k,
                tag: *tag,
            },
            [0x20..=0x2F] => Message::Truncated,
            [b, ..] => Message::Simple(*b),
        }
    }
}

/// IDENTIFY message sent by a target on reselection or by an initiator.
pub const fn identify(lun: u8, disconnect_allowed: bool) -> u8 {
    code::IDENTIFY | if disconnect_allowed { 0x40 } else { 0 } | (lun & 0x07)
}

/// SYNCHRONOUS DATA TRANSFER REQUEST with period factor (×4 ns) and offset.
pub const fn sdtr(period: u8, offset: u8) -> [u8; 5] {
    [
        code::EXTENDED,
        3,
        ext::SYNCHRONOUS_DATA_TRANSFER_REQUEST,
        period,
        offset,
    ]
}

/// WIDE DATA TRANSFER REQUEST with transfer width 2^exponent bytes.
pub const fn wdtr(width_exponent: u8) -> [u8; 4] {
    [
        code::EXTENDED,
        2,
        ext::WIDE_DATA_TRANSFER_REQUEST,
        width_exponent,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths() {
        assert_eq!(length(&[]), Length::NeedAtLeast(1));
        assert_eq!(length(&[0x80]), Length::Complete(1));
        assert_eq!(length(&[0x06]), Length::Complete(1));
        assert_eq!(length(&[0x20]), Length::Complete(2));
        assert_eq!(length(&[0x01]), Length::NeedAtLeast(2));
        assert_eq!(length(&[0x01, 3]), Length::Complete(5));
        assert_eq!(length(&[0x01, 0]), Length::Complete(258));
    }

    #[test]
    fn identify_roundtrip() {
        let b = identify(3, true);
        assert_eq!(b, 0xC3);
        assert_eq!(
            Message::parse(&[b]),
            Message::Identify {
                disconnect_allowed: true,
                target_routine: false,
                lun: 3
            }
        );
    }

    #[test]
    fn sdtr_and_wdtr() {
        assert_eq!(
            Message::parse(&sdtr(25, 15)),
            Message::SynchronousDataTransferRequest {
                period: 25,
                offset: 15
            }
        );
        assert_eq!(
            Message::parse(&wdtr(1)),
            Message::WideDataTransferRequest { width_exponent: 1 }
        );
        assert_eq!(Message::parse(&[0x01, 3, 0x01, 25]), Message::Truncated);
    }

    #[test]
    fn queue_tags() {
        assert_eq!(
            Message::parse(&[0x20, 7]),
            Message::QueueTag { kind: 0x20, tag: 7 }
        );
        assert_eq!(Message::parse(&[0x21]), Message::Truncated);
        assert_eq!(Message::parse(&[0x23, 1]), Message::IgnoreWideResidue(1));
    }
}
