# Patina — TODO

Tactical, actionable follow-ups. The plan is on the site: [Roadmap](../site/src/roadmap.md).

## Diagnostics / scan tool

- [ ] **Name the Nissan enhanced (Consult) DIDs.** The scan tool's Enhanced view reads ~196
  mode-22 DIDs over the `10 C0` session but only one is named so far (DID 1209 = Mass air flow);
  the rest show raw. Naming is per-handler RE — there is no single DID→RAM table.
  - **Method** (see [KNOWLEDGE.md](KNOWLEDGE.md) › "Nissan enhanced (Consult) DID mechanism"):
    for a DID, find its handler by tracing the emulated ECM as it answers the DID,
    disassemble it (`disassemble` over MCP), read the RAM source literal + scale constant from its
    literal pool, then map the source address against the RAM names in KNOWLEDGE.md.
  - **Add results** to `vendors/patina-nissan/src/consult.rs` → `NAMED` (one `Param` per DID:
    did, name, unit, decode closure). The UI picks them up automatically.
  - **Start with the tuner-relevant dozen**: coolant, IAT, RPM, TPS, timing advance, battery
    voltage, O2 B1/B2, short/long fuel trims, calculated load — not all 196 at once.
  - Cross-check each decoded value against the matching standard PID where one exists (e.g. MAF
    vs PID 10) as a sanity check before committing a name.

- [ ] **Mode 21 (ReadDataByLocalId) catalog.** No reader exists yet (an earlier
  `Obd::read_local_id` had no caller and was removed; it belongs in `patina-nissan`), and no
  Nissan local-id parameters are named yet; same per-handler RE as above if useful.

## Bring-up tools

- [ ] **Bring-up tools not built yet** (proposed in the retired `SIMULATOR-BRINGUP.md` and
  `BRINGUP.md`; the simulation session, `find_references`, `check_board`, `map_obd_pids`,
  `decode_lookup` / `evaluate_lookup`, run-time accesses and flash over MCP are built):
  - `sim_probe` watches by name: `until.name` and `sim_read` already use `[[sim.software.ram]]`;
    `watch` takes an address only.
  - `find_references` on SH-2A images; `evaluate_lookup` on SH-2E (refused today) and SH-2A.
  - `map_obd_pids` for modes 21 / 22, and PIDs answered from counters or EEPROM.
  - `check_board`: values written per chip, who could set a polled bit, the routine that set
    each code, identifiers awaited that never came.
  - Paced simulation sessions, and a reflash inside a `sim_` session (today: `connect_vehicle`
    on `lockstep:` with `read_controller` / `prepare_write` / `write_controller`).
  - New tools: `failing_tests` (partly covered by `sim_probe` records and stops), `sweep_input`,
    `compare_estimates` (with an `estimates` list per software), `reference_lookup`,
    `model_balance` (fuel and air conserved in the model), `find_service_handlers`,
    `fuzz_routine`, `find_constants`, `find_code_counterpart`, `explain_gate`,
    `find_self_tests`, `correlate_outputs` / `ram_diff`, `monitor_status`, `fit_clock`,
    `fit_trigger`, `diff_runs`, `map_outputs`, `explain_code`, `unanswered_hardware`,
    `map_diagnostic_ids`, `fit_engine_model`, `compare_to_calibration`, `blocked_monitors`.
  - Data: standard variable names across software; register maps per chip (`defs/chips`); a
    board template per CPU family; a converter from a calibration to an engine's `[sim]`;
    efficiency against spark advance by speed (today a fixed curve, MBT by air); capture
    checklists for a real board.
- [ ] **Build the draft into the write**: `prepare_write` takes an image file; plans of the
  session draft (bound to its content hash) cannot be built into an image over MCP until
  projects are exposed there.

## Adding another marque

- [ ] When a non-Nissan ECU is on hand (Ford/GM/Honda/Toyota), add a vendor crate in
  `vendors/` implementing `patina_vendor::Vendor` (its `diagnostics` a
  `patina_obd::vendor::VendorDiagnostics`) and add it to the lists in the three apps'
  `main.rs`. No core, UI or MCP changes needed.

## Safety checks designed but not enforced

From the retired `docs/ARCHITECTURE.md` (2026-12-18). The flash engine enforces the confirmed
SHA-256, the software and checksums, a backup, nothing outside the write span changed, and the
read-back (`patina_flash::method`); these are not built:

- [ ] Write preconditions checked by the core: vehicle speed 0, engine off, supply voltage
  above a threshold (today only a method's own `check`, and the 9GC4B's loader refuses a
  running engine by itself).
- [ ] Simulated targets with injected faults for every flash method: a wrong key, the link
  dropped mid-write, a bad checksum.
- [ ] Facts a write depends on graded at least [O] (confirmed on a real dump), or the flash
  engine refuses.
- [ ] The stock read taken twice and compared before it is kept.
- [ ] On connecting, match the controller's calibration ID and checksum against the project's
  stock and builds (`Project::identify` exists, used only in tests), and report a controller
  flashed by another tool.
- [ ] Transmission tables checked against stock values. Limits are per-table `min` / `max` in
  the definition, and `update_definition` (draft tier) can change them unchecked.
- [ ] A documented recovery path for each family before its flash method is enabled (the
  `nissan-ncs-can` method has none written down yet).

## Definition checks

`patina defs` checks `[sim]`, checksum settings, `[flash.params]`, the names of behaviours,
codecs, algorithms and flash methods, sensor quantities, SH7058 output pins, grades, and
refuses names in references (2026-12-18). Still let through:

- [ ] `[params]` keys a simulated behaviour does not read (`nissan-legacy-tcu` reads
  `pedal_integrity_fault` and `atf_temp_c`).
- [ ] `frequency` sensors on an SH7058 board, and `diagnostic_can`, sensor `position` and the
  SH7058-only wiring keys on an MC68336 board, are ignored rather than refused.
- [ ] The unknown fields of a TPU function's `kinds` are ignored.
- [ ] An MC68336 `analog` channel the chip does not have, a `crank.outputs.chip` not in
  `chips`, and a `range` switch register on none of the `chips` are found only when a board
  is built for a run.

## Text that disagrees with the code or itself

Found while moving the docs onto the site (2026-12-18). Most show on generated pages, so fix
them in the code or the definitions:

- [ ] `patina help` CHANNEL URIS lists `slcan:` and `drive:`, not `tcp:` / `vpw:`.
- [ ] Several MCP tool arguments have no description (e.g. `read_table`'s `table`).
- [ ] `propose_edits` says proposals are "shown in the GUI with a preview", and `focus` that
  the GUI "can follow you": the desktop app shows neither.
- [ ] `patina monitor` without `--messages` decodes with every message set; 0x180 and 0x160 are
  in two of them, and the simulator's 0x180 reads as `ECM_COOLANT coolant=-40` instead of
  `ECM_TORQUE`.
- [ ] `patina-bench` exits with code 0 after failing to open its wire (port in use).
- [ ] `defs/controllers/gm-pcm-p59.toml` `[sim.board.transmission]` note says the input speed
  sensor is not found; `[sim.board.transmission.input_speed]` (O) and KNOWLEDGE have it on
  ASIC channel 5.
- [ ] `defs/engines/vk56de.toml` `tdc` comment: advance matches PID 0x0E to 3500 rpm;
  KNOWLEDGE §2a says 650–4500.
- [ ] P59 power-down after key-off: KNOWLEDGE about 25 s, `gm-pcm-p59.toml` about 24 s.
- [ ] KNOWLEDGE §2a lists AN9 / AN21 as unused and AN1, AN11, AN23, AN26, AN27 as
  unidentified; later entries identify or use them. KNOWLEDGE §2b: the TPU channel interrupt
  list differs between the first notes (3, 12, 14) and CIER 0x4009 (0, 3, 14; 15 at run time).
  KNOWLEDGE sections run 2, 2a, 2c, 2b.
- [ ] `patina engine --demo` loads `projects/demo/demo-calibration.json`, whose tables use old
  ids (`afr_target`, in AFR) rather than standard tables.

## Data for bring-up

Proposed after the VK56DE and P59 bring-ups; none exists yet:

- [ ] Per-controller symbol files (address, name, unit / scale, grade, source), today scattered
  through KNOWLEDGE prose.
- [ ] Commented templates for engines, transmissions and the `[sim]` board, each field saying
  how to obtain it from the controller (VE from its VE table and speed-density air, injector
  flow and offset from its injector tables, wall film from its transient fuel).
- [ ] Generic powertrain references as data (trigger wheel patterns, sensor transfer curves,
  OBD-II / J1850 / ISO-TP / UDS timing, monitor enable conditions, converter K-factors).
- [ ] A distinct marker for facts seen only in the emulator ("[O, emulated]" today), so they
  are never taken for a vehicle observation.

## Publishing the site

- [ ] Set `git-repository-url` in `site/book.toml` once the site has a public home. The
  repository itself holds ROM images and stays private, so the site is published from
  elsewhere.
- [ ] Before anything from `docs/KNOWLEDGE.md` is made public: it still holds the immobilizer
  and Passlock addresses, the `27 82` key-slot behaviour and a stock-image repository link
  (§7). The site's knowledge base leaves them out.
