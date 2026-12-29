# Kepler pan and tilt

Kepler speaks the [STS protocol](https://docs.waveshare.com/Servo_Communication_Protocol)
directly in Rust. The serialport crate handles USB serial transport. The two
12 V Waveshare ST3215 servos share one TTL bus on a Bus Servo Adapter (A).
The port is exclusive, 1,000,000 baud, 8N1 with no flow control. Pan is ID 1.
Tilt is ID 2. No microcontroller or vendor runtime is needed.

**Leave motion disabled while the head is unfinished.** Normal `--room` mode
and the included boot service never open the servo port. Keep the laser
disconnected for all tracking and commissioning tests. Never rely on software
limits alone to prevent cable twist or injury. Plan a physical power cutoff,
secure the mechanism and support the tilt load against dropping on torque loss.

## Before power

- Confirm both units are the 12 V variant. [Waveshare's specifications](https://docs.waveshare.com/ST3215_Servo)
  list a 2.7 A stall current for each unit. A simultaneous stall could demand
  5.4 A, beyond the planned 5 A source. Check the ratings of the complete
  power path and choose an appropriately protected supply with headroom.
- Follow the [adapter instructions](https://docs.waveshare.com/ST3215_Servo/Serial-Debugging-Tool-Use).
  USB provides communication. The servos require separate power.
- Power down before rewiring. Both factory units may be ID 1. Never attach
  two factory-ID devices together. Software cannot reliably distinguish two
  servos replying on the same ID.

## ID setup, one device at a time

Run from the repo root on the Jetson. Replace `PORT` with the adapter path
under `/dev/serial/by-id/`. The read-only status example sends only register
reads. Use it first with the pan servo alone and confirm ID 1.

```sh
cargo run -p neck --features serial --example servo_status -- PORT 1
```

With only the unmounted tilt servo connected, check its existing ID. If it
is still ID 1, the following **separate setup program writes EEPROM**. It
requires interactive confirmation, unlocks ID 1, assigns ID 2, relocks and
reads the ID and lock back. The normal robot build excludes this function.

```sh
cargo run -p neck --features provision --example assign_tilt_id -- PORT
```

Power cycle the tilt servo alone and verify the persistent ID before sharing
the bus. If setup failed, keep it isolated and inspect ID and lock state.

```sh
cargo run -p neck --features serial --example servo_status -- PORT 2
```

See the [register map](https://docs.waveshare.com/Memory_Map_Explanation/ST_Servo_Memory_Map_Explanation).
Position is an absolute tick in 0–4095. Speed is signed in the configured
firmware units. Load is signed drive duty in tenths of a percent, not measured
force. Voltage is in tenths of a volt. Temperature is in °C.

## Calibration and first follow test

This driver assumes a 1:1 mechanical ratio and an upright, unmirrored camera.
Measure each encoder at the physical straight-ahead, level position. Check
whether moving right (pan) or up (tilt) decreases the encoder count. Set
`reversed = true` on that axis if so. Use measured values in the commented
`[neck]` template in [the example configuration](../../config/kepler.example.toml).
The example centres and signs have not been calibrated for this mechanism.

Start with a small verified envelope that clears the case, head, lid and
cables. The absolute software ceilings are −170° to +170° pan and −35° to
+50° tilt. Reduce the configured range for cable slack and mechanical margin.
The driver rounds bounds inward and rejects encoder wrap. It never writes
servo centre offsets or changes operating mode. Verify the supported head
is still, torque off, within 34 ticks of both calibrated centres and in
single-turn position mode before starting. Stop the boot service first.

Only after commissioning, use a supervised foreground run on the Jetson.

```sh
cargo run -p kepler --release --features jetson -- --room --follow
```

Both servos must respond, acknowledge writes and report compatible limits
and locked EEPROM. The first fresh target preloads the current positions and
enables torque. Following uses image error with a 5% deadband and moves up
to 12 encoder ticks per update from measured position. The loop sleeps 100 ms
between polls. It ignores repeated or older-than-250 ms observations. Losing
the target stops new movement requests and holds the last bounded goal.
A new person in view can become the target. There is no identity verification.

Conservative software trips include voltage outside 10.0–12.6 V, temperature
at least 60 °C or absolute duty at least 70%. These are initial engineering
settings, not guarantees. A communication or feedback fault ends the session.
On shutdown or failure after arming, the driver attempts torque-off on both IDs.
A disconnected bus, abrupt process loss or power fault can prevent delivery.
The head may fall when torque releases. Do not enable unattended motion.

## Tests without hardware

```sh
cargo test -p neck -p kepler-core --features neck/provision
```

Tests use simulated registers, fragmented responses and the published
Waveshare packet examples. No serial device is opened.
