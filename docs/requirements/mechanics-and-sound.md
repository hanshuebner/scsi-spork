# Drive mechanics: timing and sound

Requirements for emulating the mechanical behaviour of the emulated
drives: how long spin-up, seeks, rotation, media transfer, loading and
winding take (timing), and the sounds that go with them (sound).
Prefixes: `MEC-` for timing, `SND-` for sound.

Timing works on every board. Sound needs the audio output with the
speaker amplifier of the scsi-spork board
(`docs/hardware/new-board-requirements.md`, HW-42, HW-42a).

Status: specified, not implemented.

- Informative: a target without timing emulation answers as fast as the
  SD card and the bus allow, often many times faster than the drive it
  presents. Timing emulation gives period software the delays it was
  written for, and gives the sounds a realistic rhythm: a seek is heard
  when the host waits for it.
- Informative: the timing model and the event stream it produces belong
  in a `no_std` crate under `crates/`, tested on the host; the firmware
  supplies the timers, the bus waits and the audio output.

## 1. Timing (MEC-)

### Selection and profiles

- MEC-1: Timing emulation shall be off by default. With it off, every
  command completes as fast as the board can serve it, as without this
  document. It is selected per ID with `mechanics = "<profile>"` in
  `[device.<id>]` or `[defaults]` (SCF-11); `mechanics = "off"` turns it
  off for an ID.
- MEC-2: A drive profile shall give the mechanical parameters of one drive
  model. Every parameter is optional; a missing one adds no delay.

| Parameter | Device types | Meaning |
|---|---|---|
| `rpm` | disk, removable, MO | Spindle speed |
| `track-to-track` | disk, removable, MO, CD-ROM | Seek time for one cylinder |
| `average-seek` | disk, removable, MO, CD-ROM | Seek time over one third of the cylinders |
| `full-stroke` | disk, removable, MO, CD-ROM | Seek time over all cylinders |
| `head-switch` | disk, removable, MO | Time to change heads within a cylinder |
| `media-rate` | all | Sustained transfer rate to and from the medium |
| `buffer` | all | Drive buffer size for read-ahead and writes |
| `spin-up` | disk, removable, MO, CD-ROM | Time from start to ready |
| `spin-down` | disk, removable, MO, CD-ROM | Time from stop to stopped |
| `load` | removable, MO, CD-ROM, tape | Time from medium insertion to ready |
| `eject` | removable, MO, CD-ROM, tape | Time to eject or unload |
| `speed` | CD-ROM | Speed factor N: media rate N × 150 KB/s |
| `search-rate` | tape | Winding speed for SPACE, LOCATE and REWIND, in bytes of recorded data per second |

  Durations and rates use the value types of SCF-12.
- MEC-3: Built-in profiles shall cover the device presets (CFG §6) whose
  manuals in `manuals/` give the figures, under the preset's name.
  `mechanics = "auto"` selects the built-in profile of the ID's device
  preset, and a generic profile of the device type when the preset has
  none. A card configuration defines further profiles in tables
  `[mechanics.<name>]`; a table with the name of a built-in profile
  replaces the parameters it names and keeps the others.
- MEC-4: An unknown profile name or parameter shall be a problem (SCF-10);
  the ID then runs without timing emulation.

### Disk model

- MEC-10: For each ID with timing emulation, the firmware shall keep the
  head position (cylinder and head) in the geometry the ID reports
  (DSK §3, mode page 4). At start-up and after a bus reset the heads are
  at cylinder 0.
- MEC-11: A command that reaches the medium at block b shall first wait
  for the seek from the current cylinder to the cylinder of b. The seek
  time for a distance of d cylinders is 0 for d = 0, and otherwise
  follows a curve that is linear in √d through the points (1,
  `track-to-track`), (cylinders / 3, `average-seek`) and (cylinders − 1,
  `full-stroke`). A change of head within a cylinder costs `head-switch`.
- MEC-12: After the seek, the command shall wait for the rotational
  position of block b: the spindle angle is the time since start-up
  modulo one revolution (60 / `rpm` s), and block b passes the head at
  its sector's angle within the track.
- MEC-13: Data shall move to and from the medium at `media-rate`,
  including the head switches and track-to-track seeks of a transfer that
  crosses tracks and cylinders. The bus transfers run at the negotiated
  bus speed in bursts; the time from the command to the status follows
  the media rate.
- MEC-14: A READ shall start its data phase once the first `buffer`
  bytes, or all requested bytes if fewer, are read from the medium, like a
  drive that fills its buffer before reconnecting.
- MEC-15: After a READ the model shall read ahead into the buffer at
  `media-rate` while no other command runs for the ID. A READ whose blocks
  are in the buffer completes without seek and rotational delay. With a
  `buffer`, mode page 8 reports the read cache enabled (RCD = 0).
- MEC-16: A WRITE shall return status when its data is on the medium in
  the model's time (seek, rotation, media rate).

### Spindle, media and tape

- MEC-20: With a `spin-up` time, the drive shall report NOT READY,
  LOGICAL UNIT IS IN PROCESS OF BECOMING READY (`02/0401`) for that time
  after power-on, after START STOP UNIT with Start = 1 on a stopped drive,
  and after a medium is loaded. START STOP UNIT with Start = 1 and Immed =
  0 returns status when the spin-up time has passed; with Immed = 1 it
  returns status at once. With timing emulation the Immed bit applies;
  DSK-79 ignores it otherwise.
- MEC-21: START STOP UNIT with Start = 0 shall take `spin-down` before
  its status (Immed = 0); afterwards the drive is stopped as in DSK-75 and
  DSK-79.
- MEC-22: Inserting a medium (CDR-61, CDR-63, eject button, web
  interface) shall take `load`; during that time the drive reports
  `02/0401`. An eject takes `eject` before the next medium is offered.
- MEC-23: A CD-ROM shall seek with the disk model of MEC-11 over the
  blocks of the disc in place of cylinders and transfer data at `speed` ×
  150 KB/s. Audio playback (CDR-41) runs in real time and is unaffected.
- MEC-24: A tape shall take the time of the recorded data passed at
  `search-rate` for SPACE, LOCATE and REWIND, and read and write at
  `media-rate`. LOAD and UNLOAD take `load` and `eject`.

### Waiting on the bus

- MEC-30: On boards that never disconnect (TGT-7), and when the host did
  not grant the disconnect privilege, the target shall wait for the model
  while it holds the bus. A wait keeps the watchdog alive (as TGT-156).
- MEC-31: On boards with arbitration hardware (HW-15, HW-15a), when the
  host granted the disconnect privilege, the target shall disconnect for
  every model wait longer than 1 ms and reselect the host when the wait
  ends. While it is disconnected, the board serves its other IDs.
- MEC-32: Data a host sends with a WRITE before the target disconnects
  shall be held in the PSRAM (HW-2) until the model writes it.
- MEC-33: Timing emulation shall not change the bus protocol timing
  (TGT-8, TGT-38, the delays of the system presets); it adds waits only
  between the command phase and the data or status phase, and between
  data bursts.

### Display

- MEC-40: The web interface shall show for each ID whether timing
  emulation is on and which profile it uses.

## 2. Sound (SND-)

### Output and selection

- SND-1: Sound shall be available on boards with the speaker output
  (HW-42, HW-42a). On other boards a sound setting is a problem (SCF-10)
  and is otherwise ignored; timing emulation still applies.
- SND-2: Sound shall be off by default. It is selected per ID with
  `sound = "<set>"` in `[device.<id>]` or `[defaults]`; `sound = "off"`
  turns it off for an ID. Sound needs timing emulation on the same ID
  (MEC-1); a sound setting on an ID without it is a problem.
- SND-3: The master volume (0–100) and mute shall be board configuration,
  changeable from the web interface and the console, because the speaker
  belongs to the board. A card configuration sets a volume per ID with
  `sound-volume` (0–100, default 100) and a stereo position with
  `sound-pan` (−100 left to 100 right, default 0).

### Sound sets

- SND-10: A sound set shall hold one sample per event of SND-11, as
  16-bit PCM WAV files at 44.1 kHz, mono or stereo, named after the event
  (`seek-short.wav`). A missing file leaves its event silent.
- SND-11: Events:

| Event | When | Kind |
|---|---|---|
| `spin-up` | MEC-20 starts | once |
| `spin` | while the spindle turns | loop |
| `spin-down` | MEC-21 starts | once |
| `seek-short` | a seek up to 1/16 of full stroke | once |
| `seek-medium` | a seek up to 1/3 of full stroke | once |
| `seek-long` | a longer seek | once |
| `access` | a media transfer runs | loop |
| `load` | MEC-22 load starts | once |
| `eject` | MEC-22 eject starts | once |
| `wind` | a tape SPACE, LOCATE or REWIND runs | loop |
| `stream` | a tape read or write runs | loop |

  A loop plays from its event's start to its end; a once sample plays to
  its end.
- SND-12: The firmware shall carry built-in sound sets for a fixed disk,
  a CD-ROM drive and a tape drive. A directory `sounds/<set>/` at the SD
  root defines a set of the card; a card set with the name of a built-in
  set replaces the events whose files it has.
- SND-13: Built-in samples shall be recorded by the project or carry a
  licence that allows distribution with MIT-licensed firmware; the
  licence of each sample is recorded next to it in the repository.

### Playback

- SND-20: The sounds of all IDs shall mix into one stereo stream at
  44.1 kHz, 16 bits, with at least 16 voices at a time, each with its
  ID's volume and position. Mixing saturates instead of wrapping.
- SND-21: CD audio (CDR-41) shall play through the same output, mixed
  with the drive sounds at its own volume (PLT-142); the drive-sound
  volumes of SND-3 do not change it.
- SND-22: A sound shall start within 5 ms of the model time of its event.
- SND-23: Sound shall never delay a SCSI command. Core 0 posts each event
  with its model time to core 1; core 1 mixes and feeds the output
  (PLT-150). Samples are loaded into the PSRAM (HW-2) when the
  configuration loads; a sample that is not loaded is skipped.
- SND-24: The amplifier shall be shut down while mute is on, while no ID
  has sound, and while nothing plays for 10 s.
