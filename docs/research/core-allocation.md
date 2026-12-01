# Core allocation: SCSI on one core, network and web server on the other

Question: does SCSI operation need both cores, or can one core run a web
server on WiFi boards (Pico W, Pico 2 W, Ultra with the RM2 expansion)?

Answer: SCSI fits on one core when the bus and SD data paths run in PIO and
DMA. Core 1 can run the network stack (CYW43, TCP/IP, web server, DaynaPORT
bridge), as long as three things hold: the SD card has a single owner on the
SCSI core, time-critical code on core 0 runs from RAM, and core 1 can take
short high-priority offload jobs (parity checking, SD CRC) ahead of web work.
The estimates below must be confirmed with the measurement milestone at the
end of this note.

## Work on the data path

| Work | Where it runs | CPU cost |
|---|---|---|
| REQ/ACK handshake, phase timing | PIO | none |
| Moving data bus words to/from RAM | DMA | none |
| Parity generation for data sent to the host (byte → 9-bit bus word) | CPU table lookup, or DMA if a table-lookup chain proves fast enough | a few cycles per byte |
| Parity checking for data from the host | CPU, deferrable to the end of the transfer | a few cycles per byte |
| SDIO clock/command/data | PIO + DMA | none |
| SDIO data CRC (four interleaved CRC16, one per data line) | CPU | about 1–2 cycles per byte with a word-parallel implementation |
| Command decoding, image lookup, sense handling | CPU | per command, small |
| Bus phase events (selection, ATN, RST) | PIO IRQ + CPU | latency-bound, not throughput-bound |

Rough peak load at full transfer rate, one core:

| Board | Clock | Peak rate | Estimated core load during transfer |
|---|---|---|---|
| v2, RP2040 (Pico / Pico W) | 133–200 MHz | ~5–8 MB/s async/fast narrow | 30–60 % |
| v2, RP2350 (Pico 2 / Pico 2 W) | 150+ MHz | ~10 MB/s fast narrow | 25–45 % |
| Ultra narrow (RP2350B) | 150+ MHz | 10 MB/s fast narrow | 25–45 % |
| Ultra Wide (RP2350B) | 150+ MHz | 20 MB/s fast wide | 50–90 % |

Ultra Wide is the case where the existing firmware moves parity work to
core 1. In this design it becomes a high-priority offload job on core 1 that
preempts network tasks.

## Core 1: network and web server

- **WiFi chip**: the CYW43439 (Pico W, Pico 2 W, RM2) talks gSPI through one
  PIO state machine and DMA. Driver and TCP/IP stack (embassy-net / smoltcp
  with the `cyw43` crate) run in an async executor on core 1.
- **DaynaPORT emulation** shares that interface: the SCSI core exchanges
  Ethernet frames with core 1 through a lock-free queue in SRAM.
- **Web server**: HTTP on core 1, serving status, configuration, image
  management, log and trace download, and firmware upload.
- **Executors on core 1**: an interrupt-priority executor for SCSI offload
  jobs (parity check, SD CRC, trace compression) and a thread-mode executor
  for network and HTTP. Offload jobs always preempt web work.

## Constraints

1. **SD card ownership.** The SD card belongs to the SCSI core. Web requests
   that read or write files go through a request queue served between SCSI
   commands and in idle time. A web upload slows down when the host is busy
   and does not delay SCSI commands.
2. **Flash.** Writing flash (settings, firmware staging, ROM drive) stalls
   both cores' XIP. Core 0's SCSI and SD code, its interrupt handlers and
   PIO-related data live in RAM; flash writes happen only while the SCSI bus is
   idle.
3. **PIO and DMA budget.** RP2040 has 8 state machines and 12 DMA channels;
   RP2350 has 12 and 16. SCSI target, SCSI initiator, SDIO, tracer, audio and
   CYW43 each claim fixed resources; the allocation is a per-board table in
   the firmware, checked at build time.
4. **RAM on RP2040 (264 KB).** SCSI/SD buffers, the TCP/IP stack and the
   CYW43 driver have to share it. A reduced web server (small TCP windows,
   streamed responses) fits; the full feature set targets RP2350 (520 KB).
5. **Interrupt routing.** SCSI PIO and DMA interrupts go to core 0 only;
   CYW43 and network interrupts to core 1. Shared peripherals other than the
   SD queue and the frame queue stay out of the design.
6. **Trace and web together.** Live trace streaming over WiFi is limited by
   WiFi throughput (a few MB/s at best); long captures go to PSRAM or SD and
   are downloaded afterwards.

## Measurement milestone

Before relying on these numbers, the first firmware milestone measures, per
board, core 0 utilization during sustained READ and WRITE at the board's
maximum negotiated speed, with and without parity, with core 1 idle and with
core 1 serving a continuous HTTP download from the SD card. RP2350 uses the
Cortex-M33 cycle counter; RP2040 (Cortex-M0+, no cycle counter) uses the
timer and an idle-loop counter. The acceptance criterion is that SCSI
throughput with web load stays within 5 % of the idle-core-1 figure.
