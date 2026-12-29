# Design and goals

Kepler is a room companion for one owner. The everyday interface is a conversation. The laptop provides the operator controls. Two ST3215 servos carry the depth camera. The lower one turns the turntable. The upper one tilts the printed head. Both use a Waveshare adapter and the Feetech STS protocol at 1 Mbps. See the [build](../hardware/README.md) and [neck guide](../crates/neck/README.md).

## Software

The `kepler` binary loads configuration and coordinates components. `kepler-core` defines events, configuration, tracking and shared types. The latest camera frame travels over a separate sight channel. Frames stay off the event bus. The companion shares its implementation with the companion_test example. See the [stationary design](guides/companion-v2.md) and the [operating guide](guides/companion-demo.md).

## Acceptance checks for future work

Measure the delay from capture to motion before increasing tracking speed. Test crossings with two people.

- Compare spoken object locations against measured depth. Check how a lost observation is reported.
- Test switching languages, correcting German and handling interruptions in the same visit.
- Check what is retained after departure, after another person arrives and after a camera failure.
- Test recall and deletion of preferences and reminders. Keep a person in control of saved information.
- Evaluate hands-free startup separately. Leave the service inactive during supervised testing.

These are goals. The [status table](../README.md#status) records what has been measured.
