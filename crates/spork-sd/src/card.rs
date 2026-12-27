//! Card initialization and block access over an [`SdBus`].

use crate::cmd::{self, Resp, RespError, frame, status};
use crate::reg::{self, Cid};

/// Card state `tran` in the card status: ready for a data command.
const STATE_TRAN: u32 = 4;
/// Status polls after a failed write until the card is ready again.
const READY_POLLS: u32 = 250;

/// Errors of the bus layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum BusError {
    /// A command got no response in time.
    Timeout,
    /// A read block's start bit did not come in time.
    DataTimeout,
    /// The command that starts a write answered with error bits in its
    /// card status.
    StartStatus(u32),
    /// The data of a written block did not leave in time.
    DmaTimeout,
    /// No CRC status token followed a written block.
    NoCrcStatus,
    /// The card stayed busy past the limit after a block or a stop.
    Busy,
    /// A data block failed its CRC.
    DataCrc,
    /// The card refused a written block: the CRC status token.
    WriteRejected(u8),
}

/// The SD bus: CLK, CMD and four data lines. Every data phase uses all four
/// lines; the card is switched to the 4-bit bus before the first one.
#[allow(async_fn_in_trait)]
pub trait SdBus {
    /// Sets the clock, at most `hz`, and returns the rate it runs at. With
    /// `high_speed` the card has switched to high speed and launches its
    /// outputs after the rising edge.
    fn set_clock(&mut self, hz: u32, high_speed: bool) -> u32;
    async fn delay_ms(&mut self, ms: u32);
    /// A 48-bit answer to command `index` failed its checks (PLT-057).
    fn wrong_answer(&mut self, _index: u8, _resp: &[u8; 6]) {}
    /// Sends `frame` and receives `resp.bits()` bits into `out`, first bit
    /// in the MSB of `out[0]`.
    async fn command(
        &mut self,
        frame: &[u8; 6],
        resp: Resp,
        out: &mut [u8; 17],
    ) -> Result<(), BusError>;
    /// Sends `frame` (an R1 command) with the data receiver armed, puts its
    /// response into `out` and receives `buf.len() / block` blocks into
    /// `buf`, checking each block's CRC. With `stop`, sends that frame (R1b)
    /// after the last block, its response into `stop_out`, and waits while
    /// the card is busy.
    async fn read(
        &mut self,
        frame: &[u8; 6],
        out: &mut [u8; 17],
        buf: &mut [u8],
        block: usize,
        stop: Option<(&[u8; 6], &mut [u8; 17])>,
    ) -> Result<(), BusError>;
    /// With `start`, sends its frame (an R1 command) and puts the response
    /// into its buffer; without, continues the open write. Then writes the
    /// blocks of `buf`, each followed by its CRC, checking the card's CRC
    /// status and waiting while it is busy. With `stop`, sends that frame
    /// (R1b) after the last block and waits while busy.
    async fn write(
        &mut self,
        start: Option<(&[u8; 6], &mut [u8; 17])>,
        buf: &[u8],
        block: usize,
        stop: Option<(&[u8; 6], &mut [u8; 17])>,
    ) -> Result<(), BusError>;
}

/// Errors of the card layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Error {
    Bus(BusError),
    /// Command index and response problem.
    Response(u8, RespError),
    /// Command index and the error bits of its card status.
    Status(u8, u32),
    /// CMD8 echo wrong or voltage not accepted: not an SD 2.0 card.
    Unsupported,
    /// ACMD41 kept the card busy.
    InitTimeout,
    /// A transfer outside the card or not in whole sectors.
    Range,
}

impl From<BusError> for Error {
    fn from(e: BusError) -> Error {
        Error::Bus(e)
    }
}

/// What initialization found out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct CardInfo {
    pub cid: Cid,
    pub sectors: u64,
    /// SDHC/SDXC: sector addresses.
    pub high_capacity: bool,
    pub rca: u16,
    /// Switched to high speed (SDR25) with CMD6.
    pub high_speed: bool,
    /// Data clock after initialization.
    pub clock_hz: u32,
    pub speed_class: u8,
    pub uhs_grade: u8,
}

/// Clock for identification (PLT-051: 400 kHz or less).
pub const IDENT_HZ: u32 = 400_000;
/// Highest clock in default speed (PLT-054).
pub const DEFAULT_SPEED_HZ: u32 = 25_000_000;
/// Highest clock in high speed.
pub const HIGH_SPEED_HZ: u32 = 50_000_000;
/// Sector size.
pub const SECTOR: usize = 512;

/// Attempts of the identification (PLT-051).
const INIT_ROUNDS: u32 = 8;
/// Clock before each attempt: at least 1 ms and 74 clocks at
/// [`IDENT_HZ`] (power-up sequence, PLT-051).
const POWER_UP_MS: u32 = 2;
/// ACMD41 polls per round, 10 ms apart: one second.
const ACMD41_POLLS: u32 = 100;
const OCR_BUSY: u32 = 1 << 31;
const OCR_CCS: u32 = 1 << 30;
/// HCS and the 2.7–3.6 V window.
const ACMD41_ARG: u32 = (1 << 30) | 0x00FF_8000;

/// An initialized card.
pub struct Card<B: SdBus> {
    bus: B,
    info: CardInfo,
    /// The sector the open multi-block write (CMD25) continues at.
    write_open: Option<u64>,
    /// The refusal the last write repeated its blocks after.
    repeated: Option<Error>,
}

impl<B: SdBus> Card<B> {
    /// Initializes the card (PLT-051) and raises the clock to at most
    /// `max_hz`, switching to high speed first when the card supports it
    /// and `max_hz` is above the default-speed limit (PLT-054).
    pub async fn init(mut bus: B, max_hz: u32) -> Result<Card<B>, (B, Error)> {
        match init(&mut bus, max_hz).await {
            Ok(info) => Ok(Card {
                bus,
                info,
                write_open: None,
                repeated: None,
            }),
            Err(e) => Err((bus, e)),
        }
    }

    pub fn info(&self) -> &CardInfo {
        &self.info
    }

    /// The sector the open multi-block write goes on at, if one is open:
    /// a write there continues it without a command.
    pub fn open_write(&self) -> Option<u64> {
        self.write_open
    }

    pub fn bus(&mut self) -> &mut B {
        &mut self.bus
    }

    pub fn into_bus(self) -> B {
        self.bus
    }

    fn address(&self, lba: u64, len: usize) -> Result<u32, Error> {
        let count = (len / SECTOR) as u64;
        if len == 0 || len % SECTOR != 0 || lba + count > self.info.sectors {
            return Err(Error::Range);
        }
        Ok(if self.info.high_capacity {
            lba as u32
        } else {
            (lba * SECTOR as u64) as u32
        })
    }

    /// Reads whole sectors from `lba` into `buf`: CMD17 for one, CMD18 with
    /// CMD12 for more.
    pub async fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), Error> {
        let addr = self.address(lba, buf.len())?;
        self.flush().await?;
        let mut out = [0u8; 17];
        let mut stop_out = [0u8; 17];
        let multi = buf.len() > SECTOR;
        let index = if multi { 18 } else { 17 };
        let stop = frame(12, 0);
        let r = self
            .bus
            .read(
                &frame(index, addr),
                &mut out,
                buf,
                SECTOR,
                multi.then_some((&stop, &mut stop_out)),
            )
            .await;
        finish(index, &out, r)?;
        if multi {
            // PLT-060a: a read up to the last sector may find the card
            // already past its end when CMD12 arrives.
            let at_end = lba + (buf.len() / SECTOR) as u64 == self.info.sectors;
            let ignore = if at_end { status::OUT_OF_RANGE } else { 0 };
            check_r1_except(12, &stop_out, ignore)?;
        }
        Ok(())
    }

    /// Writes whole sectors from `buf` at `lba`. Writes run as one open
    /// multi-block write (CMD25) while each starts where the last ended, so
    /// the card programs them together; [`Card::flush`] ends it (CMD12).
    /// A write with a refused block is written once more, as a new write
    /// (PLT-059); [`Card::take_repeated`] tells of it.
    pub async fn write(&mut self, lba: u64, buf: &[u8]) -> Result<(), Error> {
        match self.write_once(lba, buf).await {
            Err(e @ Error::Bus(BusError::WriteRejected(_))) => {
                self.repeated = Some(e);
                self.write_once(lba, buf).await
            }
            r => r,
        }
    }

    /// The refusal a write since the last call was repeated after.
    pub fn take_repeated(&mut self) -> Option<Error> {
        self.repeated.take()
    }

    async fn write_once(&mut self, lba: u64, buf: &[u8]) -> Result<(), Error> {
        let addr = self.address(lba, buf.len())?;
        let mut out = [0u8; 17];
        let start = self.write_open != Some(lba);
        if start {
            self.flush().await?;
        }
        let r = self
            .bus
            .write(
                start.then_some((&frame(25, addr), &mut out)),
                buf,
                SECTOR,
                None,
            )
            .await;
        let r = if start {
            finish(25, &out, r).map(|_| ())
        } else {
            r.map_err(Error::Bus)
        };
        match r {
            Ok(()) => {
                self.write_open = Some(lba + (buf.len() / SECTOR) as u64);
                Ok(())
            }
            Err(e) => {
                // End the transfer (CMD12, then the busy wait) and wait for
                // the card to be back in its transfer state, so the next
                // write starts on a card ready for it; the first error is
                // the one reported.
                self.write_open = Some(u64::MAX);
                let _ = self.flush().await;
                let _ = self.ready_for_data().await;
                Err(e)
            }
        }
    }

    /// Ends an open multi-block write (CMD12) and waits until the card has
    /// programmed it.
    pub async fn flush(&mut self) -> Result<(), Error> {
        if self.write_open.take().is_none() {
            return Ok(());
        }
        let mut stop_out = [0u8; 17];
        let r = self
            .bus
            .write(None, &[], SECTOR, Some((&frame(12, 0), &mut stop_out)))
            .await;
        r?;
        check_r1(12, &stop_out).map(|_| ())
    }

    /// Asks the card status (CMD13) until the card is in its transfer
    /// state, at most [`READY_POLLS`] times 1 ms apart.
    async fn ready_for_data(&mut self) -> Result<(), Error> {
        for _ in 0..READY_POLLS {
            let st = r1(&mut self.bus, 13, u32::from(self.info.rca) << 16).await?;
            if (st >> 9) & 0xF == STATE_TRAN {
                return Ok(());
            }
            self.bus.delay_ms(1).await;
        }
        Err(Error::Bus(BusError::Busy))
    }

    /// The card status (CMD13), for presence checks (PLT-058).
    pub async fn status(&mut self) -> Result<u32, Error> {
        self.flush().await?;
        r1(&mut self.bus, 13, u32::from(self.info.rca) << 16).await
    }
}

fn short_of(out: &[u8; 17]) -> [u8; 6] {
    let mut s = [0u8; 6];
    s.copy_from_slice(&out[..6]);
    s
}

/// The outcome of a data command: a card status error explains a failed
/// data phase best, then the bus error, then the response.
fn finish(index: u8, out: &[u8; 17], r: Result<(), BusError>) -> Result<u32, Error> {
    match (check_r1(index, out), r) {
        (Err(e @ Error::Status(..)), _) => Err(e),
        (_, Err(e)) => Err(Error::Bus(e)),
        (st, Ok(())) => st,
    }
}

fn check_r1(index: u8, out: &[u8; 17]) -> Result<u32, Error> {
    check_r1_except(index, out, 0)
}

/// [`check_r1`] with the error bits `ignore` taken as no error.
fn check_r1_except(index: u8, out: &[u8; 17], ignore: u32) -> Result<u32, Error> {
    let st =
        cmd::short(&short_of(out), index, Resp::Short).map_err(|e| Error::Response(index, e))?;
    if st & status::ERRORS & !ignore != 0 {
        return Err(Error::Status(index, st));
    }
    Ok(st)
}

async fn short<B: SdBus>(bus: &mut B, index: u8, arg: u32, kind: Resp) -> Result<u32, Error> {
    let mut out = [0u8; 17];
    bus.command(&frame(index, arg), kind, &mut out).await?;
    let resp = short_of(&out);
    cmd::short(&resp, index, kind).map_err(|e| {
        bus.wrong_answer(index, &resp);
        Error::Response(index, e)
    })
}

async fn r1<B: SdBus>(bus: &mut B, index: u8, arg: u32) -> Result<u32, Error> {
    let st = short(bus, index, arg, Resp::Short).await?;
    if st & status::ERRORS != 0 {
        return Err(Error::Status(index, st));
    }
    Ok(st)
}

async fn app<B: SdBus>(bus: &mut B, rca: u16) -> Result<(), Error> {
    r1(bus, 55, u32::from(rca) << 16).await.map(|_| ())
}

async fn long<B: SdBus>(bus: &mut B, index: u8, arg: u32) -> Result<[u8; 16], Error> {
    let mut out = [0u8; 17];
    bus.command(&frame(index, arg), Resp::Long, &mut out)
        .await?;
    cmd::long(&out).map_err(|e| Error::Response(index, e))
}

async fn read_reg<B: SdBus>(bus: &mut B, index: u8, arg: u32, buf: &mut [u8]) -> Result<(), Error> {
    let mut out = [0u8; 17];
    let block = buf.len();
    let r = bus
        .read(&frame(index, arg), &mut out, buf, block, None)
        .await;
    finish(index, &out, r).map(|_| ())
}

/// CMD0, then CMD8 and ACMD41 until the card is ready; the OCR.
async fn identify<B: SdBus>(bus: &mut B) -> Result<u32, Error> {
    bus.command(&frame(0, 0), Resp::None, &mut [0; 17]).await?;
    bus.delay_ms(1).await;
    let echo = short(bus, 8, 0x1AA, Resp::Short).await?;
    if echo & 0xFFF != 0x1AA {
        return Err(Error::Unsupported);
    }
    for _ in 0..ACMD41_POLLS {
        app(bus, 0).await?;
        let ocr = short(bus, 41, ACMD41_ARG, Resp::ShortNoCrc).await?;
        if ocr & OCR_BUSY != 0 {
            return Ok(ocr);
        }
        bus.delay_ms(10).await;
    }
    Err(Error::InitTimeout)
}

async fn init<B: SdBus>(bus: &mut B, max_hz: u32) -> Result<CardInfo, Error> {
    bus.set_clock(IDENT_HZ, false);
    let mut result = Err(Error::InitTimeout);
    for _ in 0..INIT_ROUNDS {
        // CLK runs freely with CMD released: the wait gives the card its
        // power-up clocks.
        bus.delay_ms(POWER_UP_MS).await;
        result = identify(bus).await;
        // A card still busy after a second of ACMD41 stays unusable.
        if !matches!(result, Err(e) if e != Error::InitTimeout) {
            break;
        }
    }
    let ocr = result?;
    let cid = Cid::parse(&long(bus, 2, 0).await?);
    let rca = (short(bus, 3, 0, Resp::Short).await? >> 16) as u16;
    let csd = long(bus, 9, u32::from(rca) << 16).await?;
    let sectors = reg::csd_sectors(&csd).ok_or(Error::Unsupported)?;
    r1(bus, 7, u32::from(rca) << 16).await?;
    app(bus, rca).await?;
    r1(bus, 6, 2).await?;
    let high_capacity = ocr & OCR_CCS != 0;
    if !high_capacity {
        r1(bus, 16, SECTOR as u32).await?;
    }
    bus.set_clock(max_hz.min(DEFAULT_SPEED_HZ), false);

    let mut ssr = [0u8; 64];
    app(bus, rca).await?;
    read_reg(bus, 13, 0, &mut ssr).await?;

    let mut high_speed = false;
    if max_hz > DEFAULT_SPEED_HZ {
        let mut sw = [0u8; 64];
        read_reg(bus, 6, 0x00FF_FFF1, &mut sw).await?;
        if reg::switch_supports_high_speed(&sw) {
            read_reg(bus, 6, 0x80FF_FFF1, &mut sw).await?;
            high_speed = reg::switch_group1(&sw) == 1;
        }
    }
    let limit = if high_speed {
        HIGH_SPEED_HZ
    } else {
        DEFAULT_SPEED_HZ
    };
    let clock_hz = bus.set_clock(max_hz.min(limit), high_speed);
    Ok(CardInfo {
        cid,
        sectors,
        high_capacity,
        rca,
        high_speed,
        clock_hz,
        speed_class: reg::ssr_speed_class(&ssr),
        uhs_grade: reg::ssr_uhs_grade(&ssr),
    })
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use crate::cmd::RespError;
    use crate::sim::SimCard;
    use embassy_futures::block_on;

    fn init_sim(sim: &mut SimCard, max_hz: u32) -> Result<CardInfo, Error> {
        block_on(Card::init(sim, max_hz))
            .map(|c| *c.info())
            .map_err(|(_, e)| e)
    }

    #[test]
    fn plt_051_initializes_sdhc_card_with_high_speed() {
        let mut sim = SimCard::new(4096, true);
        let info = init_sim(&mut sim, 37_500_000).unwrap();
        assert_eq!(info.sectors, 4096);
        assert!(info.high_capacity && info.high_speed);
        assert_eq!(info.rca, 0x1234);
        assert_eq!(info.clock_hz, 37_500_000);
        assert_eq!((info.speed_class, info.uhs_grade), (10, 1));
        assert_eq!(&info.cid.name, b"SIM01");
        let order: std::vec::Vec<u8> = sim.log.iter().map(|&(i, _)| i).collect();
        assert_eq!(
            order,
            [
                0, 8, 55, 41, 55, 41, 55, 41, 55, 41, 2, 3, 9, 7, 55, 6, 55, 13, 6, 6
            ]
        );
        assert!(sim.wide);
    }

    #[test]
    fn plt_054_stays_at_25_mhz_without_high_speed() {
        let mut sim = SimCard::new(4096, true);
        sim.supports_high_speed = false;
        let info = init_sim(&mut sim, 37_500_000).unwrap();
        assert!(!info.high_speed);
        assert_eq!(info.clock_hz, DEFAULT_SPEED_HZ);
        assert_eq!(
            sim.log.iter().filter(|&&(i, _)| i == 6).count(),
            2,
            "ACMD6 and the CMD6 check"
        );
    }

    #[test]
    fn plt_054_no_switch_when_the_clock_stays_low() {
        let mut sim = SimCard::new(4096, true);
        let info = init_sim(&mut sim, 20_000_000).unwrap();
        assert!(!info.high_speed);
        assert_eq!(info.clock_hz, 20_000_000);
    }

    #[test]
    fn plt_051_retries_identification_up_to_eight_times() {
        let mut sim = SimCard::new(4096, true);
        sim.cmd8_silent = 7;
        assert!(init_sim(&mut sim, 25_000_000).is_ok());
        let mut sim = SimCard::new(4096, true);
        sim.cmd8_silent = 8;
        assert_eq!(
            init_sim(&mut sim, 25_000_000),
            Err(Error::Bus(BusError::Timeout))
        );
        assert_eq!(sim.log.iter().filter(|&&(i, _)| i == 0).count(), 8);
    }

    #[test]
    fn plt_051_power_up_clocks_at_ident_rate_before_each_cmd0() {
        let mut sim = SimCard::new(4096, true);
        sim.cmd55_wrong_index = 3;
        assert!(init_sim(&mut sim, 25_000_000).is_ok());
        let cmd0: std::vec::Vec<usize> =
            (0..sim.log.len()).filter(|&n| sim.log[n].0 == 0).collect();
        assert_eq!(cmd0.len(), 4);
        for n in cmd0 {
            let waited: u32 = sim
                .delays
                .iter()
                .filter(|&&(at, _)| at == n)
                .map(|&(_, ms)| ms)
                .sum();
            assert!(waited >= 1, "1 ms of clock before CMD0 #{n}");
            assert!(waited * IDENT_HZ / 1000 >= 74, "74 clocks");
        }
    }

    #[test]
    fn plt_051_a_wrong_cmd55_answer_ends_the_attempt_and_the_next_one_starts() {
        let mut sim = SimCard::new(4096, true);
        sim.cmd55_wrong_index = 1;
        assert!(init_sim(&mut sim, 25_000_000).is_ok());
        let order: std::vec::Vec<u8> = sim.log.iter().take(6).map(|&(i, _)| i).collect();
        assert_eq!(order, [0, 8, 55, 0, 8, 55]);
        assert_eq!(sim.wrong.len(), 1);
        assert_eq!(sim.wrong[0].0, 55);
        assert_eq!(sim.wrong[0].1[0], 56);
        let mut sim = SimCard::new(4096, true);
        sim.cmd55_wrong_index = 8;
        assert_eq!(
            init_sim(&mut sim, 25_000_000),
            Err(Error::Response(55, RespError::Index))
        );
    }

    #[test]
    fn plt_051_a_card_busy_for_a_second_is_not_tried_again() {
        let mut sim = SimCard::new(4096, true);
        sim.busy_polls = u32::MAX;
        assert_eq!(init_sim(&mut sim, 25_000_000), Err(Error::InitTimeout));
        assert_eq!(sim.log.iter().filter(|&&(i, _)| i == 0).count(), 1);
        assert_eq!(
            sim.log.iter().filter(|&&(i, _)| i == 41).count() as u32,
            ACMD41_POLLS
        );
    }

    #[test]
    fn plt_051_standard_capacity_card_gets_byte_addresses() {
        let mut sim = SimCard::new(64, false);
        let mut card = block_on(Card::init(&mut sim, 25_000_000)).ok().unwrap();
        assert!(!card.info().high_capacity);
        assert_eq!(card.info().sectors, 64);
        let mut buf = [0u8; 1024];
        block_on(card.read(5, &mut buf)).unwrap();
        assert!(buf[..512].iter().all(|&b| b == 5) && buf[512..].iter().all(|&b| b == 6));
        assert!(sim.log.contains(&(16, 512)));
        assert!(sim.log.contains(&(18, 5 * 512)));
        assert_eq!(sim.log.last(), Some(&(12, 0)));
    }

    #[test]
    fn plt_060a_read_to_the_last_sector_ignores_out_of_range_at_stop() {
        let mut sim = SimCard::new(4096, true);
        sim.stop_past_end = true;
        let mut card = block_on(Card::init(&mut sim, 25_000_000)).ok().unwrap();
        let mut back = [0u8; 4096];
        block_on(card.read(4088, &mut back)).unwrap();
        assert_eq!(back[0], 4088u32 as u8);
        assert_eq!(back[4095], 4095u32 as u8);
    }

    #[test]
    fn plt_060a_out_of_range_at_stop_fails_a_read_before_the_end() {
        let mut sim = SimCard::new(4096, true);
        sim.stop_out_of_range = true;
        let mut card = block_on(Card::init(&mut sim, 25_000_000)).ok().unwrap();
        let mut back = [0u8; 4096];
        assert!(matches!(
            block_on(card.read(4080, &mut back)),
            Err(Error::Status(12, st)) if st & status::OUT_OF_RANGE != 0
        ));
    }

    #[test]
    fn plt_060_multi_sector_read_and_write() {
        let mut sim = SimCard::new(4096, true);
        let mut card = block_on(Card::init(&mut sim, 25_000_000)).ok().unwrap();
        let data = [0xA5u8; 4096];
        block_on(card.write(100, &data)).unwrap();
        let mut back = [0u8; 4096];
        block_on(card.read(100, &mut back)).unwrap();
        assert_eq!(back, data);
        block_on(card.write(200, &data[..512])).unwrap();
        let n = sim.log.len();
        assert_eq!(
            &sim.log[n - 5..],
            &[(25, 100), (12, 0), (18, 100), (12, 0), (25, 200)]
        );
    }

    #[test]
    fn plt_060_consecutive_writes_share_one_multi_block_write() {
        let mut sim = SimCard::new(4096, true);
        let mut card = block_on(Card::init(&mut sim, 25_000_000)).ok().unwrap();
        let start = card.bus().log.len();
        for i in 0..4u8 {
            block_on(card.write(300 + u64::from(i) * 8, &[i; 4096])).unwrap();
        }
        // A write elsewhere ends the open one and starts another.
        block_on(card.write(900, &[9; 512])).unwrap();
        block_on(card.flush()).unwrap();
        block_on(card.flush()).unwrap();
        let log: std::vec::Vec<_> = card.bus().log[start..].to_vec();
        assert_eq!(log, [(25, 300), (12, 0), (25, 900), (12, 0)]);
        assert!((0..4).all(|i| sim.sectors[300 + i * 8] == [i as u8; 512]));
        assert_eq!(sim.sectors[900], [9; 512]);
    }

    #[test]
    fn plt_060_web_170_upload_pieces_with_other_card_io_between() {
        // Pieces of an upload continue one write; a read, a status or a
        // write elsewhere between them ends it first, and the next piece
        // starts a write of its own.
        let mut sim = SimCard::new(70_000, true);
        let mut card = block_on(Card::init(&mut sim, 25_000_000)).ok().unwrap();
        let start = card.bus().log.len();
        let piece = [0x5Au8; 7 * 512];
        block_on(card.write(65500, &piece[..7 * 512])).unwrap();
        block_on(card.write(65507, &piece)).unwrap();
        assert_eq!(card.open_write(), Some(65514));
        let mut buf = [0u8; 512];
        block_on(card.read(10, &mut buf)).unwrap();
        assert_eq!(card.open_write(), None);
        block_on(card.write(65514, &piece)).unwrap();
        block_on(card.status()).unwrap();
        block_on(card.write(65521, &piece)).unwrap();
        block_on(card.write(100, &buf)).unwrap();
        block_on(card.write(65528, &piece)).unwrap();
        block_on(card.flush()).unwrap();
        let log: std::vec::Vec<_> = card.bus().log[start..].to_vec();
        assert_eq!(
            log,
            [
                (25, 65500),
                (12, 0),
                (17, 10),
                (25, 65514),
                (12, 0),
                (13, 0x1234 << 16),
                (25, 65521),
                (12, 0),
                (25, 100),
                (12, 0),
                (25, 65528),
                (12, 0)
            ]
        );
        assert!((65500..65535).all(|s| sim.sectors[s] == [0x5A; 512]));
    }

    #[test]
    fn plt_060_web_170_a_failed_write_ends_it_and_the_next_starts_anew() {
        let mut sim = SimCard::new(70_000, true);
        let mut card = block_on(Card::init(&mut sim, 25_000_000)).ok().unwrap();
        let piece = [0x33u8; 7 * 512];
        block_on(card.write(65507, &piece)).unwrap();
        card.bus().fail_next_write = Some(BusError::NoCrcStatus);
        // The card stays in its programming state for two status answers.
        card.bus().prg_after_fail = 2;
        let start = card.bus().log.len();
        assert_eq!(
            block_on(card.write(65514, &piece)),
            Err(Error::Bus(BusError::NoCrcStatus))
        );
        assert_eq!(card.open_write(), None);
        // The piece written again starts its own write and lands: after
        // the stop, the status is asked until the card is in its transfer
        // state.
        block_on(card.write(65514, &piece)).unwrap();
        block_on(card.flush()).unwrap();
        let log: std::vec::Vec<_> = card.bus().log[start..].to_vec();
        let st = (13, 0x1234 << 16);
        assert_eq!(log, [(12, 0), st, st, st, (25, 65514), (12, 0)]);
        assert!((65507..65521).all(|s| sim.sectors[s] == [0x33; 512]));
    }

    #[test]
    fn plt_059_a_refused_write_is_repeated_once() {
        let refused = BusError::WriteRejected(0b101);
        let mut sim = SimCard::new(1000, true);
        let mut card = block_on(Card::init(&mut sim, 25_000_000)).ok().unwrap();
        block_on(card.write(100, &[1; 1024])).unwrap();
        assert_eq!(card.take_repeated(), None);
        // Refused once within the open write: a new write at the same
        // sector lands.
        card.bus().fail_next_write = Some(refused);
        let start = card.bus().log.len();
        block_on(card.write(102, &[2; 1024])).unwrap();
        assert_eq!(card.take_repeated(), Some(Error::Bus(refused)));
        assert_eq!(card.take_repeated(), None);
        assert_eq!(card.open_write(), Some(104));
        let st = (13, 0x1234 << 16);
        assert_eq!(card.bus().log[start..], [(12, 0), st, (25, 102)]);
        // Refused twice: the error is the caller's.
        card.bus().fail_next_write = Some(refused);
        card.bus().fail_write_after = Some(refused);
        assert_eq!(
            block_on(card.write(104, &[3; 512])),
            Err(Error::Bus(refused))
        );
        assert_eq!(card.open_write(), None);
        assert_eq!(sim.sectors[101], [1; 512]);
        assert_eq!(sim.sectors[102..104], [[2; 512]; 2]);
        assert_eq!(sim.sectors[104], [104; 512]);
    }

    #[test]
    fn plt_059_errors_name_the_problem() {
        let mut sim = SimCard::new(4096, true);
        let mut card = block_on(Card::init(&mut sim, 25_000_000)).ok().unwrap();
        let mut buf = [0u8; 512];
        assert_eq!(block_on(card.read(4096, &mut buf)), Err(Error::Range));
        assert_eq!(block_on(card.read(0, &mut buf[..100])), Err(Error::Range));
        card.bus().corrupt_next_block = true;
        assert_eq!(
            block_on(card.read(0, &mut buf)),
            Err(Error::Bus(BusError::DataCrc))
        );
        assert!(block_on(card.status()).is_ok());
    }
}
