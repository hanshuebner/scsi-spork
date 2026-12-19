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

    /// The 588 stereo samples of a raw audio sector (16 bits
    /// little-endian, left first, CDR-45) routed to the outputs with
    /// [`Self::mix`], one frame at a time.
    pub fn render(&self, max_volume: u8, sector: &[u8], mut put: impl FnMut([i16; 2])) {
        for f in sector.chunks_exact(4) {
            let l = i16::from_le_bytes([f[0], f[1]]);
            let r = i16::from_le_bytes([f[2], f[3]]);
            put(self.mix(max_volume, [l, r]));
        }
    }
}

/// Bookkeeping of an audio output that plays a ring of `N` frames over
/// and over (PLT-143): the output's read position, how far the writer is
/// ahead of it, and which sector each written stretch came from (CDR-53).
/// Positions count frames since the start and are never reduced modulo
/// `N` except to index the ring.
#[derive(Clone, Debug)]
pub struct Feed<const N: usize> {
    written: u64,
    played: u64,
    /// Start frame and LBA of the last sectors written, oldest first.
    sectors: [(u64, Option<u32>); FEED_SECTORS],
    count: usize,
    /// Frames of silence written since the last audio.
    zeros: u64,
}

/// Sectors [`Feed`] remembers: more than a ring holds.
const FEED_SECTORS: usize = 16;

/// Frames left free between the writer and the read position.
pub const FEED_GAP: usize = 16;

impl<const N: usize> Default for Feed<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> Feed<N> {
    pub const fn new() -> Self {
        Self {
            written: 0,
            played: 0,
            sectors: [(0, None); FEED_SECTORS],
            count: 0,
            zeros: N as u64,
        }
    }

    /// Takes the output's read position in the ring. With `stale` the
    /// output may have gone round the ring since the last call. Returns
    /// true when the output played past what was written while audio was
    /// queued (an underrun); the writer then starts again at the read
    /// position.
    pub fn read_at(&mut self, index: usize, stale: bool) -> bool {
        let at = (self.played % N as u64) as usize;
        self.played += ((index + N - at % N) % N) as u64;
        if self.played <= self.written && !stale {
            return false;
        }
        let underrun = self.zeros < N as u64;
        if stale {
            // Somewhere after the last known position: anchor the count
            // at least one ring later, at the same index.
            self.played += N as u64;
        }
        self.written = self.played;
        self.count = 0;
        underrun
    }

    /// Frames the writer may write now.
    pub fn room(&self) -> usize {
        (N - FEED_GAP).saturating_sub((self.written - self.played) as usize)
    }

    /// The ring index of the next frame to write.
    pub fn write_index(&self) -> usize {
        (self.written % N as u64) as usize
    }

    /// The writer put `frames` frames into the ring from
    /// [`Self::write_index`] on: the sector at `lba`, or silence with
    /// `None`.
    pub fn wrote(&mut self, frames: usize, lba: Option<u32>) {
        if lba.is_some() {
            self.zeros = 0;
        } else {
            self.zeros += frames as u64;
        }
        if self.count == FEED_SECTORS {
            self.sectors.copy_within(1.., 0);
            self.count -= 1;
        }
        self.sectors[self.count] = (self.written, lba);
        self.count += 1;
        self.written += frames as u64;
    }

    /// The whole ring holds silence: nothing needs writing while no
    /// audio plays.
    pub fn silent(&self) -> bool {
        self.zeros >= N as u64
    }

    /// Drops what is queued: the next write follows the read position
    /// (a stopped play operation, CDR-48).
    pub fn cut(&mut self) {
        self.written = self.played;
        self.count = 0;
        // The frames behind the read position hold audio until the
        // writer comes round to them.
        if !self.silent() {
            self.zeros = 0;
        }
    }

    /// Drops what is queued from `margin` frames after the read position
    /// on, for a pause (CDR-47): the writer goes on there. Returns where
    /// the dropped audio starts, as the sector and the frames of it
    /// already played, so the play operation resumes there; `None` when
    /// no audio was queued past that point.
    pub fn cut_at(&mut self, margin: usize) -> Option<(u32, usize)> {
        let at = self.played + margin as u64;
        let resume = self.sectors[..self.count]
            .iter()
            .enumerate()
            .find_map(|(i, (start, lba))| {
                let end = self
                    .sectors
                    .get(i + 1)
                    .filter(|_| i + 1 < self.count)
                    .map_or(self.written, |s| s.0);
                let lba = (*lba)?;
                (end > at).then(|| (lba, at.saturating_sub(*start) as usize))
            });
        if at < self.written {
            self.written = at;
        }
        self.count = 0;
        if !self.silent() {
            self.zeros = 0;
        }
        resume
    }

    /// The LBA of the sector the output plays now (CDR-53); `None` for
    /// silence or when nothing is known.
    pub fn playing(&self) -> Option<u32> {
        self.sectors[..self.count]
            .iter()
            .rev()
            .find(|(start, _)| *start <= self.played)
            .and_then(|(_, lba)| *lba)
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
    fn cdr_55_render_routes_every_sample_of_a_sector() {
        let mut sector = [0u8; 2352];
        for (k, f) in sector.chunks_exact_mut(4).enumerate() {
            f[..2].copy_from_slice(&(k as i16).to_le_bytes());
            f[2..].copy_from_slice(&(-(k as i16)).to_le_bytes());
        }
        let mut p = Ports::new(0xFF);
        p.0[0].channel = 0x02;
        p.0[1].channel = 0x01;
        let mut out = [[0i16; 2]; 588];
        let mut n = 0;
        p.render(100, &sector, |s| {
            out[n] = s;
            n += 1;
        });
        assert_eq!(n, 588);
        assert_eq!(out[5], [-5, 5]);
        assert_eq!(out[587], [-587, 587]);
    }

    #[test]
    fn plt_143_feed_follows_the_read_position_around_the_ring() {
        let mut f = Feed::<1024>::new();
        assert!(f.silent());
        assert_eq!(f.room(), 1024 - FEED_GAP);
        f.wrote(588, Some(10));
        f.wrote(400, Some(11));
        assert_eq!(f.room(), 1024 - FEED_GAP - 988);
        assert!(!f.read_at(100, false));
        assert_eq!(f.playing(), Some(10));
        assert!(!f.read_at(600, false));
        assert_eq!(f.playing(), Some(11));
        // Round the ring: index 10 is frame 1034, in the third sector.
        f.wrote(588, Some(12));
        assert_eq!(f.write_index(), (988 + 588) % 1024);
        assert!(!f.read_at(10, false));
        assert_eq!(f.playing(), Some(12));
        // Index 600 again is frame 1624, past the 1576 written.
        assert!(f.read_at(600, false));
    }

    #[test]
    fn plt_143_feed_reports_an_underrun_and_starts_at_the_read_position() {
        let mut f = Feed::<1024>::new();
        f.wrote(200, Some(1));
        // The output went past frame 200.
        assert!(f.read_at(300, false));
        assert_eq!(f.write_index(), 300);
        assert_eq!(f.room(), 1024 - FEED_GAP);
        // Too long away: also an underrun while audio was queued.
        f.wrote(588, Some(2));
        assert!(f.read_at(500, true));
        assert_eq!(f.write_index(), 500);
    }

    #[test]
    fn plt_143_feed_idles_on_silence_without_underruns() {
        let mut f = Feed::<1024>::new();
        f.wrote(588, Some(1));
        f.wrote(588, None);
        assert!(!f.silent());
        assert!(!f.read_at(500, false));
        f.cut();
        assert_eq!(f.write_index(), 500);
        f.wrote(1024 - FEED_GAP, None);
        assert!(!f.silent());
        f.wrote(FEED_GAP, None);
        assert!(f.silent());
        // Idle: the output runs on through the silent ring.
        assert!(!f.read_at(100, false));
        assert!(!f.read_at(900, true));
        assert_eq!(f.playing(), None);
    }

    #[test]
    fn cdr_47_feed_cut_for_a_pause_names_the_first_frame_not_played() {
        let mut f = Feed::<4096>::new();
        f.wrote(100, None);
        f.wrote(588, Some(20));
        f.wrote(588, Some(21));
        assert!(!f.read_at(400, false));
        // Frame 432 is frame 332 of sector 20.
        assert_eq!(f.cut_at(32), Some((20, 332)));
        assert_eq!(f.write_index(), 432);
        assert_eq!(f.playing(), None);
        // Inside the leading silence: the first audio sector from its
        // start.
        let mut f = Feed::<4096>::new();
        f.wrote(100, None);
        f.wrote(588, Some(20));
        assert_eq!(f.cut_at(32), Some((20, 0)));
        // Nothing queued past the margin.
        let mut f = Feed::<4096>::new();
        f.wrote(20, Some(5));
        assert_eq!(f.cut_at(32), None);
        assert_eq!(f.write_index(), 20);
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
