//! The installation of PLT-115, run from RAM, on both chips.
//!
//! [`install`] runs in flash: it takes the board off the bus and out of
//! use (core 1 back in the boot ROM, interrupts off, every pin but the SD card's
//! and the LED's released as after a reset, DMA stopped), prepares the SD
//! card's receiver, looks up the boot ROM's flash functions and copies
//! the installer and its parameters into the bus's idle buffers. The
//! installer, the functions of section `.spork_installer`, then reads the
//! image from the card a 4 KiB sector at a time with its own SD read (no
//! file system: the sector ranges are resolved before) and writes the
//! main firmware region with the boot ROM: the first sector is erased
//! first and written last; every sector is read back and compared, up to
//! 3 tries. A watchdog reset ends it.
//!
//! The installer may not touch the flash while it runs: it calls nothing
//! outside its section (no `memcpy`, no division helpers, no panics) and
//! reads no constants outside its own code. `tools/release-image.py`
//! checks the built section for calls and addresses outside it.

use core::ptr::{read_volatile, write_volatile};

use embassy_rp::pac;
use spork_fs::Extent;

use crate::board::current as board;
use crate::storage::{CardState, SharedCard};
use crate::textlog::{log_info, log_warn};

/// A range of the image file: its first file sector, the card sector it
/// lies at and its length in sectors.
#[repr(C)]
#[derive(Clone, Copy)]
struct Range {
    file: u32,
    lba: u32,
    sectors: u32,
}

const MAX_RANGES: usize = crate::storage::EXTENTS;

/// What the installer gets, in RAM.
#[repr(C)]
struct Params {
    connect: unsafe extern "C" fn(),
    exit_xip: unsafe extern "C" fn(),
    erase: unsafe extern "C" fn(u32, usize, u32, u8),
    program: unsafe extern "C" fn(u32, *const u8, usize),
    flush: unsafe extern "C" fn(),
    enter_xip: unsafe extern "C" fn(),
    /// Bytes of the image.
    len: u32,
    /// 1 when the card addresses blocks (SDHC, SDXC), 0 for bytes.
    block_addressing: u32,
    /// The status LED's GPIO bit in its bank, 0 without one (on a
    /// wireless module it is the WiFi chip's, which is off), and the SIO
    /// register that toggles it.
    led: u32,
    led_xor: u32,
    ranges: u32,
    range: [Range; MAX_RANGES],
    /// 4 KiB, word-aligned.
    buf: *mut u32,
    /// What the installer last did, for a debugger: `DIAG_MAGIC`, the
    /// flash sector, the reason of the last failure (`FAIL_*`), the last
    /// response's first word, the response and data words received, the
    /// block's CRC as received (high, low).
    diag: [u32; 8],
}

const DIAG_MAGIC: u32 = 0x494b_5053; // "SPKI"
const FAIL_RANGE: u32 = 1;
const FAIL_TIMEOUT: u32 = 2;
const FAIL_RESPONSE: u32 = 3;
const FAIL_CRC: u32 = 4;
const FAIL_COMPARE: u32 = 5;
/// Built with `SPORK_INSTALLER_HALT` set, the installer stops in RAM at
/// its end instead of restarting, for a debugger to read `diag`.
const HALT: bool = option_env!("SPORK_INSTALLER_HALT").is_some();

unsafe extern "C" {
    static __spork_installer_start: u8;
    static __spork_installer_end: u8;
}

const SECTOR: u32 = 4096;
const PIO1: usize = 0x5030_0000;
const PIO_CTRL: usize = PIO1;
const PIO_FSTAT: usize = PIO1 + 0x004;
const PIO_TXF0: usize = PIO1 + 0x010;
const PIO_RXF0: usize = PIO1 + 0x020;
const CMD_SM: usize = 0;
const RX_SM: usize = 1;
const SIO_GPIO_IN: usize = 0xd000_0004;
/// DAT0, low while the card is busy.
const DAT0: u32 = board::SD_D0 as u32;
/// The SD card's six GPIOs from CLK on.
const SD_PINS: core::ops::Range<usize> = board::SD_CLK as usize..board::SD_CLK as usize + 6;
// The chips' own addresses (RP2040 and RP2350 datasheets; the PAC's
// offsets): the timer, the SIO's GPIO set and toggle registers, the
// flash's uncached alias, the PSM's watchdog selection without the two
// oscillators, the watchdog.
#[cfg(feature = "rp2040")]
mod chip {
    pub const TIMERAWL: usize = 0x4005_4028;
    pub const SIO_GPIO_OE_SET: usize = 0xd000_0024;
    pub const SIO_GPIO_OUT_XOR: usize = 0xd000_001c;
    /// The chip has one bank of GPIOs.
    pub const SIO_GPIO_HI_OE_SET: usize = SIO_GPIO_OE_SET;
    pub const SIO_GPIO_HI_OUT_XOR: usize = SIO_GPIO_OUT_XOR;
    pub const XIP_NOCACHE_NOALLOC: u32 = 0x1300_0000;
    pub const PSM_WDSEL: usize = 0x4001_0008;
    /// Every domain but ROSC (bit 0) and XOSC (bit 1).
    pub const WDSEL: u32 = 0x0001_fffc;
    pub const WATCHDOG_CTRL: usize = 0x4005_8000;
    /// GPIOs of the chip.
    pub const PINS: usize = 30;
    pub const SIO_FUNC: u8 = super::pac::io::vals::Gpio0ctrlFuncsel::SIO_0 as u8;
}
#[cfg(feature = "rp2350")]
mod chip {
    pub const TIMERAWL: usize = 0x400b_0028;
    pub const SIO_GPIO_OE_SET: usize = 0xd000_0038;
    pub const SIO_GPIO_OUT_XOR: usize = 0xd000_0028;
    /// The same for GPIO 32 to 47.
    pub const SIO_GPIO_HI_OE_SET: usize = 0xd000_003c;
    pub const SIO_GPIO_HI_OUT_XOR: usize = 0xd000_002c;
    pub const XIP_NOCACHE_NOALLOC: u32 = 0x1400_0000;
    pub const PSM_WDSEL: usize = 0x4001_8008;
    /// Every domain (bits 0 to 24) but ROSC (bit 2) and XOSC (bit 3).
    pub const WDSEL: u32 = 0x01ff_fff3;
    pub const WATCHDOG_CTRL: usize = 0x400d_8000;
    /// GPIOs of the RP2350A, and of the RP2350B on the Basic board.
    #[cfg(not(feature = "basic"))]
    pub const PINS: usize = 30;
    #[cfg(feature = "basic")]
    pub const PINS: usize = 48;
    pub const SIO_FUNC: u8 = super::pac::io::vals::Gpio0ctrlFuncsel::SIOB_PROC_0 as u8;
}
use chip::*;

/// Installs the checked image `FILE` (PLT-115): does not return. Refuses
/// with the reason, before anything stops, when the file cannot be
/// installed.
pub fn install(shared: &'static SharedCard, len: u32, version: &str) -> Result<(), &'static str> {
    // The board's SD card and status LED (`board::current`).
    let led_gpio = board::LED_GPIO as usize;
    let led_hi = led_gpio >= 32;
    let mut p = Params {
        connect: embassy_rp::rom_data::connect_internal_flash::ptr(),
        exit_xip: embassy_rp::rom_data::flash_exit_xip::ptr(),
        erase: embassy_rp::rom_data::flash_range_erase::ptr(),
        program: embassy_rp::rom_data::flash_range_program::ptr(),
        flush: embassy_rp::rom_data::flash_flush_cache::ptr(),
        enter_xip: embassy_rp::rom_data::flash_enter_cmd_xip::ptr(),
        len,
        block_addressing: 0,
        led: if crate::led::on_gpio() {
            1 << (led_gpio % 32)
        } else {
            0
        },
        led_xor: if led_hi {
            SIO_GPIO_HI_OUT_XOR
        } else {
            SIO_GPIO_OUT_XOR
        } as u32,
        ranges: 0,
        range: [Range {
            file: 0,
            lba: 0,
            sectors: 0,
        }; MAX_RANGES],
        buf: core::ptr::null_mut(),
        diag: [DIAG_MAGIC, 0, 0, 0, 0, 0, 0, 0],
    };
    // The file's sector ranges (at most 32; PLT-115 step 2).
    {
        let mut dev = crate::storage::SdHandle(shared);
        let extents: Option<heapless::Vec<Extent, MAX_RANGES>> = embassy_futures::block_on(async {
            let vol = spork_fs::Volume::mount(&mut dev).await.ok()?;
            let e = vol.lookup(&mut dev, super::FILE).await.ok()??;
            let f = spork_fs::File::<MAX_RANGES>::open(&vol, &mut dev, &e)
                .await
                .ok()?;
            if f.size() < u64::from(len) {
                return None;
            }
            Some(f.extents().iter().copied().collect())
        });
        let extents = extents.ok_or(
            "spork-update.bin cannot be read, or it is in more than 32 pieces on the card",
        )?;
        for (r, e) in p.range.iter_mut().zip(&extents) {
            *r = Range {
                file: e.file_sector as u32,
                lba: e.lba as u32,
                sectors: e.sectors as u32,
            };
        }
        p.ranges = extents.len() as u32;
    }
    // The log line goes to the card first: the log writes through the
    // card's cell, which the installation then holds to the end.
    log_info!("Installing firmware {}, the board restarts", version);
    crate::textlog::flush();
    // The card ends its open multi-block write (CMD12): in its receive
    // state it would ignore the installer's reads.
    let _ = embassy_futures::block_on(spork_fs::BlockDevice::flush(&mut crate::storage::SdHandle(
        shared,
    )));
    let mut card = shared.borrow_mut();
    let CardState::Ready(card) = &mut *card else {
        return Err("no SD card");
    };
    p.block_addressing = u32::from(card.0.info().high_capacity);

    // The watchdog's timer stops: the installation takes longer than a
    // fallback timeout.
    pac::WATCHDOG.ctrl().modify(|w| w.set_enable(false));
    // Core 1 (USB, WiFi, the web interface) restarts into the boot ROM,
    // where it waits for a start without touching the flash. It is not
    // left in reset: the PSM keeps that through the watchdog reset, and
    // the next firmware could not start it.
    pac::PSM.frce_off().modify(|w| w.set_proc1(true));
    while !pac::PSM.frce_off().read().proc1() {}
    pac::PSM.frce_off().modify(|w| w.set_proc1(false));
    cortex_m::interrupt::disable();
    // Every DMA channel stops; the installer reads the card's FIFOs.
    pac::DMA.chan_abort().write(|w| w.set_chan_abort(0xffff));
    while pac::DMA.chan_abort().read().chan_abort() != 0 {}
    // The SCSI bus and the WiFi chip let go: their pins return to the
    // state of a reset, as at a restart.
    pac::PIO0.ctrl().write(|w| w.set_sm_enable(0));
    for pin in 0..PINS {
        if SD_PINS.contains(&pin) || (pin == led_gpio && p.led != 0) {
            continue;
        }
        pac::IO_BANK0
            .gpio(pin)
            .ctrl()
            .write(|w| w.set_funcsel(pac::io::vals::Gpio0ctrlFuncsel::NULL as u8));
    }
    if p.led != 0 {
        pac::IO_BANK0
            .gpio(led_gpio)
            .ctrl()
            .write(|w| w.set_funcsel(SIO_FUNC));
        let oe_set = if led_hi {
            SIO_GPIO_HI_OE_SET
        } else {
            SIO_GPIO_OE_SET
        };
        // SAFETY: a write to the SIO's output enable set register.
        unsafe { write_volatile(oe_set as *mut u32, p.led) };
    }
    card.0.bus().prepare_installer();

    // The installer, its parameters and its buffer go into the bus's
    // idle buffers, which nothing uses from here on.
    let (idle, idle_len) = crate::storage::idle_region();
    // The linker's symbols of the section; only their addresses are taken.
    let (start, end) = (
        &raw const __spork_installer_start as usize,
        &raw const __spork_installer_end as usize,
    );
    let code = end - start;
    let params_at = (idle as usize + code).next_multiple_of(8);
    let buf_at = (params_at + core::mem::size_of::<Params>()).next_multiple_of(4);
    assert!(buf_at + SECTOR as usize <= idle as usize + idle_len);
    p.buf = buf_at as *mut u32;
    // SAFETY: the idle region is the bus's and nothing runs on the bus;
    // the code is copied as words from its 4-aligned section.
    unsafe {
        for i in (0..code).step_by(4) {
            write_volatile(
                idle.add(i).cast::<u32>(),
                read_volatile((start + i) as *const u32),
            );
        }
        core::ptr::write(params_at as *mut Params, p);
        let entry = idle as usize + (run as *const () as usize - start);
        let run_in_ram: unsafe extern "C" fn(*mut Params) -> ! = core::mem::transmute(entry);
        cortex_m::asm::dsb();
        cortex_m::asm::isb();
        run_in_ram(params_at as *mut Params)
    }
}

/// Logs why the installation did not start.
pub fn refused(why: &str) {
    log_warn!("Firmware installation not started: {}", why);
}

#[inline(always)]
fn reg(a: usize) -> u32 {
    // SAFETY: a register or RAM word the installer owns.
    unsafe { read_volatile(a as *const u32) }
}

#[inline(always)]
fn set(a: usize, v: u32) {
    // SAFETY: as in `reg`.
    unsafe { write_volatile(a as *mut u32, v) }
}

/// The installation; runs from RAM with interrupts off.
#[unsafe(link_section = ".spork_installer")]
#[inline(never)]
unsafe extern "C" fn run(p: *mut Params) -> ! {
    // SAFETY: the parameters `install` placed.
    let p = unsafe { &mut *p };
    // SAFETY: the boot ROM's functions, with XIP off from here on.
    unsafe {
        (p.connect)();
        (p.exit_xip)();
        (p.erase)(0, SECTOR as usize, SECTOR, 0x20);
    }
    let sectors = (p.len + SECTOR - 1) >> 12;
    let mut s = 1;
    let mut ok = true;
    while s < sectors {
        p.diag[1] = s;
        if !sector(p, s) {
            ok = false;
            break;
        }
        s += 1;
    }
    if ok {
        p.diag[1] = 0;
    }
    if !(ok && sector(p, 0)) {
        // The first sector stays erased: the boot ROM's USB drive comes up
        // at the next start (PLT-116).
        // SAFETY: as above.
        unsafe { (p.erase)(0, SECTOR as usize, SECTOR, 0x20) };
    }
    if HALT {
        loop {
            core::hint::spin_loop();
        }
    }
    // A watchdog reset restarts everything but the oscillators.
    set(PSM_WDSEL, WDSEL);
    set(WATCHDOG_CTRL, 1 << 31);
    loop {
        core::hint::spin_loop();
    }
}

/// Writes flash sector `s` from the card, read back and compared; up to 3
/// tries. Leaves the flash out of XIP.
#[unsafe(link_section = ".spork_installer")]
#[inline(never)]
fn sector(p: &mut Params, s: u32) -> bool {
    let mut tries = 0;
    while tries < 3 {
        tries += 1;
        if !read_sector(p, s) {
            continue;
        }
        let at = s << 12;
        // SAFETY: the boot ROM's functions on the main firmware region.
        unsafe {
            (p.erase)(at, SECTOR as usize, SECTOR, 0x20);
            (p.program)(at, p.buf as *const u8, SECTOR as usize);
            (p.flush)();
            (p.enter_xip)();
        }
        let mut same = true;
        let mut i = 0;
        while i < SECTOR {
            same &=
                reg((XIP_NOCACHE_NOALLOC + at + i) as usize) == reg(p.buf as usize + i as usize);
            i += 4;
        }
        // SAFETY: as above.
        unsafe {
            (p.connect)();
            (p.exit_xip)();
        }
        if p.led != 0 {
            set(p.led_xor as usize, p.led);
        }
        if same {
            return true;
        }
        p.diag[2] = FAIL_COMPARE;
    }
    false
}

/// Reads the image's bytes of flash sector `s` into the buffer, 0xFF past
/// the image's end.
#[unsafe(link_section = ".spork_installer")]
#[inline(never)]
fn read_sector(p: &mut Params, s: u32) -> bool {
    let mut b = 0;
    while b < 8 {
        let file_sector = (s << 3) + b;
        let words = p.buf as usize + (b as usize) * 512;
        let start = file_sector << 9;
        if start < p.len {
            let Some(lba) = lba_of(p, file_sector) else {
                p.diag[2] = FAIL_RANGE;
                return false;
            };
            if !read_block(p, lba, words) {
                return false;
            }
        }
        // Bytes past the image's end are 0xFF (PLT-114).
        let mut i = 0;
        while i < 512 {
            if start + i >= p.len {
                // SAFETY: a byte of the buffer.
                unsafe { write_volatile((words + i as usize) as *mut u8, 0xff) };
            }
            i += 1;
        }
        b += 1;
    }
    true
}

#[unsafe(link_section = ".spork_installer")]
#[inline(never)]
fn lba_of(p: &Params, file_sector: u32) -> Option<u32> {
    let mut i = 0;
    while i < p.ranges as usize {
        // SAFETY: `i` is below the count of ranges, at most MAX_RANGES.
        let r = unsafe { p.range.as_ptr().add(i).read() };
        if file_sector >= r.file && file_sector - r.file < r.sectors {
            return Some(r.lba + (file_sector - r.file));
        }
        i += 1;
    }
    None
}

/// Reads card block `lba` into the 128 words at `out` with CMD17 (READ
/// SINGLE BLOCK), checking the data CRC. The command's response and the
/// block's words are taken from both state machines' FIFOs in one loop,
/// as the block may start before the response is read.
#[unsafe(link_section = ".spork_installer")]
#[inline(never)]
fn read_block(p: &mut Params, lba: u32, out: usize) -> bool {
    let arg = if p.block_addressing != 0 {
        lba
    } else {
        lba << 9
    };
    // The frame's first five bytes, MSB first, and their CRC7: the
    // command byte in the low 8 bits of `hi`, the argument in `lo` (no
    // 64-bit shifts, which call a helper in flash).
    let (hi, lo) = (0x40u32 | 17, arg);
    let mut crc = 0u32;
    let mut bit = 40u32;
    while bit > 0 {
        bit -= 1;
        let b = if bit >= 32 {
            hi >> (bit - 32)
        } else {
            lo >> bit
        };
        let top = (crc >> 6) & 1;
        crc = (crc << 1) & 0x7f;
        if (b & 1) ^ top != 0 {
            crc ^= 0x09;
        }
    }
    // N_CC: 8 clocks after the last command; at 400 kHz and up a few
    // microseconds. Then up to 250 ms for the card to end a busy state.
    let t0 = reg(TIMERAWL);
    while reg(TIMERAWL).wrapping_sub(t0) < 30 {}
    while reg(SIO_GPIO_IN) & (1 << DAT0) == 0 && reg(TIMERAWL).wrapping_sub(t0) < 250_000 {}
    // Empty both receive FIFOs.
    while reg(PIO_FSTAT) & (1 << (8 + CMD_SM)) == 0 {
        reg(PIO_RXF0 + 4 * CMD_SM);
    }
    while reg(PIO_FSTAT) & (1 << (8 + RX_SM)) == 0 {
        reg(PIO_RXF0 + 4 * RX_SM);
    }
    // The receiver waits for the block's start bit: 1024 data nibbles
    // and 16 CRC nibbles (spork_pio::sd::block_nibbles(512) - 1).
    set(PIO_TXF0 + 4 * RX_SM, 1039);
    // The command machine sends both words without a pause: they go in
    // while it is stopped.
    let ctrl = reg(PIO_CTRL);
    set(PIO_CTRL, ctrl & !(1 << CMD_SM));
    set(
        PIO_TXF0 + 4 * CMD_SM,
        (47 << 24) | (46 << 16) | hi << 8 | lo >> 24,
    );
    set(PIO_TXF0 + 4 * CMD_SM, lo << 8 | (crc << 1 | 1));
    set(PIO_CTRL, ctrl | (1 << CMD_SM));
    let mut resp = 0u32;
    let mut first = 0u32;
    let mut words = 0usize;
    let (mut crc_hi, mut crc_lo) = (0u32, 0u32);
    let t0 = reg(TIMERAWL);
    // The loop only moves words: the CRC follows after the block.
    while resp < 2 || words < 130 {
        let fstat = reg(PIO_FSTAT);
        if words < 130 && fstat & (1 << (8 + RX_SM)) == 0 {
            let w = reg(PIO_RXF0 + 4 * RX_SM);
            if words < 128 {
                set(out + 4 * words, w);
            } else if words == 128 {
                crc_hi = w;
            } else {
                crc_lo = w;
            }
            words += 1;
            continue;
        }
        if resp < 2 && fstat & (1 << (8 + CMD_SM)) == 0 {
            let w = reg(PIO_RXF0 + 4 * CMD_SM);
            if resp == 0 {
                first = w;
            }
            resp += 1;
            continue;
        }
        // 100 ms for the command and the block.
        if reg(TIMERAWL).wrapping_sub(t0) > 100_000 {
            p.diag[2] = FAIL_TIMEOUT;
            p.diag[3] = first;
            p.diag[4] = resp;
            p.diag[5] = words as u32;
            recover(CMD_SM);
            recover(RX_SM);
            return false;
        }
    }
    // The 4-line CRC16 of the words as they came, then the words in
    // memory order (the stream is big-endian).
    let mut sum: u64 = 0;
    let mut i = 0;
    while i < 128 {
        let w = reg(out + 4 * i);
        let t = u64::from((sum >> 32) as u32 ^ w);
        let u = t >> 16;
        sum = (sum << 32) ^ ((t & 0xffff) << 48) ^ (t << 20) ^ t ^ (u << 48) ^ (u << 20) ^ u;
        set(out + 4 * i, w.swap_bytes());
        i += 1;
    }
    p.diag[3] = first;
    p.diag[4] = resp;
    p.diag[5] = words as u32;
    p.diag[6] = crc_hi;
    p.diag[7] = crc_lo;
    if (first >> 25) & 0x3f != 17 {
        p.diag[2] = FAIL_RESPONSE;
        return false;
    }
    if sum != (u64::from(crc_hi) << 32 | u64::from(crc_lo)) {
        p.diag[2] = FAIL_CRC;
        return false;
    }
    true
}

/// Restarts state machine `sm` at the start of its loop (its wrap
/// bottom) with empty FIFOs and its pins released, after a command or a
/// block that did not come.
#[unsafe(link_section = ".spork_installer")]
#[inline(never)]
fn recover(sm: usize) {
    let base = PIO1 + 0x0c8 + 0x18 * sm;
    let (execctrl, shiftctrl, instr) = (base + 0x4, base + 0x8, base + 0x10);
    let ctrl = reg(PIO_CTRL);
    set(PIO_CTRL, ctrl & !(1 << sm));
    set(PIO_CTRL, (ctrl & !(1 << sm)) | 1 << (4 + sm));
    // Toggling FJOIN_RX twice empties both FIFOs.
    let sc = reg(shiftctrl);
    set(shiftctrl, sc ^ 1 << 31);
    set(shiftctrl, sc);
    // jmp <wrap bottom>; set pindirs, 0
    set(instr, (reg(execctrl) >> 7) & 0x1f);
    set(instr, 0xe080);
    set(PIO_CTRL, ctrl | 1 << sm);
}
