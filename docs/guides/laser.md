# Laser demonstration review

**Supervised operator workflow only.** See the [walkthrough](companion-demo.md).
The module and the finished system have different verification scopes.
Bench evidence does not establish integration, calibration or safe surroundings.
The USB-fed emitter and the 12 V neck need separate isolation.

## Supported simulation

From the laptop clone with cached Rust dependencies, run

```sh
cd ~/Kepler
scripts/full-test.sh --simulate-laser
```

This runs one named Rust test locally, with no SSH, hardware features, operator
configuration, camera, microphone, serial port or cloud session. It checks the
test actually ran. The fake UART delivers bytes to the ESP32 gate source.
Synthetic off/on/off pictures train a fit and a fourth view tests its prediction.
The companion receives a tool request, requests bounded motion, waits for fake
feedback and fresh evidence, then exercises the fake pulse and release.
The test injects failures deliberately. An unconfirmed OFF must latch a fault
even when the fake output has already gone low. Look for the final
`SIM ONLY: replay passed. No optical output verified.` line.

The replay drives the Rust tool handler directly. It does not evaluate speech
recognition, actual UART timing, GPIO behaviour, camera accuracy or hardware
failure probability. The monitor in this test supplies synthetic ground truth.
No production component can supply that proof.

## Proven on this robot, 26 December 2026

The operator flashed the ESP32-S3 and confirmed `KEPLER-LASER 1` on the Jetson
at commit `0258fa8` with neck power off. **XY-MOS VIN+ is wired to the ESP32
3.3 V terminal.** VIN− is ground. With the IN-OUT solder pads open, this
board's 5Vin pin does not supply USB 5 V. On 5Vin the controller acknowledged
both 3 and 10 second pulses but no dot appeared. The 3.3 V supply is within
the module's specified 3–12 V range. The operator then saw a red dot for
10 seconds and confirmed it went out.

No flash was visible on RST, OFF or ID with the emitter connected. GPIO4
is high-impedance through reset, so this still relies on the switch board's
pull-down. The bench check proves flashing, serial identity, observed reset
behaviour and bench ON/OFF. Calibration, physical watchdog expiry and
voice pointing remain unverified. These observations predate the current firmware changes.

The robot has two CH343-compatible serial devices with the same USB product ID. Use the board's USB-UART socket, with your registered serial **LASER_SERIAL**. Never select by ttyACM number or product ID. The neck adapter is **NECK_SERIAL**. Leave it on the Jetson.

## Supervised physical operation

- Only the supervised run attaches a controller, after a calibration is present.
  Ordinary startup and the boot service do not attach one.
- `laser-tool on --secs N` is a bench command without camera or proximity
  interlock. Use it only in a cleared setup.
- Calibration visits up to 14 views. In each it compares several pictures with
  and without light. The light is on for at most 0.8 s and only while no person
  or animal is detected anywhere in the picture. A view without a dot or depth
  is skipped. It ends with at least four dots, enough spread in distance and
  a largest leave-one-out error below eight pixels. The fit is saved and reused.
- Pointing takes any description. A picture question locates it, the head turns
  up to its limits, and the spot is located again before the light. During the
  pulse every new camera frame is checked: the whole beam line in the picture
  must stay clear of cats and dogs, each box enlarged by 10 %. Other animals,
  invalid boxes, stale frames or a moving head switch it off.
- People, and what they hold, wear or have beside them, are normal targets
  (owner's decision, class 1, 0.4 mW). The one rule is `laser::safety::eyes_clear`:
  120 mm around the eyes from a pose at most 0.3 s old, 200 mm up to one second,
  otherwise the upper middle of the person's box. Shoulders are not needed. A target on the head or in front
  of the eyes is replaced by the body. Every new frame is checked again.
- Occlusion, unrecognized animals, shadows, sunlight, glass, reflections,
  moving targets, visually similar replacements, missing depth and parallax
  can defeat visual estimates. The camera cannot see the whole beam path or
  certify the surface, even when depth is valid. These are operator checks.
- The host requests at most 10 seconds, checks between
  transactions and renews once per second. The running ESP32 gate drops ON
  after 3 seconds without renewal, forces OFF at 12 continuous seconds and
  enforces 2 seconds of cooldown. These are software limits. A lost host
  can leave the last request active until expiry. A frozen MCU, queued
  complete commands, a shorted switch or a wiring fault can defeat the
  expected response. STATUS reflects firmware state. It cannot measure
  emitter current or optical output. Neither the host polling interval nor
  the test lease is a certified stop time.

## Additional independent validation still outstanding

These are engineering checks for a higher-assurance installation. Record
reviewer, equipment, build IDs, measured uncertainty and worst-case delays.

- [ ] Have a competent laser safety reviewer identify the exact installed
  module, optics, mounting and accessible output in the assembled system.
  The [manufacturer sheet](https://media.picotronic.de/datasheets/LFD650-0.4-12%289x20%29.pdf)
  lists 650 nm, up to 0.4 mW and Class 1 for the module. Evaluate the
  assembly separately using [IEC 60825-1](https://webstore.iec.ch/en/publication/3587)
  and its [inspection checklist](https://webstore.iec.ch/en/publication/32875).
- [ ] Define a contained fixture for one fixed, inert, matte opaque target.
  Require a verified opaque backstop and enclosure covering all allowed
  travel, overshoot, misalignment and stray reflections. Exclude people,
  animals, specular or transparent objects and hand-held or worn items.
  Prefer interlocked access with observation by a remote camera. A normal
  occupied room does not provide equivalent containment.
- [ ] Independently verify or add a normally-off interruption of emitter
  power or fail-closed shutter independent of the XY-MOS, ESP32 and Jetson.
  Require an operator hold-to-run control, accessible emergency isolation,
  monitored enclosure interlock, independent limited-duration watchdog and
  deliberate reset after faults. Preserve an independent 12 V motor cutoff.
- [ ] With an inert dummy load and a qualified reviewer, establish safe
  behaviour for loss of either power rail, reset, high-impedance GPIO,
  stuck output, broken link, delayed replies, process death and missing
  monitoring. Verify that no automatic restart occurs. Keep destructive
  fault injection and person-entry scenarios in simulation.
- [ ] Require independent evidence of optical OFF and termination time,
  such as a calibrated optical monitor with fault detection. A qualified
  reviewer must approve any contained optical measurement separately.
  Verify the uncertainty budget for depth registration, pose error, backlash,
  mounting, spot size, drift, holdout accuracy and worst-case latency.
  Invalidate calibration on any configuration, pose reference or mount change.
- [ ] Review a future production monitor that binds each explicit request to
  current operator permission, containment, verified cutoff, exact target
  track, frame, calibration, safe beam path and background. Verify fail-off
  on stale, lost or contradictory evidence, stop, session close and signals.
  No resumption of motion on unknown OFF. Keep scans dark. Complete the
  [separate motor review](shutdown-review.md) with the pointer isolated.
- [ ] Require independent sign-off on the exact software and fixture, a
  separately reviewed integration change and explicit operator approval
  before relying on independent clearance. No successful replay establishes
  optical safety.

## Rebuild on the laptop, if needed

The [firmware inventory](../../firmware/laser/dependencies.md) documents the archive review. The Xtensa toolchain is installed separately from the default workspace.

```sh
cd ~/Kepler/firmware/laser
export PATH="$HOME/.local/share/kepler/esp/xtensa-esp-elf/bin:$PATH"
cargo +esp-kepler build --release --locked --offline
```
