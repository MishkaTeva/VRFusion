# T4: Offline sole-contact envelope / Предпросмотр огибающей контакта стопы

This diagnostic uses the existing experimental `SoleContactProfile` model
on explicitly supplied independent references, not live Kinect joints or an
inferred floor. The candidate represents **observed foot-reference Y minus
independent physical-floor Y**, grouped by depth; it is not proof of shoe
thickness, floor accuracy, body tracking, comfort or a safe room boundary.
Nothing is applied, persisted or sent anywhere. Provenance cannot be verified
by this program. Do not apply a candidate automatically.

Это офлайн-кандидат модели по отдельно заданным опорным измерениям точки
стопы и физического пола в одной системе координат. Он не использует
данные Kinect или предполагаемый пол, не доказывает толщину обуви,
точность пола, трекинг, комфорт или безопасные границы. Ничего не
применяется, не сохраняется и не отправляется.

Build from repository root with a local C++17 compiler:

```sh
g++ -std=c++17 -O2 tools/diagnostics/sole_contact_cli.cpp -o sole_contact
./sole_contact --help
./sole_contact --independent-sole-floor < explicit-input.txt
```

On Windows use a Visual Studio Developer Shell:
`cl /nologo /EHsc /std:c++17 /O2 tools\diagnostics\sole_contact_cli.cpp /Fe:sole_contact.exe`.
Use the same explicit flag and stdin. No file path or runtime endpoint
arguments are supported. The input file is one local, intentionally supplied
trace; the diagnostic does not discover files or read a device.

Exact header: `VRFUSION_SOLE_CONTACT_V1 epoch`. Each subsequent row has
seven canonical integer fields separated by one ASCII space:

```text
epoch stamp_ms bin depth_mm foot_y_mm floor_y_mm confidence
```

- Same nonzero unsigned synthetic epoch (not a serial or persistent identity).
  Stamps are strictly increasing 1..120000 relative milliseconds.
- Depth 1500..3200 mm, bins 0..3, each with at least two distinct measured
  depths. Bin 0 = [1500,1925), 1 = (1925,2350), 2 = (2350,2775),
  3 = (2775,3200]. The three interior cutoffs are excluded, not rounded
  across bins, because the existing helper uses binary floating-point metre
  division; every admitted integer-bin assignment must agree with the
  actual helper expression.
- Y references are signed ±10000 mm in one consistent +Y-up frame, and the
  foot-minus-floor difference is bounded to ±200 mm before fitting. No
  leading plus, leading zeros except 0, or negative zero. Confidence is 0 or
  1; **any** low-confidence row refuses the whole candidate, never fits an
  allegedly trustworthy subset.
- Up to 256 rows, 192 bytes per row and 32768 input bytes, complete LF/CRLF
  lines with final newline. The epoch and stamps are not reported.

The unmodified helper fits four bounded knots using its fixed experimental
±0.04 m offset, absolute slope ≤0.03 and RMS ≤0.025 m limits; no fallback is
accepted. The report includes only the candidate knots, sample/bin counts,
and recomputed RMS/max residual when accepted. Outside observed knots the
helper clamps rather than extrapolates; the bounds are hypotheses, not a
guarantee of real-world validity.

Exit 0 = accepted **candidate**, exit 1 = low-confidence/insufficient-bin/fit
refused (no curve or fallback), exit 2 = invalid input/usage (no curve).
JSON always labels provenance, calibration application, physical accuracy
and boundary verification as false.

Test with `python -B tests/test_sole_contact_cli.py` (portable C++17 compiler;
`VRFUSION_TEST_UBSAN=1` for GCC/Clang). The fixtures are synthetic and the
existing floor contact tests remain unchanged.
