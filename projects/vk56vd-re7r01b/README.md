# VK56VD 7AT

A stock 2011 Infiniti QX56: the direct-injected VK56VD 5.6 L V8 with Nissan's 7-speed
automatic, the RE7R01B (Jatco's JR711E) [W].

This is a Patina project (Patina's `projects/README.md`). It is tracked in Patina's repository
and stands alone: everything it uses is in it.

## What is here

| Path | What |
|---|---|
| `images/` | the stock ECM and TCU images (none yet) |
| `captures/` | bus logs of the vehicle (none yet) |
| [`FINDINGS.md`](FINDINGS.md) | everything learned so far: bus, modules, the ECM read, the TCM investigation |
| `notes/` | the raw logs, the ECM image and working notes (local only, not in the repository) |

Everything in `images/` and `captures/` is published with the repository. Keep a new read or
log in `notes/` until it has been checked for the VIN and immobilizer data.

## What Patina knows, and does not

| | In Patina | Missing |
|---|---|---|
| Transmission | `re7r01b`: ratios, with an invented shift calibration [I] | ratios from the service manual |
| TCU | `nissan-tcu-re7r01b`: a simulated TCU that assumes the 5-speed's messages (`nissan-legacy-pt`) [I] | its real messages, processor, software and a way to read it |
| Engine | nothing: `vk56de` is the earlier port-injected engine | a VK56VD definition |
| ECM | nothing: `nissan-ecm-vk56de-armada-2011` is another controller | its processor, software and a way to read it |

So this project has no vehicle definition yet: one must name an engine and an ECM that exist.
The vehicle is a stock one, so its definition will go in Patina's `defs/vehicles/`.

## First steps

1. Log the bus with the key on, then idling, then in each gear:
   [Monitor a CAN bus](../../site/src/howto/monitor-can.md). This shows whether the TCU really
   uses the 5-speed's messages.
2. Read the ECM's and the TCU's calibration IDs with the scan tool:
   [Read live data and trouble codes](../../site/src/howto/scan-vehicle.md).
3. Find out which processors they use and how they are read, from those IDs and the part
   numbers on their labels.
