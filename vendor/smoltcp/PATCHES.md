# smoltcp 0.13.1 with changes for scsi-spork

The TCP/IP stack (crates.io `smoltcp` 0.13.1, 0BSD), with this change:

- The DHCPv4 client sends the client identifier (option 61) made of its
  MAC address only while its outgoing options hold no option 61 of
  their own. With one there, that one is the client identifier: the
  board and the host behind a network device share the MAC address on
  WiFi, and the board sends `spork-XXXX` so that a DHCP server keying
  its leases on the client identifier gives them different addresses
  (NET-52).
