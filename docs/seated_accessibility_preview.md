# E2: Offline seated accessibility preview / Предпросмотр

This diagnostic is a **synthetic, hypothetical view-offset preview**, not a
comfort assessment or an implementation of live accessibility controls. It
does not read a controller, Kinect, phone, real pose, floor plane, calibration,
radar, chaperone boundary, SteamVR state or settings; it does not apply or save
anything. The integrator's height/lean limits are hypotheses, not a proof of
comfortable or safe physical behavior. Do not equate preview numbers with a
measured body/floor or apply them automatically.

Это офлайн-предпросмотр условных смещений вида. Он не подключается к
контроллеру, Kinect, телефону или SteamVR, не считывает позу и не меняет пол,
границы, калибровку, радар и настройки. Значения справочные, а не доказательство
комфорта или физической безопасности; не применяйте их автоматически.

Build the C++17 diagnostic from repository root with a local compiler, e.g.:

```sh
g++ -std=c++17 -O2 tools/diagnostics/seated_accessibility_preview_cli.cpp -o seated_preview
./seated_preview --help
```

On Windows use a Visual Studio Developer Shell:
`cl /nologo /EHsc /std:c++17 /O2 tools\diagnostics\seated_accessibility_preview_cli.cpp /Fe:seated_preview.exe`.

Run with the explicit `--synthetic-preview` argument and a synthetic script on
stdin (complete LF/CRLF rows, single ASCII spaces, maximum 128 rows, 192 bytes
per row, 16 KiB total). No filenames, sources, endpoints or apply flags are
accepted. All lifetimes and timestamps are supplied by the script; their
provenance is not verified. Example:

```text
BEGIN 10 20 1 100 1
SAMPLE 10 20 1 1 100 100 1 1 1 0 0
SAMPLE 10 20 1 2 150 150 1 1 1 -1000 1000
POLL 10 20 1 160 1 1
REVOKE 10 20 1
```

Fields:

- `BEGIN owner_epoch route_epoch ticket now_ms opt_in`
- `SAMPLE owner_epoch route_epoch ticket sequence capture_ms receipt_ms connected opt_in known height_permille lean_permille`
- `POLL owner_epoch route_epoch ticket now_ms connected opt_in`
- `RESET owner_epoch route_epoch ticket now_ms connected opt_in`
- `REVOKE owner_epoch route_epoch ticket`

Flags are exactly 0 or 1; axes are integers from -1000 to +1000 (positive
values have no leading plus, no leading zero except 0). Owner and route
epochs/ticket/sequence are opaque unsigned integers, nonzero when valid.
Milliseconds are monotonic within the synthetic script, never wall-clock
time. Each accepted new ticket is strictly greater than all previously
reserved tickets in this invocation (no wrap/re-use); changing owner or route
requires a new ticket and explicit opt-in. The gate cannot be copied. An
old ticket cannot revive or disturb a newer preview. A contradictory owner or
route for the current ticket retires it. Start/reset require a fresh known
neutral sample (both axes strictly within ±0.08); controls held at start do
not move. Sample stamps and sequence advance strictly, capture/receipt age
and gaps are strictly below 100 ms. Missing/invalid input, current opt-out,
disconnect, clock rollback, stale age or explicit revoke retire the preview.
The old integrator is unchanged; reset/revoke clears its offsets. Polling is
read-only and does not renew freshness.

Output is a bounded JSON report with advisory-only flags and one state per
valid-syntax row. `preview` alone carries a fresh virtual-height/lean value;
`await_neutral`, `rejected` and `revoked` have null offsets. There are no raw
scope identifiers in output. Syntax/size errors return exit 2 with no
partial report; a syntactically valid script returns exit 0 even if a
preview was rejected or revoked (inspect each state). In the example the
third row produces -0.03 m and +1.75°; the last row returns null.

Tests: `tests/test_seated_accessibility_preview.cpp` (portable C++17) and
`python -B tests/test_seated_accessibility_preview_cli.py`. No hardware or
live application is exercised.

## Control Center

In Optics, open **Seated view-offset preview (E2)** while no session is active or uncertain. The sliders describe a hypothetical constant-axis hold after a neutral start, with 50 ms samples and up to two seconds' duration. A local schematic shows the resulting height and pitch relative to neutral (not the physical floor). Reset or close clears the draft; losing focus, leaving Optics, or starting a session discards it. No hardware data, commands, profile, or persisted settings are used. The result reproduces the constant-axis integration only, not ownership or live tracking behavior.
