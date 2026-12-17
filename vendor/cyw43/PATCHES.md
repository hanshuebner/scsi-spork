# cyw43 0.7.0 with changes for scsi-spork

The CYW43439 driver of the Embassy project (crates.io `cyw43` 0.7.0,
MIT OR Apache-2.0), with these changes so that a fault of the WiFi chip
leaves the rest of the firmware running (WEB-39):

- Start-up reports failure instead of panicking: `new` and
  `Control::init` return `Result`; the bus test, the wait for the bus to
  answer, the core start and the clock waits are bounded and fail with
  `Err`.
- An IOCTL the chip answers with an error ends with an empty response
  and is counted in `IOCTL_ERRORS`; the reads that checked the response
  length return a neutral value.
- `Control::set_address` sets the MAC address of the WiFi interface
  (NET-8).
- Scan results carry a byte summing up their information elements,
  computed by a function the firmware sets with `set_ie_summary`
  (`Scanner::next_with_summary`), so the firmware can tell WPA, WPA2 and
  WPA3 networks apart.
- `SCAN_STATUS` holds the status the last scan ended with, so the
  firmware can log why a scan found nothing; `SCAN_UNPARSED` counts the
  scan results whose record did not parse.
- `BssInfo` has the two bytes of padding between `ie_offset` and
  `ie_length` that the chip's scan record carries, so `ie_length` and
  the information elements of a scan result are read from their place.
- A frame the chip has received waits in the chip while the receive
  queue to the network stack is full (`Runner::rx_room`), so a TCP
  window's worth of frames arriving back to back is received without
  loss (WEB-170). The runner sends a queued frame first, since the stack
  takes a received frame only with a free transmit slot; without
  transmit credit it reads the frame regardless, as the credit comes
  with received frames. `RX_HELD` counts the waits, `RX_DROPPED` the
  frames dropped.
- The queue of frames to send holds three frames instead of four, which
  leaves the region of the RP2040 room for larger TCP receive windows
  (WEB-170).
- The WiFi firmware comes in pieces through the trait `Firmware` (`new`
  takes `&mut dyn Firmware`; `Whole` passes one held whole), so the
  firmware keeps it packed in flash and unpacks a block at a time
  (PLT-120).
