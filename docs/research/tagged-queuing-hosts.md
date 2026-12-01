# Tagged command queuing in retro hosts

Which initiators in the retro context issue SCSI-2 queue tags, under what
conditions, how they react when the target rejects a tag, and whether an
SD-card-backed emulator gains anything from implementing tagged command
queuing (TCQ). This document is research input; nothing here is a
requirement.

Sources are the SCSI-2 standard (`manuals/pdf/ansi/X3/X3.131-1994_SCSI-2.pdf`),
open-source initiator drivers (Linux v6.6, FreeBSD 11.4, NetBSD and OpenBSD
current, illumos-gate, Apple IOSCSIArchitectureModelFamily and
IOSCSIParallelFamily, Microsoft Windows-driver-samples) and vendor
documentation. Each claim names its source; statements marked **(guess)**
have no source behind them.

## 1. What the standard requires

- Tagged queuing is optional (SCSI-2 7.8). A target that does not implement
  it answers SIMPLE (20h), HEAD OF QUEUE (21h) and ORDERED (22h) QUEUE TAG
  with MESSAGE REJECT and executes the command as untagged (6.6.17).
- A target that implements it must implement all three tag messages (6.6.17),
  ABORT TAG and CLEAR QUEUE (table 10 note 1, 6.6.2, 6.6.4) and QUEUE
  FULL status (7.3.9).
- Tags need disconnect: "If the disconnect privilege is not granted in the
  IDENTIFY message for a tagged I/O process, the target shall return BUSY
  status" (7.8.2). A target reconnecting for a tagged process sends IDENTIFY
  plus SIMPLE QUEUE TAG in MESSAGE IN (6.6.17).
- Advertisement: INQUIRY byte 7 bit 1 (CmdQue) says the logical unit supports
  TCQ (8.2.5.1). Control mode page 0Ah byte 3 bit 0 (DQue) disables it when
  set (8.3.3.1).

## 2. What scsi-spork advertises today

| Item | Value | Source |
|---|---|---|
| INQUIRY byte 7 | `18h` (Sync, Linked) OR WBus16; CmdQue = 0 | TGT-97, TGT-47 |
| INQUIRY byte 2 / 3 | ANSI version 2, response data format 2 (SCSI-2 mode) | TGT-97 |
| Mode page 0Ah | `0A 06 00 01 …`: DQue = 1; changeable mask all zero | TGT-136, TGT-135 |
| Queue tag messages | MESSAGE REJECT, command runs untagged | TGT-55 |
| AS/400 quirk | Tags accepted silently and discarded | TGT-55 |
| AS/400 default INQUIRY | byte 7 = `3Ah`: CmdQue = 1 (with WBus16, Sync, Linked) | target-core Appendix A |
| Disconnect | Never; DiscPriv recorded and ignored | TGT-7, TGT-53 |
| Custom INQUIRY | Any bytes, including byte 7 | TGT-158 |

CmdQue = 0 is the lever: every host driver examined below gates tagging on
it. The two places where a host can still see CmdQue = 1 are the AS/400
default INQUIRY (covered by the quirk) and user-supplied custom INQUIRY data
copied from a real drive (not covered; see section 5).

## 3. Host survey

"Gate" is the condition under which the host sends tags. "Reject" is what it
does when the target answers a tag with MESSAGE REJECT.

### 3.1 PC host adapters and their drivers

| Adapter / driver | Tags? | Gate | Reject | Source |
|---|---|---|---|---|
| Linux SCSI mid-layer (all LLDs) | yes | ANSI version ≥ 2 and CmdQue, no `BLIST_NOTQ` | per LLD | `scsi_scan.c` `scsi_add_lun()`: `if ((sdev->scsi_level >= SCSI_2) && (inq_result[7] & 2) && !(*bflags & BLIST_NOTQ)) sdev->tagged_supported = 1` |
| AHA-2940 family, Linux `aic7xxx` | yes | `tagged_supported` | clean fallback: "refuses tagged commands. Performing non-tagged I/O", requeues outstanding commands untagged | `aic7xxx_osm.c` `ahc_linux_device_queue_depth()`; `aic7xxx_core.c` `ahc_handle_msg_reject()` |
| AHA-2940 family, FreeBSD `ahc` | yes | CAM rules below | same shared core as Linux | `aic7xxx_core.c` (shared BSD/Linux) |
| AHA-154x, Linux `aha1542` / FreeBSD `aha` / NetBSD `aha` | no | — | — | no tag code; FreeBSD `aha.c` advertises `PI_SDTR_ABLE` only |
| AHA-1740 (enhanced mode), FreeBSD `ahb` | yes | CAM rules | clean fallback on host status `HS_TAG_MSG_REJECTED`: "refuses tagged commands. Performing non-tagged I/O", clears `tags_permitted` bit | `ahb.c` `ahbprocesserror()`, `PI_TAG_ABLE` in `ahbaction()` |
| AHA-1740, Linux `aha1740` | no | — | — | no tag code |
| BusLogic MultiMaster, Linux | yes | firmware ≥ 4.22 (C), ≥ 3.35 (S), all W/5.x; CmdQue from INQUIRY; disconnect permitted; after `BLOGIC_MAX_TAG_DEPTH` untagged commands | handled in adapter firmware (not visible in driver) | `BusLogic.c` `blogic_rdconfig()`, `blogic_qcmd_lck()`, INQUIRY snoop in `blogic_process_ccbs()` |
| BusLogic, FreeBSD `bt` | yes | same firmware rule, CAM rules | firmware | `bt.c` `bt_fetch_adapter_info()` |
| NCR/Symbios 53c8xx, Linux `sym53c8xx_2` | yes | `tagged_supported` and `max_tag` setting | logs "M_REJECT received" and continues; does not disable tags | `sym_glue.c` `sym53c8xx_slave_configure()`; `sym_hipd.c` `sym_int_sir()` |
| Windows NT / 2000 class drivers (any miniport) | yes | device descriptor `CommandQueueing` (from INQUIRY) and adapter `CommandQueueing` | miniport-specific | `classpnp`/`disk` `pnp.c` `DiskInitFdo()` sets `SRB_FLAGS_QUEUE_ACTION_ENABLE`; `HackDisableTaggedQueuing` registry hack in `disk.c` |
| DOS ASPI managers, Windows 9x | **(guess)** no tags under DOS (INT 13h is one request at a time); Win9x miniports unknown | — | — | none found |
| NetWare `.DSK`/`.HAM` drivers | **(guess)** yes for aic7xxx-class adapters, gated by INQUIRY | — | unknown | none found |

### 3.2 Unix and BSD on workstations

| Host / driver | Tags? | Gate | Reject | Source |
|---|---|---|---|---|
| FreeBSD CAM (all SIMs) | yes | CmdQue and SIM `PI_TAG_ABLE`; "Can't tag queue without disconnection"; enabled after `CAM_TAG_DELAY_COUNT` commands | per SIM | `scsi_xpt.c` `scsi_set_transfer_settings()`, `scsi_toggle_tags()` |
| NetBSD scsipi (all HBAs) | yes | ANSI version ≥ 2, CmdQue, no `PQUIRK_NOTAG` | per HBA | `scsiconf.c` `scsi_probe_device()` |
| NetBSD `ncr53c9x` (Sun esp, Amiga Fastlane, CyberSCSI, Blizzard, many others) | yes | `PERIPH_CAP_TQING` | clean fallback: "tagged queuing rejected", clears `T_TAG`, command continues untagged | `ncr53c9x.c` `ncr53c9x_msgin()` |
| NetBSD `wd33c93` (SGI Indigo/Indy `wdsc`) | yes | `PERIPH_CAP_TQING` | clean fallback, clears `T_TAG` | `ic/wd33c93.c` `wd33c93_msgin_phase()` |
| NetBSD/amiga `sbic` (A3000, A2091, GVP) and `siop` (A4091, A4000T) | no | — | — | no tag code in `arch/amiga/dev/sbic.c`, `siop.c` |
| NetBSD `ncr5380sbc` (Mac, Sun-3, Atari) | no | — | — | "We don't support Sync, Wide, or Tagged Queueing" |
| OpenBSD scsi (all HBAs) | yes | ANSI 0/1: `SDEV_NOTAGS`; ANSI 2+: `SDEV_NOTAGS` unless CmdQue | per HBA | `scsiconf.c` `scsi_probe_link()` |
| Linux `esp_scsi` (Sun esp, Mac `mac_esp`, Jazz, others) | yes | `tagged_supported` | "Unexpected MESSAGE REJECT", schedules a **bus reset** | `esp_scsi.c` `esp_slave_configure()`, `esp_msgin_reject()` |
| Linux `53c700` (HP PA-RISC `lasi700`, Amiga A4000T/A4091 `a4000t`/`zorro7xx`) | yes | `tagged_supported` | clean fallback on first tag: "Rejected first tag queue attempt, turning off tag queueing" | `53c700.c` `process_message()`, case `A_REJECT_MSG` |
| Linux `NCR5380` (Atari TT/Falcon, Mac, others) | no | — | — | rejects tags as a target-side message only |
| Linux `wd33c93` (SGI `sgiwd93`, Amiga A3000/A2091/GVP) | no | — | — | no tag code |
| Solaris / illumos `sd` | yes | response data format 2 and CmdQue (or BQue on ANSI 4/5), auto request sense, HBA accepts `tagged-qing` | `CMD_TAG_REJECT` → `sd_pkt_reason_cmd_tag_reject()` turns tags off, throttle 1 (or 3 with HBA untagged queuing), retries | `sd.c` `sd_unit_attach()` |
| Solaris `esp` / `fas` (sun4c, sun4m, sun4u) | yes | `scsi-options` `SCSI_OPTIONS_TAG` and `SCSI_OPTIONS_DR`; TQ disabled when disconnects are | `fas` reports `CMD_TAG_REJECT` to `sd` | esp(7D); illumos `fas.c` `fas_attach()`, `fas_onebyte_msg()` |
| SunOS 4.1.x `sd`/`esp` | **(guess)** no | — | — | none found |
| SGI IRIX `dksc` (`wd93`, `ql`) | yes, off by default; enabled per disk with `fx` | administrator | unknown | HP SureStore Disk Array 12h IRIX configuration guide (enabling command tag queuing with `fx`) |
| HP-UX 10/11 | yes | device support; depth `scsi_max_qdepth` (default 8), `scsictl -m queue_depth` | unknown | scsi_max_qdepth(5); scsictl(1M) |
| AIX (RS/6000) | yes, by ODM device type | `q_type`/`queue_depth` ODM attributes; "Other SCSI Disk Drive" (`osdisk`) defaults to `q_type=none`, `queue_depth=1` | unknown | AIX Performance Tuning Guide, "Setting SCSI-Adapter and Disk-Device Queue Limits"; AIX "SCSI Command Tag Queuing" (kernel extensions) |
| NeXTSTEP / OPENSTEP | **(guess)** no on 68k (53C90) | — | — | none found |

### 3.3 Apple

| Host / driver | Tags? | Gate | Reject | Source |
|---|---|---|---|---|
| Classic Mac OS, SCSI Manager 4.3 | defined in the API, not used by Apple's documented interface | SIM capability `scsiBusTagQ`; the parameter block field `scsiTagAction` is "Reserved" | — | Inside Macintosh: Devices, ch. 4 "SCSI Manager 4.3" |
| Classic Mac OS, third-party SIMs (ATTO, Adaptec PowerDomain) | **(guess)** possible | — | unknown | none found |
| Mac OS X | yes | INQUIRY CmdQue (`SetCMDQUE (inquiryBuffer->flags2 & kINQUIRY_Byte7_CMDQUE_Mask)`) | HBA-specific | `IOSCSIBlockCommandsDevice.cpp` `DetermineDeviceCharacteristics()`, `IssueRead()`/`IssueWrite()` |

### 3.4 Amiga, Atari, Japanese computers

| Host | Tags? | Source |
|---|---|---|
| AmigaOS `scsi.device` (A3000 WD33C93A, A4000T/A4091 53C710), GVP, A2091, Fastlane, CyberSCSI | **(guess)** no; no documentation of tag support found | none found |
| Atari TOS hard disk drivers (TT 5380, Falcon) | **(guess)** no; the 5380 has no tag support in any driver examined | NetBSD and Linux 5380 drivers above |
| NEC PC-98 (PC-9801-55/92 BIOS), Sharp X68000 (MB89352 SPC, IOCS) | **(guess)** no; single-request BIOS interfaces | none found |

### 3.5 DEC and IBM

| Host | Tags? | Gate / behavior | Source |
|---|---|---|---|
| OpenVMS Alpha (V6.2 and later), DKDRIVER with KZPxx/KZPSA/QLogic ports | yes | "OpenVMS Alpha SCSI device drivers support the tagged command queuing architecture of the SCSI-2 standard"; ports without TCQ send untagged | DECUS VLT97 paper `everhart/quotas.txt`; OpenVMS I/O User's Reference Manual appendix B |
| VAX/VMS (KZQSA, SII, NCR 53C94 ports) | **(guess)** no | — | none found |
| Digital UNIX / Tru64 CAM | **(guess)** yes, gated by CmdQue | — | none found |
| IBM AS/400 9406-class IOAs | yes, every command | tag on every command; the captured IBM drive INQUIRY advertises CmdQue | TGT-55 rationale; target-core Appendix A byte 7 = `3Ah` |

## 4. Findings

1. **Every host examined gates tags on INQUIRY CmdQue.** Linux, FreeBSD,
   NetBSD, OpenBSD, illumos/Solaris, Mac OS X, Windows NT and the BusLogic
   firmware all read the bit; AIX and IRIX add an administrator setting on
   top that defaults to off for non-vendor disks. With CmdQue = 0 no examined
   host sends a tag. AS/400 is the exception (TGT-55).
2. **No host refuses a device, times out, or loses function without TCQ.**
   The drivers fall back to one untagged command per logical unit, which is
   the SCSI-1 behavior every SCSI-2 host supports. The device-support survey
   (section 1.1) lists TCQ as "required to look like a SCSI-2 disk" for
   Solaris, HP-UX, AIX, Linux and Windows NT; the driver sources show those
   hosts enable queuing only when CmdQue is set and work without it.
3. **Reject handling varies, and some of it is destructive.** aic7xxx, ahb,
   NetBSD ncr53c9x/wd33c93, Linux 53c700 and illumos sd fall back cleanly.
   Linux sym53c8xx logs and keeps tagging. Linux `esp_scsi` treats the reject
   as unexpected and resets the bus. A host that sees CmdQue = 1 and gets
   MESSAGE REJECT therefore ranges from a log line per command to a reset
   loop.
4. **Tags imply disconnect in every host.** FreeBSD CAM, BusLogic, Solaris
   fas/esp and sym53c8xx all force or require disconnect privilege with tags
   (sym sets DiscPriv in IDENTIFY whenever a tag is present). SCSI-2 7.8.2
   makes a tagged command without DiscPriv a BUSY condition. A target that
   never disconnects (TGT-7) can accept a tag but can never have a second
   tagged command outstanding: the host cannot select it while it holds the
   bus. The AS/400 quirk relies on exactly this: it discards the tag and the
   IOA sees an effective queue depth of 1.

## 5. Benefit and cost for an SD-card emulator

Where TCQ helps a real disk:

- Seek and rotational reordering. An SD card has no seek; reordering buys
  nothing, and all logical units and target IDs share one card behind one
  SDIO/SPI interface, so the "device" has no internal parallelism to expose.
- Overlapping command overhead with media access. With disconnect, a target
  can accept command N+1 while the medium serves command N. For an SD card
  this overlaps card latency with bus transfer. Read-ahead for sequential
  reads and write-behind (write cache enabled, page 08h) achieve most of the
  same overlap for the common sequential case without tags, without
  disconnect, and without any host cooperation.

Throughput ceiling: the PHY throughput work (PLT-160) limits the data phase,
and a single bus carries all data phases regardless of queuing. With the
bus as the bottleneck, TCQ adds per-command message overhead (tag message,
reselection with IDENTIFY plus SIMPLE QUEUE TAG, SAVE DATA POINTER,
DISCONNECT) on hosts with fast drivers and gains at most the SD latency
that read-ahead and write-behind already hide. **(guess, to be measured)**:
for a single host issuing sequential I/O the net gain is negative on 68k-era
and 486-era hosts and small on PCI-era hosts.

Cost of a conforming implementation:

- Disconnect/reselect (impossible on the v2 board; see
  `docs/hardware/mixed-initiator-target.md`) as a prerequisite.
- A per-logical-unit task set with up to 256 tags per initiator, QUEUE FULL,
  ABORT TAG, CLEAR QUEUE, HEAD OF QUEUE and ORDERED semantics, contingent
  allegiance with queued commands, page 0Ah QErr/DQue/queue algorithm
  modifier, per-tag unit attention and sense handling.
- RAM for queued data-out buffers on the RP2040 (264 KiB) and RP2350.
- Interoperability risk: Linux `BLIST_NOTQ`, NetBSD `PQUIRK_NOTAG` and
  OpenBSD `SDEV_NOTAGS` list real drives whose tag implementations broke
  hosts. A subtle error in an emulator's tag handling shows up as data
  corruption or bus resets on exactly the hosts that use tags most.

Hosts that behave worse without TCQ: AS/400 only, and the existing quirk
covers it by accepting and discarding tags.

Remaining exposure: TGT-158 custom INQUIRY data copied from a real drive
carries that drive's CmdQue bit. Outside the AS/400 quirk the target then
rejects every tag, and a Linux `esp_scsi` host (Sun SPARCstation, 68k/PPC Mac
with ESP/53C96) resets the bus. Masking CmdQue in custom INQUIRY data, or
warning about it at configuration time, closes this gap.

## 6. Recommendation

**Never implement tagged command queuing.** No examined host requires it,
every examined host works untagged when CmdQue = 0, the medium has no seek
to optimize, and the bus is the throughput limit. Keep CmdQue = 0 and
DQue = 1, keep MESSAGE REJECT for tags (SCSI-2 6.6.17 behavior), keep the
AS/400 silent-accept quirk, and handle the custom-INQUIRY CmdQue bit as
described in section 5. Read-ahead and write-behind deliver the latency
hiding TCQ would offer, on every host and on the v2 board.

**Disconnect/reselect (MIX-3) is the feature that pays on the new board**,
independent of tags:

- **Shared buses.** TGT-7 holds the bus through SD latency and long
  operations; other targets on the bus (real CD-ROM, tape, scanner, a second
  emulator) wait. Disconnect during SD access and long operations frees the
  bus for them and for other initiators.
- **Long operations.** Tape REWIND, SPACE, ERASE and LOAD with Immed = 0,
  FORMAT UNIT, the 13 s AS/400 START STOP UNIT delay (TGT-156), and COPY on
  the TDC 3820 personality (OQ-TAP-1, TAP-107) all hold the bus today. A
  real TDC 3820 disconnects after the COPY parameter list and reselects at
  the end.
- **Untagged queuing across initiators** (SCSI-2 7.8.1) comes for free with
  disconnect: one untagged command per initiator, useful for multi-initiator
  setups (clusters, VMS shared buses) without any tag machinery.
- **Mixed initiator/target work** (MIX-4 copy manager, MIX-5 bridging) needs
  the same arbitration and reselection hardware.

Disconnect requires only IDENTIFY with DiscPriv, SAVE DATA POINTER,
DISCONNECT, RESTORE POINTERS and reselection; every host in section 3 that
grants DiscPriv handles it, since it is basic SCSI-2 (and most SCSI-1)
behavior. It should be gated by DiscPriv (TGT-53) and by page 02h limits.

## Sources

- ANSI X3.131-1994 SCSI-2: 6.6.17, 7.3.9, 7.8, 8.2.5.1, 8.3.3.1
  (`manuals/pdf/ansi/X3/X3.131-1994_SCSI-2.pdf`).
- Linux v6.6, https://github.com/torvalds/linux/tree/v6.6/drivers/scsi:
  `scsi_scan.c`, `scsi_devinfo.c`, `aic7xxx/aic7xxx_osm.c`,
  `aic7xxx/aic7xxx_core.c`, `sym53c8xx_2/sym_glue.c`, `sym53c8xx_2/sym_hipd.c`,
  `BusLogic.c`, `aha1542.c`, `aha1740.c`, `esp_scsi.c`, `53c700.c`,
  `NCR5380.c`, `wd33c93.c`.
- FreeBSD 11.4, https://github.com/freebsd/freebsd-src/tree/release/11.4.0/sys:
  `cam/scsi/scsi_xpt.c`, `dev/aha/aha.c`, `dev/ahb/ahb.c`, `dev/buslogic/bt.c`.
- NetBSD, https://github.com/NetBSD/src/tree/trunk/sys: `dev/scsipi/scsiconf.c`,
  `dev/ic/ncr53c9x.c`, `dev/ic/wd33c93.c`, `dev/ic/ncr5380sbc.c`,
  `arch/amiga/dev/{sbic,siop,flsc,cbsc,ahsc,afsc}.c`.
- OpenBSD, https://github.com/openbsd/src/blob/master/sys/scsi/scsiconf.c.
- illumos-gate, https://github.com/illumos/illumos-gate:
  `usr/src/uts/common/io/scsi/targets/sd.c`,
  `usr/src/uts/sun/io/scsi/adapters/fas.c`.
- Oracle Solaris esp(7D), https://docs.oracle.com/cd/E26505_01/html/816-5177/esp-7d.html.
- Apple, https://github.com/apple-oss-distributions/IOSCSIArchitectureModelFamily
  (`IOSCSIBlockCommands/IOSCSIBlockCommandsDevice.cpp`) and
  IOSCSIParallelFamily (`IOSCSIParallelInterfaceDevice.cpp`).
- Inside Macintosh: Devices, ch. 4 "SCSI Manager 4.3",
  https://varenc.github.io/inside-mac-archive/Devices/SCSI_Manager_4.3.pdf.
- Microsoft Windows-driver-samples, `storage/class/disk/src/pnp.c`,
  `storage/class/disk/src/disk.c`,
  https://github.com/microsoft/Windows-driver-samples.
- OpenVMS: DECUS VLT97 paper, https://www.digiater.nl/openvms/decus/vlt97a/everhart/quotas.txt;
  OpenVMS I/O User's Reference Manual appendix B,
  https://www.zx.net.nz/mirror/h71000.www7.hp.com/doc/84final/ba554_90018/apb.html.
- AIX: "Setting SCSI-Adapter and Disk-Device Queue Limits",
  https://infania.net/misc/rs6000-tl1/manuals/adoclib/aixbman/prftungd/scsiqueu.html;
  "SCSI Command Tag Queuing",
  https://www.ibm.com/docs/ssw_aix_71/com.ibm.aix.kernextc/scsi_cmd_tag.htm.
- HP-UX scsi_max_qdepth(5), https://www.unix.com/man_page/hpux/5/scsi_max_qdepth.
- IRIX: HP SureStore Disk Array 12h IRIX configuration guide,
  https://www.manualowl.com/m/Hewlett-Packard/Surestore-Disk-Array-12h/Manual/81715?page=29.
