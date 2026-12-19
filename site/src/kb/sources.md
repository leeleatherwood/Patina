# Sources

Where the knowledge base's [M] and [W] facts come from. [O] facts come from Patina's own
observations: running a controller's firmware in its emulator, Patina's analysis of an image,
or a bus capture. They are described on the page where they appear.

Patina does not say where to obtain controller images or community definitions, and includes
none.

## Nissan

- AllDogs Offroad, <https://github.com/alldogsoffroad>: `8hp-tcu-open` (the Nissan ECM ↔ TCU
  decode, the Nissan profile), `8hp-d40-ecm-flash` (the D-N5 8-gear patch for the 9CJ3A, its
  specification and builder; GPL-3.0).
- nisprog and npkern: <https://github.com/fenugrec/nisprog>, <https://github.com/fenugrec/npkern>.
- RomRaider NissanDefinitions: <https://github.com/Pytrex/NissanDefinitions>.
- Nissan 9AT: <https://en.wikipedia.org/wiki/Mercedes-Benz_9G-Tronic_transmission>;
  <https://www.cars.com/articles/an-up-close-look-at-the-2020-nissan-frontiers-new-9-speed-automatic-transmission-454737>;
  NHTSA technical service bulletins
  <https://static.nhtsa.gov/odi/tsbs/2022/MC-10226062-0001.pdf>,
  <https://static.nhtsa.gov/odi/tsbs/2020/MC-10184028-0001.pdf>,
  <https://static.nhtsa.gov/odi/tsbs/2022/MC-10222870-0001.pdf>.
- Bosch VGS-NAG3: <https://www.autotuner.com/blogs/news/bosch-vgs-nag3>.
- EcuTek: <https://ecutek.atlassian.net/wiki/x/BAD0d>.

## ZF 8HP

- AllDogs Offroad `8hp-tcu-open`: its specifications (`docs/spec/01`–`26`), reference notes,
  and the stock firmware's tables as CSV files; `8hp-teensy-flasher`. GPL-3.0.
- SH-2A instruction encodings: GNU binutils, `opcodes/sh-opc.h`.

## GM

- PCM Hammer: <https://github.com/LegacyNsfw/PcmHacks> (its `Kernels/common.h` for the P59's data
  link and watchdog addresses).
- The "12587603 OS disassembly" thread on pcmhacking.net.
- Motorola MC68332 User's Manual (MC68332UM) and MC68336/376 User's Manual (MC68336376UM:
  appendix D register summary, section 8 QADC, section 12 TPURAM).

## Adapters

- CANable: <https://canable.io/>; firmware <https://github.com/normaldotcom/canable2-fw> and
  <https://github.com/normaldotcom/canable-fw>.
- Macchina M2: <https://www.tindie.com/products/macchina/m2-under-the-dash-4>.
