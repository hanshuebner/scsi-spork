//! CD audio playback state (CDR-41 to CDR-55): what the host sees of a
//! play operation. The firmware's audio output pulls the sectors with
//! [`CdRom::next_audio_sector`](crate::CdRom::next_audio_sector) and routes
//! them with [`Ports::mix`].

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

    /// The output gain (0–255) of each port: its volume scaled by
    /// `max_volume` percent (CDR-55).
    fn gain(&self, port: usize, max_volume: u8) -> i32 {
        i32::from(self.0[port].volume) * i32::from(max_volume.min(100)) / 100
    }

    /// One stereo sample of the disc routed to the outputs (CDR-55): port
    /// 0 drives the left output and port 1 the right. Each port outputs
    /// the disc channels its channel selection names (bit 0 the left disc
    /// channel, bit 1 the right), the mean of both when it names both,
    /// silence when it names none, scaled by its gain.
    pub fn mix(&self, max_volume: u8, sample: [i16; 2]) -> [i16; 2] {
        let mut out = [0i16; 2];
        for (port, o) in out.iter_mut().enumerate() {
            let channels = self.0[port].channel & 0x03;
            let (sum, n) = (0..2)
                .filter(|c| channels & (1 << c) != 0)
                .fold((0i32, 0i32), |(sum, n), c| {
                    (sum + i32::from(sample[c]), n + 1)
                });
            if n > 0 {
                *o = (sum / n * self.gain(port, max_volume) / 255) as i16;
            }
        }
        out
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
    fn cdr_55_channel_selection_routes_disc_channels() {
        let mut p = Ports::new(0xFF);
        let s = [1000, -2000];
        assert_eq!(p.mix(100, s), [1000, -2000]);
        assert_eq!(p.mix(50, s), [498, -996]);
        // Swapped channels.
        p.0[0].channel = 0x02;
        p.0[1].channel = 0x01;
        assert_eq!(p.mix(100, s), [-2000, 1000]);
        // Mono: both ports play the mean of both channels.
        p.0[0].channel = 0x03;
        p.0[1].channel = 0x03;
        assert_eq!(p.mix(100, s), [-500, -500]);
        // Left channel on both outputs, right port muted by volume.
        p.0[0].channel = 0x01;
        p.0[1].channel = 0x01;
        p.0[1].volume = 0;
        assert_eq!(p.mix(100, s), [1000, 0]);
        // No channel selected: silence.
        p.0[0].channel = 0x00;
        assert_eq!(p.mix(100, s), [0, 0]);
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
