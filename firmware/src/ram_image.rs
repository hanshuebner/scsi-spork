//! A disk image in RAM, for the disk personality until images come from
//! the SD card.

use embassy_time::Timer;
use spork_disk::{Delay, ImageStore, StoreError};

/// Image data held in a static buffer.
pub struct RamImage {
    data: &'static mut [u8],
}

impl RamImage {
    pub fn new(data: &'static mut [u8]) -> Self {
        Self { data }
    }

    fn range(&self, offset: u64, len: usize) -> Result<core::ops::Range<usize>, StoreError> {
        let start = usize::try_from(offset).map_err(|_| StoreError::Seek)?;
        let end = start.checked_add(len).ok_or(StoreError::Seek)?;
        if end > self.data.len() {
            return Err(StoreError::Seek);
        }
        Ok(start..end)
    }
}

impl ImageStore for RamImage {
    fn size(&self) -> u64 {
        self.data.len() as u64
    }

    fn read_only(&self) -> bool {
        false
    }

    async fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), StoreError> {
        let r = self.range(offset, buf.len())?;
        buf.copy_from_slice(&self.data[r]);
        Ok(())
    }

    async fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), StoreError> {
        let r = self.range(offset, data.len())?;
        self.data[r].copy_from_slice(data);
        Ok(())
    }
}

/// Delays on the Embassy timer (DSK-61, DSK-72).
pub struct TimerDelay;

impl Delay for TimerDelay {
    async fn delay_us(&mut self, us: u32) {
        Timer::after_micros(u64::from(us)).await;
    }
}
