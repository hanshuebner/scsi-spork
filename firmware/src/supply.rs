//! Supply voltage monitoring (PLT-077): the ADC reads the temperature
//! sensor, a 0.7 V reference, between commands; `spork_log::supply`
//! decides what goes to the log.

use embassy_rp::Peri;
use embassy_rp::adc::{self, Adc};
use embassy_rp::peripherals::{ADC, ADC_TEMP_SENSOR};
use embassy_time::{Duration, Instant};
use spork_log::supply::{Event, Monitor, millivolts};

use crate::textlog::{log_info, log_warn};

/// How often the bus loop reads the supply.
const EVERY: Duration = Duration::from_millis(10);

pub struct Supply {
    adc: Adc<'static, adc::Blocking>,
    sensor: adc::Channel<'static>,
    monitor: Monitor,
    next: Instant,
}

impl Supply {
    /// Starts the monitoring and logs the first reading.
    pub fn new(adc: Peri<'static, ADC>, sensor: Peri<'static, ADC_TEMP_SENSOR>) -> Self {
        let mut s = Self {
            adc: Adc::new_blocking(adc, adc::Config::default()),
            sensor: adc::Channel::new_temp_sensor(sensor),
            monitor: Monitor::new(),
            next: Instant::now(),
        };
        s.poll();
        s
    }

    /// Reads the supply when due and logs what the reading calls for.
    #[inline(always)]
    pub fn poll(&mut self) {
        let now = Instant::now();
        if now >= self.next {
            self.read(now);
        }
    }

    /// The reading, out of line: it runs from the flash on the RP2350
    /// (`memory/rp2350.x`), off the SCSI path's RAM.
    #[inline(never)]
    fn read(&mut self, now: Instant) {
        self.next = now + EVERY;
        let Some(mv) = self
            .adc
            .blocking_read(&mut self.sensor)
            .ok()
            .and_then(millivolts)
        else {
            return;
        };
        match self.monitor.sample(mv, now.as_millis()) {
            Some(Event::First(mv)) => {
                log_info!("Pico Voltage: {}.{:02}V.", mv / 1000, mv % 1000 / 10)
            }
            Some(Event::Drop(mv)) => log_warn!(
                "Detected supply voltage drop to {}mV. Verify power supply is adequate.",
                mv
            ),
            None => {}
        }
    }
}
