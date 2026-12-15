# Overlays and kiosk mode

Two ways to keep an image unchanged while the host writes to it.

## Copy-on-write overlays

With `overlay = true` in a device's table of `spork.toml`
(`[device.3]`, or `[defaults]` for all), the host's writes to that disk
go into a file `<image>.ovl` next to the image. The image itself is
never written. The host sees its writes as on any disk.

- For hard disks, removable disks and MO disks, raw or VHD. A dynamic
  VHD, otherwise read-only, becomes writable this way.
- The `.ovl` file grows as the host writes, and survives restarts and
  power-offs.
- The Pico serves one overlay, the Pico 2 two. Further disks with
  `overlay = true` are served write-protected; the log says so.
- When the image itself changed (on a computer, say), the overlay no
  longer fits it: the disk is served write-protected until the overlay
  is discarded.

The [Images view](web-interface.md#images) shows the overlay next to its
image, with how many blocks it holds, and three actions:

- **Discard overlay:** back to the image as it was.
- **Consolidate into the image:** writes the overlay's blocks into the
  image, then empties the overlay.
- **Consolidate into a new file:** writes image and overlay together into
  a new image, `merged-<name>` by default; the image and its overlay stay.

Each action restarts the board; the disk is offline until it is back.
Renaming or deleting an image takes its overlay along.

## Kiosk mode

For exhibitions and demonstration machines: after every power-up, the
disks are back to their original state, whatever the visitors did.

### With `kiosk = true`

```toml
[device.4]
kiosk = true
```

The disk gets an [overlay](#copy-on-write-overlays), and the board
[empties it at every power-up](../../requirements/block-and-optical.md#dsk-113):
the host's writes go into the overlay, and after the next power cycle
the disk is its image again. Emptying the overlay takes no time and
writes nothing into the image.

- **Only at power-up:** the board's own restarts (applying the
  configuration, a card change, a card mode conversion, a restart from
  the console or the web page) keep the overlay.
- The [Images view](web-interface.md#images) shows it as "Kiosk overlay,
  emptied at power-up".
- It counts against the board's overlays: one on the Pico, two on the
  Pico 2.

### With `.ori` copies

Put a copy of the image with the ending `.ori` into the card's top
directory: `HD4.hda` and `HD4.hda.ori`. At every power-up, before the
devices start, the board
[copies each `<name>.ori` over `<name>`](../../requirements/configuration-files.md#cfg-105).
This is the convention of BlueSCSI cards, which work unchanged, and it
has no limit on the number of disks.

- **Only at power-up**, as above.
- **Duration:** the whole `.ori` file is copied at every power-up, also
  when nothing changed; large images make the start longer. The log
  shows the progress every 10 MB, and the time taken; the LED blinks
  meanwhile.
- `.ori` files themselves are never served as images.
