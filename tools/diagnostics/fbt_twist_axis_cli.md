# L1: offline FBT hinge-axis candidate

`fbt_twist_axis_cli` is an explicit-input advisory wrapper around
`FbtTwistAxisCalibrator`. It does not collect motion, read a tracker, search for
files, save calibration, alter profiles, or apply any orientation. No physical
accuracy or independent provenance is verified. Do not copy its result into a
live setup automatically.

## Build and run

From the repository root, develop/test without SteamVR or Kinect:

```powershell
cl /nologo /W4 /WX /EHsc /std:c++17 /utf-8 /O2 tools\diagnostics\fbt_twist_axis_cli.cpp /Fe:fbt_twist_axis_cli.exe
cmd /c "fbt_twist_axis_cli.exe --independent-proximal-directions < sweep.txt"
```

```sh
g++ -std=c++17 -Wall -Wextra -Werror -pedantic -O2 tools/diagnostics/fbt_twist_axis_cli.cpp -o fbt_twist_axis_cli
./fbt_twist_axis_cli --independent-proximal-directions < sweep.txt
```

Use the explicit flag only for **independently observed** directions, not
vectors reconstructed from the already-solved VRFusion pose (which is circular
validation). The user must establish a common proximal segment coordinate
convention for every sample and supply a sign hint in that same frame.

## Input

One exact header, one scope row, and 8–128 sample rows for the same limb/epoch:

```text
VRFUSION_TWIST_AXIS_FIT_V1
SCOPE epoch limb hint_x hint_y hint_z
SAMPLE epoch limb time_us upper_x upper_y upper_z lower_x lower_y lower_z
```

The words after `SCOPE`/`SAMPLE` are placeholders. Allowed limb categories are
`left_knee`, `right_knee`, `left_elbow`, `right_elbow`. Use a positive integer
epoch and strictly increasing integer microseconds relative to this local sweep,
from 1 through 30,000,000. The finite direction vectors must share the same
proximal frame. A unit vector is recommended; the actual estimator normalizes
finite nonzero vectors and rejects unobservable near-straight/folded frames.
One ASCII space between tokens; decimal point `.`; every row terminated with LF
or CRLF, including the last row. No blank lines or comments. A malformed row,
wrong limb/epoch, duplicate/reversed stamp, or invalid frame rejects the entire
sweep; no samples are silently dropped. The near-zero alignment of a bend normal
with the anatomical hint is refused rather than inventing the sign.

The real estimator requires at least eight observed samples, ≥30° flexion
sweep and ≤12° RMS hinge-axis wobble. These are engineering hypotheses, not a
validation of biomechanics or body-tracking precision.

## Independent marker workflow (optional)

When you already have independent marker positions and a measured orientation
of the proximal segment, there is no need to calculate local direction vectors
by hand. Use the same binary with:

```text
fbt_twist_axis_cli --independent-proximal-markers < markers.txt
```

This separate opt-in mode expects a different exact header and the same scope:

```text
VRFUSION_TWIST_AXIS_MARKERS_V1
SCOPE epoch limb hint_x hint_y hint_z
SAMPLE epoch limb time_us proximal_x proximal_y proximal_z hinge_x hinge_y hinge_z distal_x distal_y distal_z qw qx qy qz
```

The example shows the field grammar, not measured data. For an elbow the
three independent markers are proximal (shoulder), hinge (elbow), distal
(wrist); for a knee, hip, knee and ankle. All three are in metres, within
±1000 m, in the same declared right-handed world frame for that observation.
The independently measured quaternion is **wxyz, proximal-local → world**.
Its squared norm must be within 0.001 of 1 before normalization. Maintain
one consistent proximal-local axis convention and anatomical sign hint for
the entire sweep. Neither positions nor orientation may be reconstructed
from the solved VRFusion pose; this would make the validation circular.

The helper subtracts `hinge - proximal` and `distal - hinge` as world
displacements, then inverse-rotates both into the proximal frame. Translation
does not enter the calculation. The original L1 estimator and all sample,
sweep, wobble and sign gates remain exactly the same (including the 5 cm
minimum length and observable bend). A malformed, short or unobservable
sample rejects the whole sweep. The same 8–128 rows, epoch, limb, strictly
increasing relative microseconds, single spaces and terminated LF/CRLF rules
apply. Use existing independent observations; this tool does not instruct a
person to move into an unsafe or unobserved region.

Only aggregate proximal-axis/sweep/wobble/count output is returned on
acceptance, with `scope: "explicit_independent_proximal_markers"`; raw
markers, orientation, epoch and limb are never echoed. The original direction
mode/header/output schema are unchanged. This is mathematical advisory
evidence only, not verified anatomy, physical calibration, visual comfort or
a runtime tracker adjustment.

## Output

Exactly one JSON line. Exit 0: accepted model candidate with the aggregate
proximal-frame unit axis, sample count, angular sweep and RMS wobble. Exit 1:
fit refused (including insufficient samples/sweep, high residual or ambiguous
sign). Exit 2: invalid input/usage. Refusals contain no axis. The result always
states `provenance_verified:false`, `calibration_applied:false`, and
`advisory_only:true`. Raw vectors, epoch, limb, timestamps and hint are never
echoed. There is no live integration or automatic calibration.

Run the synthetic analytic tests using `python tests/test_fbt_twist_axis_cli.py`.
