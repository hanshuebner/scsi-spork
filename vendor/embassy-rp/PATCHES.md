# embassy-rp 0.10.0 with changes for scsi-spork

The RP2040/RP2350 HAL of the Embassy project (crates.io `embassy-rp`
0.10.0, MIT OR Apache-2.0), with these changes:

- The USB control pipe's waits (`data_in`, `data_out`, `accept`) end
  when the controller reports a bus reset, and the endpoint 0 buffers go
  back to the device. A host that abandoned a control transfer (a cable
  pulled while a transfer ran, a host controller dropping the status
  stage, as labrick's Etron EJ168 does) found the device still waiting
  in it: embassy-usb handles bus events only between control transfers,
  so the reset went unseen, the device kept its old address and a host
  could not enumerate it again ("device not accepting address", error
  -62 or -71) until the board restarted (PLT-101). `data_in` and
  `data_out` return `EndpointError::Disabled`, `accept` returns; the next
  `Bus::poll` handles the reset (address 0, endpoints disabled).
- A new SETUP ends those waits too (USB 2.0 8.5.3: a SETUP always starts
  a new control transfer): a host that gave up on a transfer (its 5 s
  control timeout) sends the next request's SETUP, which a pipe still
  waiting for the old transfer's data or status stage never read, so
  every further request timed out until the host reset the device (the
  rig's RP2040 console, CI runs 623 to 641). The waits enable the SETUP
  interrupt and return as for a bus reset; `setup` then reads the new
  request.
- `lib.rs` allows the warnings `deprecated` (cortex-m-rt's `pre_init`)
  and `unstable_name_collisions` (`BITS` in the float module), which the
  toolchain in use reports for the crate as a path dependency.
- `clocks::reclock_sys` moves the system clock to another system PLL
  setting after `init`, with the core voltage raised before and lowered
  after, for the speed grades of the board configuration (CFG-140,
  PLT-043): the board configuration is read from the flash after `init`.
