# Console

The serial console over USB ([The USB device](usb.md#serial-console))
shows the board's log and takes keys and line commands. It needs no
network and no password: it is the way in when nothing else works.

## Keys

Single keys act at once (upper or lower case):

| Key | Action |
|---|---|
| `h` | list of the keys |
| `i` | network status: USB link, WiFi, addresses and URLs |
| `d` | debug logging on or off, until the next restart |
| `r` | restart the board (`y` confirms) |
| `m` | restart into [card-reader mode](usb.md#card-reader-mode) (`y` confirms) |
| `b` | restart into the Pico's UF2 boot loader, for a firmware update (`y` confirms) |
| `c` | write a `spork.toml` converted from `bluescsi.ini` |
| `:` | start a line command |

Any other key cancels a pending `r`, `m` or `b`.

## Line commands

A line starting with `:` is a command, ended with Enter; Esc cancels.
`:help` lists them:

| Command | Action |
|---|---|
| `:board` | the board configuration, with where each value comes from |
| `:set <table>.<key> <value>` | set a board setting, e.g. `:set wifi.ssid My Network` |
| `:unset <table>.<key>` | return a board setting to its default |
| `:export` | write `spork-board.toml` to the card (`:export secrets` includes the passwords) |
| `:import` | read `spork-board-import.toml` or `spork-board.toml` from the card |
| `:reset-board` | factory settings, then restart (`y` confirms) |
| `:wifi-from-card` | store the card's WiFi settings on the board |
| `:mode` | the card mode and where the configuration comes from |
| `:convert native`, `:convert compatible` | plan a [card mode conversion](configuration.md#converting-between-the-modes); `:convert <mode> y` runs the plan |
| `:convert-ini` | the same as `c` |
| `:rom <path>` | program a file into the ROM drive (`y` confirms) |
| `:profile` | where the time of SCSI commands goes, into the log |

Values are TOML values; text can be given without quotes. Passwords are
echoed as `*`. Some settings apply at once (RAM disk, passthrough, LED,
debug), the others at the next restart; the answer says which. The board
stores a change once the SCSI bus has been idle for a second.

The [board settings](configuration.md#board-keys) are listed in
Configuration.
