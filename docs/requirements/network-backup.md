# Network backup (BAK-)

Status: draft, not implemented. The decisions behind it are OQ-BAK-1 to
OQ-BAK-7; OQ-BAK-4 is open until the RP2040 gets backup.

A backup server on the local network keeps versions of the disks a board
serves. The board records which parts of a disk the host has written since
the last version; the server asks for them over the HTTP API (WEB-11),
fetches them and stores a new version. The user sets it up once, and it
runs without further action.

Terms used in this document:

- **Backup server**: the program of §5, on a computer of the local network.
- **Disk content**: the blocks of a disk as the host reads them, through
  the overlay (DSK-104) and the VHD tables where the image has them.
- **Chunk**: the unit in which changes are recorded and transferred.
- **Version**: the disk content at one moment, stored on the backup server.
- **Change set**: the chunks written since the last version.
- **Session**: the transfer of one version of one disk.

## 1. Scope

- BAK-1: Backup applies to fixed disks, removable disks and
  magneto-optical images that the host can write to, raw or VHD, with or
  without an overlay (DSK-100).
- BAK-2: `backup = true` in `[device.<id>]` or `[defaults]` selects it per
  ID; default false. On other device types, and together with
  `kiosk = true` (DSK-113), the key is a problem and has no effect.
- BAK-3: The backup server opens all connections. The board needs no
  address or password of the server.
- BAK-4: Host commands never wait for the network: a WRITE returns status
  under the same conditions as without backup. While the server is
  unreachable, changes collect in the change set, whose size is fixed
  (BAK-12).
- BAK-5: Backup is for boards with an RP2350. On the RP2040 the key
  `backup` is a problem and has no effect (OQ-BAK-1).
- BAK-6: A disk has one backup server (OQ-BAK-6). Further copies are made
  from the server's store.

Informative: what a version protects against and what it does not.

- The loss of the card costs the changes since the last version.
- A version holds what the host had written at that moment. Data still in
  the host's own cache is missing from it, so restoring it is like
  switching the host on after a power failure. A version made after the
  host shut down cleanly has no such gap.

## 2. Recording changes

- BAK-10: The disk layer records changes by position in the disk content,
  above the overlay and the VHD tables. Every command that changes the
  disk content records the chunks it touches: the WRITE commands, and
  FORMAT UNIT and others where they change data.
- BAK-11: The change set of image `<name>` is the file `<name>.chg` in the
  same folder. It is never served as an image (CFG-076) and goes with its
  image on rename and delete (WEB-171).
- BAK-12: A chunk is 64 KiB, doubled until the disk has at most 32768
  chunks: 64 KiB up to 2 GiB, 2 MiB at 64 GiB. The change set is then a
  bitmap of at most 4 KiB for every disk size.
- BAK-13: File format, little-endian: a header of 512 bytes, then two
  bitmap areas of 4 KiB each. The header holds a magic number, the format
  version, the disk size, the chunk size, the identity of the image
  (BAK-16), the ID of the last version (BAK-34), which of the two areas is
  in use, and a CRC-32 of the header.
- BAK-14: The bit of a chunk is on the card before the first data of a
  write into that chunk. A power loss between the two leaves a chunk
  marked that did not change, which costs its transfer. Writes into a
  marked chunk write nothing to the change set.
- BAK-15: When the change set cannot be written, the WRITE proceeds. The
  board logs the failure as a problem, and the change set is unknown
  (BAK-17) from then on.
- BAK-16: The header records the size, the first cluster and the
  modification time of the image file, and of its overlay file when the
  disk has one. The board keeps the recorded times in step with its own
  updates of them (PLT-198): the header holds the time before and the time
  after an update, and either one matches.
- BAK-17: The change set is unknown when its file is missing, damaged or
  does not match the files on the card (BAK-16). The next version then
  needs a comparison (BAK-40). The load logs
  `---- Changes of <name> since the last backup are unknown; the next
  backup compares the whole disk`.
- BAK-18: The change set becomes unknown when the board itself changes the
  disk content outside host commands: an upload that replaces the image, a
  conversion, a kiosk restore (CFG-105), an initiator image written over
  it, the discard of an overlay (DSK-110), and write access to the card
  through USB. Consolidating an overlay into its image (DSK-107) leaves
  the disk content, and so the change set, as it is.
- BAK-19: When an ID loads without `backup = true` and its image has a
  change set file, the file is deleted: writes from then on are not
  recorded.

## 3. Sessions

A host may write while a version is transferred. A session therefore runs
in rounds: each round transfers the chunks written during the previous
one, and the version is complete when no write came in since the last
round began.

- BAK-30: The board runs one session at a time. Beside the change set it
  keeps in RAM the chunks written since the current round began.
- BAK-31: The first round covers the change set. Each further round covers
  the chunks written since the previous round began.
- BAK-32: The backup server starts a session once the host has not written
  to the disk for the quiet time (BAK-62).
- BAK-33: The server commits the session after a round. The board accepts
  the commit only when no chunk was written since that round began and no
  command that writes is in progress; otherwise it refuses, and the server
  continues with another round or ends the session.
- BAK-34: A commit carries the version's ID, 16 bytes chosen by the
  server. The board clears the bitmap area not in use, then writes the
  header that names this area and the version's ID. This one sector write
  is the commit: a power loss before it leaves the old change set, a power
  loss after it the new one.
- BAK-35: A session ends without a version when the server ends it, when
  it has made no request for 60 s, when the board restarts, and when the
  disk is ejected or its image changes. The change set stays as it is,
  with the writes of the meantime, so nothing is lost.
- BAK-36: The server stores a version only after its commit. When the
  answer to a commit is lost, the server reads the ID of the last version
  from the board (BAK-50): its own ID means that the commit took place.
- BAK-37: When the ID of the last version on the board is not that of the
  newest version on the server, the change set does not apply to what the
  server has, and the next version needs a comparison (BAK-40).

## 4. Comparison and API

- BAK-40: For a comparison the board computes the SHA-256 of each chunk
  (OQ-BAK-3), and the server fetches the chunks whose hash differs from
  its own copy. Chunks written since the round began go into the next
  round as in BAK-31.
- BAK-41: The first version of a disk is a comparison too. The server can
  start from a copy of the image made on a computer, so only the
  differences go over the network; without a copy it fetches every chunk.
- BAK-42: Reading and hashing run between host commands in steps of at
  most 5 ms of card time (WEB-167), and wait while host commands are
  pending.
- BAK-50: `GET /api/backup` lists the disks with `backup = true`: ID, image
  path, disk size, block size, chunk size, chunks in the change set or
  that it is unknown, the ID of the last version, the time since the last
  host write, and the session that runs.
- BAK-51: The session requests:

  | Request | Effect |
  |---|---|
  | `POST /api/backup/begin?path=…` | starts a session and its first round; answers the session number |
  | `GET /api/backup/chunks?session=N` | the bitmap of the round's chunks |
  | `GET /api/backup/hashes?session=N&chunk=C&count=K` | hashes for a comparison |
  | `GET /api/backup/data?session=N&offset=O&size=S` | disk content |
  | `POST /api/backup/round?session=N` | starts the next round |
  | `POST /api/backup/commit?session=N&version=V` | BAK-33, BAK-34 |
  | `POST /api/backup/end?session=N` | ends the session without a version |

  A request with a session number that is not running is refused. Answers
  fit the mailbox (WEB-56).
- BAK-52: The answers to session requests keep the connection open for the
  next request, as an upload's do (WEB-16).
- BAK-53: Backup has a password of its own, `[web] backup-password` in
  the board configuration (BCF-21, OQ-BAK-5). It opens the requests of BAK-50 and BAK-51 and no others,
  on the links that need a password (WEB-32); the web password opens them
  too. Without a backup password only the web password does. The server on
  the board runs under the rule of WEB-32 as before: over WiFi and
  Ethernet it needs a web password to be set.
- BAK-53a: Over WiFi and Ethernet the password and the disk content
  travel unencrypted; the manual says that backup is for a trusted
  network.
- BAK-54: The status page shows for each ID with backup the time of the
  last version, the chunks changed since, and a running session. The log
  has a line per version with its size, duration and number of rounds, and
  a line per session that ended without one.

## 5. Backup server

- BAK-60: The backup server is a Rust program in this repository's
  workspace, MIT licensed, that shares the API types with the firmware
  (OQ-BAK-7). It runs on Linux and macOS without a graphical interface
  and serves several boards.
- BAK-61: It finds a board by its mDNS name or its address from its own
  configuration, which also holds the backup password (BAK-53).
- BAK-62: Per disk it has a quiet time (default 60 s) and a shortest time
  between versions (default 1 h). When a disk has had changes for longer
  than a set time (default 24 h) without a version, it reports this as a
  problem (BAK-66). A host that never pauses its writes gets this report
  and no version (OQ-BAK-2).
- BAK-63: A version, once stored, stays as it is. It is in the store
  completely or not at all, also after a crash of the server.
- BAK-64: Versions share the chunks they have in common. Old versions are
  removed by a rule of numbers per day, week and month; the newest version
  is always kept.
- BAK-65: Restore writes any version as a raw image file, whose name the
  user puts on a card or uploads (WEB-170). The store records the SHA-256
  of each chunk, and restore checks them. A check of the whole store is a
  command of its own.
- BAK-66: Problems (a board not reachable for a set time, no version for
  too long, a damaged store) appear in the program's log and its exit
  status, and it can run a command of the user's choice for each.
- BAK-67: It makes a comparison of each disk at a set interval (default 30
  days), which finds changes that the board could not see: files changed
  on a computer with their times kept, or a card used in other firmware.

## 6. Tests

- BAK-70: Host tests cover the change set with a power loss at every card
  write of BAK-14 and BAK-34: afterwards every chunk that differs from the
  last version is marked, or the change set is unknown.
- BAK-71: A host test runs random writes during sessions with random
  interruptions and compares every stored version with the disk content at
  its commit.
- BAK-72: The web simulator serves the API of §4, so the backup server is
  tested without a board.
- BAK-73: On the rig, the throughput and access time of writes are
  measured with backup off, with backup on, and during a session.
