//! Event log on the USB serial console.
//!
//! `say!` formats a timestamped line into a pipe; the console task copies
//! the pipe to the CDC ACM port while a terminal holds DTR. Lines written
//! with no terminal attached wait in the pipe; when it is full, new lines
//! are dropped, so the first events after power-up are kept.

use core::fmt::Write as _;
use core::sync::atomic::Ordering;

use embassy_futures::select::{Either, select};
use embassy_rp::peripherals::USB;
use embassy_rp::usb::Driver;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::pipe::Pipe;
use embassy_time::Timer;
use embassy_usb::class::cdc_acm::CdcAcmClass;
use embassy_usb::driver::EndpointError;
use heapless::String;

use crate::{DHCP_LEASED, HTTP_REQUESTS, Identity, MDNS_ANSWERS, now_ms, since_configured_ms};

pub static LOG: Pipe<CriticalSectionRawMutex, 4096> = Pipe::new();

/// Writes one line to the console log and to defmt.
pub fn log_line(args: core::fmt::Arguments) {
    let mut line = String::<200>::new();
    let ms = now_ms();
    let _ = write!(line, "[{:>6}.{:03}] ", ms / 1000, ms % 1000);
    let _ = line.write_fmt(args);
    defmt::info!("{=str}", line.as_str());
    let _ = line.push_str("\r\n");
    if LOG.free_capacity() >= line.len() {
        let _ = LOG.try_write(line.as_bytes());
    }
}

#[macro_export]
macro_rules! say {
    ($($arg:tt)*) => {
        $crate::console::log_line(format_args!($($arg)*))
    };
}

type Acm = CdcAcmClass<'static, Driver<'static, USB>>;

async fn write_all(acm: &mut Acm, mut data: &[u8]) -> Result<(), EndpointError> {
    let max = acm.max_packet_size() as usize;
    while !data.is_empty() {
        let n = data.len().min(max);
        acm.write_packet(&data[..n]).await?;
        if n == max && data.len() == max {
            acm.write_packet(&[]).await?;
        }
        data = &data[n..];
    }
    Ok(())
}

fn status_text(id: &Identity) -> String<700> {
    let mut s = String::new();
    let leased = DHCP_LEASED.load(Ordering::Relaxed);
    let _ = write!(
        s,
        "\r\n-- status --\r\n\
         chip id      {}\r\n\
         names        {}.local  {}.local\r\n\
         device       {}/24\r\n\
         host (DHCP)  {} offered, last lease {}\r\n\
         uptime       {} ms, USB configured {} ms ago\r\n\
         HTTP         {} requests\r\n\
         mDNS         {} answers\r\n\
         launch drive {} sectors read\r\n\
         URLs         http://{}/  http://{}.local/  http://{}.local/\r\n\r\n",
        id.serial.as_str(),
        id.hostname,
        id.unique_name.as_str(),
        id.device_ip,
        id.host_ip,
        core::net::Ipv4Addr::from(leased),
        now_ms(),
        since_configured_ms().unwrap_or(0),
        HTTP_REQUESTS.load(Ordering::Relaxed),
        MDNS_ANSWERS.load(Ordering::Relaxed),
        crate::launch::SECTORS_READ.load(Ordering::Relaxed),
        id.device_ip,
        id.hostname,
        id.unique_name.as_str(),
    );
    s
}

#[embassy_executor::task]
pub async fn console_task(mut acm: Acm, id: &'static Identity) -> ! {
    loop {
        acm.wait_connection().await;
        while !acm.dtr() {
            Timer::after_millis(50).await;
        }
        let _ = write_all(&mut acm, status_text(id).as_bytes()).await;
        let _ = write_all(&mut acm, b"keys: i = status, b = reboot into BOOTSEL\r\n").await;

        let mut out = [0u8; 64];
        let mut inp = [0u8; 64];
        loop {
            if !acm.dtr() {
                break;
            }
            let r = match select(
                LOG.read(&mut out),
                select(acm.read_packet(&mut inp), Timer::after_millis(200)),
            )
            .await
            {
                Either::First(n) => write_all(&mut acm, &out[..n]).await,
                Either::Second(Either::First(Ok(n))) => {
                    if inp[..n].iter().any(|&c| c == b'b' || c == b'B') {
                        let _ = write_all(&mut acm, b"rebooting into BOOTSEL\r\n").await;
                        Timer::after_millis(50).await;
                        // Boot ROM reboot, type BOOTSEL, both USB boot interfaces on.
                        embassy_rp::rom_data::reboot(0x0002, 10, 0, 0);
                        Ok(())
                    } else if inp[..n].iter().any(|&c| c == b'i' || c == b'I') {
                        write_all(&mut acm, status_text(id).as_bytes()).await
                    } else {
                        Ok(())
                    }
                }
                Either::Second(Either::First(Err(e))) => Err(e),
                Either::Second(Either::Second(())) => Ok(()),
            };
            if r.is_err() {
                break;
            }
        }
    }
}
