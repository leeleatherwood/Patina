# Logs

Raw captures and diagnostic transcripts from the vehicle, checked to hold no VIN and no module
text payloads. The ECM image itself is not here: it is Nissan's firmware and is kept out of the
tracked tree.

| File | What |
|---|---|
| `key-on-1.log` / `.txt` | candump of the bus, key on and engine off (~20 s, 48 ids) |
| `calibration-ids-1.txt` | OBD mode-09 calibration IDs and CVNs from the ECM; the TCM's refusals |
| `memory-1.txt` | the first 16 bytes of the ECM read back (reset vectors) |
| `tcm-memory-1.txt` | the TCM's answers to memory-read attempts |
