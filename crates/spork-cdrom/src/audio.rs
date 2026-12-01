//! CD audio playback state (CDR-41 to CDR-55): what the host sees of a
//! play operation. The firmware's audio output pulls the sectors with
//! [`CdRom::next_audio_sector`](crate::CdRom::next_audio_sector) and scales
//! them with [`Ports::gains`].

/// Audio status of READ SUB-CHANNEL (CDR-52).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum AudioStatus {
    /// No current audio status (15h).
    None,
    /// Play operation in progress (11h).
    Playing,
    /// Play operation paused (12h).
    Paused,
    /// Play operation completed (13h), reported once.
    Completed,
    /// Play operation stopped by an error (14h), reported once.
    Error,
}

impl AudioStatus {
    pub fn code(self) -> u8 {
        match self {
            AudioStatus::None => 0x15,
            AudioStatus::Playing => 0x11,
            AudioStatus::Paused => 0x12,
            AudioStatus::Completed => 0x13,
            AudioStatus::Error => 0x14,
        }
    }
}

/// Channel selection and volume of one output port (CDR-54, mode page
/// 0Eh).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Port {
    pub channel: u8,
    pub volume: u8,
}

/// Output ports 0 (left) and 1 (right).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Ports(pub [Port; 2]);

impl Ports {
    /// Port 0 plays channel 1, port 1 channel 2, both at `volume`
    /// (`CDAVolume`, CDR-54).
    pub fn new(volume: u8) -> Self {
        Ports([
            Port {
                channel: 0x01,
                volume,
            },
            Port {
                channel: 0x02,
                volume,
            },
        ])
    }

    /// Gains of the left and right output (0–255): each port's volume
    /// scaled by `max_volume` percent, 0 for a port whose channel selection
    /// lacks its own channel (CDR-55).
    pub fn gains(&self, max_volume: u8) -> [u8; 2] {
        let max = u32::from(max_volume.min(100));
        let gain = |i: usize| {
            let p = self.0[i];
            if p.channel & (1 << i) == 0 {
                0
            } else {
                (u32::from(p.volume) * max / 100) as u8
            }
        };
        [gain(0), gain(1)]
    }
}

/// What [`CdRom::next_audio_sector`](crate::CdRom::next_audio_sector)
/// produced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum AudioFrame {
    /// Nothing is playing.
    Idle,
    /// Playback is paused: the sector holds silence (CDR-47).
    Silence,
    /// The sector at this LBA, 588 stereo samples of 16 bits little-endian.
    Sector(u32),
}

/// Play state of one target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Audio {
    pub status: AudioStatus,
    /// LBA of the sector being played (CDR-53).
    pub position: u32,
    /// Next sector to play.
    pub next: u32,
    /// End of the play range (exclusive).
    pub end: u32,
    pub ports: Ports,
}

impl Audio {
    pub fn new(volume: u8) -> Self {
        Self {
            status: AudioStatus::None,
            position: 0,
            next: 0,
            end: 0,
            ports: Ports::new(volume),
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(self.status, AudioStatus::Playing | AudioStatus::Paused)
    }

    pub fn play(&mut self, start: u32, end: u32) {
        self.status = AudioStatus::Playing;
        self.position = start;
        self.next = start;
        self.end = end;
    }

    /// Stops a play operation; the status becomes "no status".
    pub fn stop(&mut self) {
        if self.is_active() {
            self.status = AudioStatus::None;
        }
    }

    /// The status for READ SUB-CHANNEL; completed and error are reported
    /// once (CDR-52).
    pub fn take_status(&mut self) -> AudioStatus {
        let s = self.status;
        if matches!(s, AudioStatus::Completed | AudioStatus::Error) {
            self.status = AudioStatus::None;
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cdr_55_gains() {
        let mut p = Ports::new(0xFF);
        assert_eq!(p.gains(100), [0xFF, 0xFF]);
        assert_eq!(p.gains(50), [0x7F, 0x7F]);
        p.0[1].channel = 0x01;
        p.0[0].volume = 0x40;
        assert_eq!(p.gains(100), [0x40, 0]);
    }

    #[test]
    fn cdr_52_completed_is_reported_once() {
        let mut a = Audio::new(0x3F);
        a.status = AudioStatus::Completed;
        assert_eq!(a.take_status().code(), 0x13);
        assert_eq!(a.take_status().code(), 0x15);
        a.play(10, 20);
        assert_eq!(a.take_status().code(), 0x11);
        a.stop();
        assert_eq!(a.take_status().code(), 0x15);
    }
}
