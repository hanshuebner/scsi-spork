//! Card initialization and block access over an [`SdBus`].

use crate::cmd::{self, Resp, RespError, frame, status};
use crate::reg::{self, Cid};

/// Errors of the bus layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum BusError {
    /// No response or data start bit in time, or busy for too long.
    Timeout,
    /// A data block failed its CRC.
    DataCrc,
    /// The card refused a written block (CRC status token).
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
    /// Sends `frame` (an R1 command), puts its response into `out` and
    /// writes the blocks of `buf`, each followed by its CRC, checking the
    /// card's CRC status and waiting while it is busy. With `stop`, sends
    /// that frame (R1b) after the last block and waits while busy.
    async fn write(
        &mut self,
        frame: &[u8; 6],
        out: &mut [u8; 17],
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

/// Rounds of the CMD8/ACMD41 sequence (PLT-051).
const INIT_ROUNDS: u32 = 5;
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
}

impl<B: SdBus> Card<B> {
    /// Initializes the card (PLT-051) and raises the clock to at most
    /// `max_hz`, switching to high speed first when the card supports it
    /// and `max_hz` is above the default-speed limit (PLT-054).
    pub async fn init(mut bus: B, max_hz: u32) -> Result<Card<B>, (B, Error)> {
        match init(&mut bus, max_hz).await {
            Ok(info) => Ok(Card { bus, info }),
            Err(e) => Err((bus, e)),
        }
    }

    pub fn info(&self) -> &CardInfo {
        &self.info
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
            check_r1(12, &stop_out)?;
        }
        Ok(())
    }

    /// Writes whole sectors from `buf` at `lba`: CMD24 for one; for more,
    /// ACMD23 with the block count so the card erases ahead, then CMD25
    /// and CMD12.
    pub async fn write(&mut self, lba: u64, buf: &[u8]) -> Result<(), Error> {
        let addr = self.address(lba, buf.len())?;
        let mut out = [0u8; 17];
        let mut stop_out = [0u8; 17];
        let multi = buf.len() > SECTOR;
        if multi {
            app(&mut self.bus, self.info.rca).await?;
            r1(&mut self.bus, 23, (buf.len() / SECTOR) as u32).await?;
        }
        let index = if multi { 25 } else { 24 };
        let stop = frame(12, 0);
        let r = self
            .bus
            .write(
                &frame(index, addr),
                &mut out,
                buf,
                SECTOR,
                multi.then_some((&stop, &mut stop_out)),
            )
            .await;
        finish(index, &out, r)?;
        if multi {
            check_r1(12, &stop_out)?;
        }
        Ok(())
    }

    /// The card status (CMD13), for presence checks (PLT-058).
    pub async fn status(&mut self) -> Result<u32, Error> {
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
    let st =
        cmd::short(&short_of(out), index, Resp::Short).map_err(|e| Error::Response(index, e))?;
    if st & status::ERRORS != 0 {
        return Err(Error::Status(index, st));
    }
    Ok(st)
}

async fn short<B: SdBus>(bus: &mut B, index: u8, arg: u32, kind: Resp) -> Result<u32, Error> {
    let mut out = [0u8; 17];
    bus.command(&frame(index, arg), kind, &mut out).await?;
    cmd::short(&short_of(&out), index, kind).map_err(|e| Error::Response(index, e))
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
    bus.delay_ms(1).await;
    let mut result = Err(Error::InitTimeout);
    for _ in 0..INIT_ROUNDS {
        result = identify(bus).await;
        if result.is_ok() {
            break;
        }
        bus.delay_ms(10).await;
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
    fn plt_051_retries_cmd8_up_to_five_rounds() {
        let mut sim = SimCard::new(4096, true);
        sim.cmd8_silent = 4;
        assert!(init_sim(&mut sim, 25_000_000).is_ok());
        let mut sim = SimCard::new(4096, true);
        sim.cmd8_silent = 5;
        assert_eq!(
            init_sim(&mut sim, 25_000_000),
            Err(Error::Bus(BusError::Timeout))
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
            &sim.log[n - 7..],
            &[
                (55, 0x1234 << 16),
                (23, 8),
                (25, 100),
                (12, 0),
                (18, 100),
                (12, 0),
                (24, 200)
            ]
        );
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
