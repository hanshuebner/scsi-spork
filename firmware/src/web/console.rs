//! The USB serial console (CDC ACM): the text log and the network events
//! while a terminal holds DTR; `i` prints the network status and URLs
//! (WEB-43).
//!
//! Lines wait in a pipe for the console task. While no terminal is
//! attached, the text log is not copied, and network events wait until
//! the pipe is full; later ones are dropped, so the first events after
//! power-up are kept.

use core::fmt::Write as _;
use core::sync::atomic::{AtomicBool, Ordering};

use embassy_futures::select::{Either, select};
use embassy_rp::peripherals::USB;
use embassy_rp::usb::Driver;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::pipe::Pipe;
use embassy_time::Timer;
use embassy_usb::class::cdc_acm::CdcAcmClass;
use embassy_usb::driver::EndpointError;
use heapless::String;

use super::Identity;
use super::net::{DHCP_LEASED, HTTP_REQUESTS, MDNS_ANSWERS, USB_CONFIGURED_MS, now_ms};

static PIPE: Pipe<CriticalSectionRawMutex, 768> = Pipe::new();
/// A terminal is attached: the text log is copied to the console.
static ATTACHED: AtomicBool = AtomicBool::new(false);

/// Writes one network event line to the console and to defmt.
pub fn log_line(args: core::fmt::Arguments) {
    let mut line = String::<160>::new();
    let ms = now_ms();
    let _ = write!(line, "[{:>6}.{:03}] ", ms / 1000, ms % 1000);
    let _ = line.write_fmt(args);
    defmt::info!("{=str}", line.as_str());
    let _ = line.push_str("\r\n");
    if PIPE.free_capacity() >= line.len() {
        let _ = PIPE.try_write(line.as_bytes());
    }
}

/// A line of the text log (core 0), copied while a terminal is attached.
#[inline(always)]
pub fn mirror(line: &[u8]) {
    if ATTACHED.load(Ordering::Relaxed) && PIPE.free_capacity() >= line.len() {
        let _ = PIPE.try_write(line);
    }
}

#[macro_export]
macro_rules! say {
    ($($arg:tt)*) => {
        $crate::web::console_line(format_args!($($arg)*))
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

fn status_text(id: &Identity) -> String<600> {
    let mut s = String::new();
    let leased = DHCP_LEASED.load(Ordering::Relaxed);
    let configured = USB_CONFIGURED_MS.load(Ordering::Relaxed);
    let _ = write!(
        s,
        "\r\n-- network --\r\n\
         names        {}.local  {}.local\r\n\
         device       {}/24  {}\r\n\
         host (DHCP)  {} offered, last lease {}\r\n\
         USB          {}\r\n\
         HTTP         {} requests, mDNS {} answers\r\n\
         URLs         http://{}/  http://{}.local/  http://{}.local/\r\n\r\n",
        id.hostname,
        id.unique_name.as_str(),
        id.device_ip,
        id.device_ip6,
        id.host_ip,
        core::net::Ipv4Addr::from(leased),
        if configured == 0 {
            "not configured"
        } else {
            "configured"
        },
        HTTP_REQUESTS.load(Ordering::Relaxed),
        MDNS_ANSWERS.load(Ordering::Relaxed),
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
        ATTACHED.store(true, Ordering::Relaxed);
        let _ = write_all(&mut acm, status_text(id).as_bytes()).await;
        let _ = write_all(&mut acm, b"keys: i = network status\r\n").await;

        let mut out = [0u8; 64];
        let mut inp = [0u8; 64];
        loop {
            if !acm.dtr() {
                break;
            }
            let r = match select(
                PIPE.read(&mut out),
                select(acm.read_packet(&mut inp), Timer::after_millis(200)),
            )
            .await
            {
                Either::First(n) => write_all(&mut acm, &out[..n]).await,
                Either::Second(Either::First(Ok(n))) => {
                    if inp[..n].iter().any(|&c| c == b'i' || c == b'I') {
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
        ATTACHED.store(false, Ordering::Relaxed);
    }
}
