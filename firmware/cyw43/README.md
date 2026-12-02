# CYW43439 firmware

Firmware of the CYW43439 WiFi chip on the Pico W and Pico 2 W, which the
driver loads into the chip at start-up (`firmware/src/wifi/`). These are
binaries by Infineon, licensed under the Permissive Binary License 1.0
(`LICENSE-permissive-binary-license-1.0.txt`), not under the firmware's
MIT license.

| File | Content |
|---|---|
| `43439A0.bin` | WiFi firmware 7.95.49 |
| `43439A0_clm.bin` | Country locale matrix (regulatory data) |
| `nvram_rp2040.bin` | Board NVRAM of the Pico W module, also used on the Pico 2 W |

Taken from the `cyw43-firmware` directory of the Embassy project
(github.com/embassy-rs/embassy, commit 4482ed0a1c54), which takes them
from github.com/georgerobotics/cyw43-driver. SHA-256:

```
5555e0261da2610a500d68c18d895cace0152bbefbf76f4aa683ebce77e3d7eb  43439A0.bin
e712b3d218e8b1e2747b092e03b8b0afcb8c8c8e355d2a4a0d47b493800f3f89  43439A0_clm.bin
4904bdbb0c937bd0ac2eb2a1d62f2da4dd90e32082384e02874e8d671b0f330d  nvram_rp2040.bin
```
