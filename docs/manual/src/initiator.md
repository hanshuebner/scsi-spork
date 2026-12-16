# Initiator mode

In initiator mode the board is the host: it reads the disks and tapes on
the SCSI bus and saves them as image files on its SD card. Use it to back
up the drives of a vintage machine, or to turn a drive into an image the
board can serve afterwards.

![Imaging view](images/web-imaging.png)

## Setting it up

- **Jumper:** fit the board's `ACK_En` jumper (J11). It must be open
  again for normal use.
- **Configuration:** in the web interface, SD card tab, sub-tab
  Initiator: check "Initiator mode" and "Save and apply". In the files:
  `[initiator] mode = true` in `spork.toml`, or `InitiatorMode = Yes` in
  `bluescsi.ini`.
- **Bus:** the board must be the only host on the bus. Remove or switch
  off the computer's host adapter, or keep it idle. Something must
  supply termination power (TERMPWR): a host adapter left on the cable
  does, or the board's back-feed jumper. Terminate both ends of the
  cable.
- An SD card with room for the images. Images of 4 GiB or more need an
  exFAT card.

On start, the board logs `SCSI Initiator Mode` and asks IDs 0 to 7
(except its own, 7 by default: `[initiator] id` / `InitiatorID`) what
they are.

## Automatic and manual imaging

With the board setting **Image automatically** (`[initiator] auto-image`,
on by default) the board copies every disk, CD and tape it finds, one
after the other, and logs `imaging complete` at the end.

With it off, the board looks once at the bus and waits. In the
[Imaging view](#the-imaging-view), "Image…" next to a device copies it:
choose the file name, and for disks whether to write a VHD image. "Scan
bus" looks at the bus again.

## The Imaging view

In initiator mode the web interface's Status tab shows, instead of the
device table:

- the devices found, with ID, name, type and capacity;
- the copy that runs: device, file name, a progress bar, speed, elapsed
  time and an estimate of the time left;
- the free space on the card;
- "Stop": ends the copy; the file keeps what was copied so far.

While a copy runs, the SD card and Board tabs are hidden: the
configuration can't change under a running copy. The log and the
console stay usable.

## The images

The files go into the card's top directory:

| Device | File |
|---|---|
| disk at ID 4 | `HD40_imaged.hda`, or `.vhd` with `vhd = true` |
| CD at ID 3 | `CD30_imaged.iso` |
| MO disk | `MO<id>0_imaged.img` |
| removable medium | `RM<id>0_imaged(1).img`, numbered for each medium |
| tape at ID 3 | `TP30_imaged.tap` (SIMH TAP, with records and filemarks) |

The names are those the board serves as images, so a copy can be served
as it is once initiator mode is off.

When a file of that name exists, `image-handling` /
`InitiatorImageHandling` decides: `"copy"` (the default) writes
`HD40_imaged-002.hda` and so on, `"overwrite"` replaces it, `"skip"`
leaves the device out.

A sector that can't be read after `max-retry` / `InitiatorMaxRetry`
retries (5) is skipped and logged; the job line and the log say how many.
For tapes, `density` / `Density` selects the density to read (0 keeps the
drive's own).

## Speed

A 64 MiB disk takes about 38 seconds on either board, about 1.7 MB/s.
