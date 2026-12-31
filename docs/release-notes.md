# Release notes

Each release's notes live in its section of `CHANGELOG.md`. They are read
in three places: the release pages on GitHub and code.netzhansa.com, the web
interface's Board → Firmware view (WEB-172), which lists the notes of
every release newer than the board's, and the support assistant. Readers
are owners of a board deciding whether to update and what to expect
afterwards: they know their computer, their host adapter and the
settings they use, not the code.

`tools/release-feed.py check` checks the format; CI runs it on every
push, and the release build fails without a section with a summary for
its version.

## A release's section

```
## 0.2.0 (2027-01-15)

One to three sentences: what the release is about and who should
install it.

### Action needed

- ...

### New

- ...

### Changed

- ...

### Fixed

- ...
```

- **Heading**: `## <version> (<YYYY-MM-DD>)`. Until the release, the
  section is `## Unreleased`; the release renames it and adds the date.
- **Summary**: a short paragraph before the groups. It names the two or
  three changes that matter most and the boards or computers they
  concern, so a reader can decide from it alone. A fix release says it
  is one and what it fixes.
- **Groups**, in this order, each only when it has notes:
  - *Action needed*: what an owner has to do on updating: a setting
    renamed or changed in meaning, a file to convert, a behavior that
    a configuration relied on. Each note says what to do.
  - *New*: what an owner can do that they could not before: a device
    type, a setting, a view, a console command.
  - *Changed*: behavior that is different: faster, slower, a new
    default, a restart where there was none.
  - *Fixed*: bugs, each with the symptom as an owner saw it.

## A note

- **One user-visible change per note**, in one or two full sentences:
  subject, verb, period. Related commits make one note; five log
  improvements are one note about the log.
- **Lead with what the reader recognizes**: the view, setting, file,
  device, computer or host adapter. "Find networks on the Pico 2 W
  lists…" beats "The scan on request listens for beacons…".
- **Say what it means for the owner**: what they can do now, what
  works now, what is faster and by how much.
- **Fixes describe the symptom and when it happened**: "Writes were
  shifted by one byte after the board restarted while the host kept
  running. Seen with an Adaptec 2940UW at Fast-20 on the Pico 2."
- **Name the hardware** when a change concerns only some of it: Pico,
  Pico W, Pico 2, Pico 2 W, the computer, the host adapter, the
  operating system.
- **Measurements** name the board and the operation: "a random 4 KiB
  read takes 0.96 ms instead of 1.31 ms on the Pico 2."
- **Settings** are written as in `spork.toml`, with the `bluescsi.ini`
  name in parentheses when there is one: `init-pre-delay`
  (`InitPreDelay`).
- **Most important first** within a group: what affects the most owners,
  or the worst symptom.
- **Plain text with code spans**: file names, settings, console
  commands and values go in backticks; no other Markdown, and no `<` or
  `>` outside a code span. The web interface shows the notes as text
  and renders code spans.

## What stays out

- Requirement IDs, commit hashes and internal names (TST-…, HIL, PHY,
  PIO state machines).
- Changes owners cannot see: tests, CI, the test rig, refactoring,
  requirement documents, board designs in `hardware/`, the support
  service's deployment.
- A list of commits. The release page links to the comparison with the
  previous release for that.

## Prereleases

A version with a suffix (`0.2.0-rc1`) is for owners who test a change. It
has a section of its own, `## 0.2.0-rc1 (<date>)`, whose summary says who
should install it, and it appears on the release pages only. The release
that follows renames the section to its own version and rewrites the
summary.

## The release page

`release-feed.py markdown` writes the release page from the section:
the summary, the groups, how to install the release, where to get help,
and the link to all changes since the previous release. The update feed
(PLT-119) carries the summary and the groups to the web interface; each
release takes the notes of the earlier releases in the feed afresh from
`CHANGELOG.md`, so a rewritten section reaches the web interface with
the next release.
