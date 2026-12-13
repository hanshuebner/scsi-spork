# embassy-net 0.9.1 with changes for scsi-spork

The network stack of the Embassy project (crates.io `embassy-net` 0.9.1,
MIT OR Apache-2.0), with these changes:

- The DHCP client asks for option 42 (NTP servers) besides the subnet
  mask, router and DNS servers, keeps the last DHCP packet in a 576-byte
  buffer, and `dhcp_ntp_servers()` returns up to two NTP servers of the
  current lease (PLT-192). embassy-net hands on only the address, the
  router and the DNS servers of a lease. The buffer is a single static:
  only one stack of the firmware (WiFi) runs DHCP.
