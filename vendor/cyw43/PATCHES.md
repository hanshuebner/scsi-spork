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
  firmware can log why a scan found nothing.
- `BssInfo` has the two bytes of padding between `ie_offset` and
  `ie_length` that the chip's scan record carries, so `ie_length` and
  the information elements of a scan result are read from their place.
