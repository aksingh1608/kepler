# Kepler hardware

Everything needed to print, wire and assemble the robot shown in the
[main README](../README.md). The parts were designed around the manufacturers'
drawings of the Jetson Orin Nano dev kit, the Orbbec Gemini 335 and the
ReSpeaker Mic Array v2.0, and around measurements of the other parts.

![Every printed part and where it goes](../docs/images/renders/exploded.png)

## Printed parts

Nine parts. All files are single watertight solids. Sizes are the bounding box
of the file in millimetres.

| # | Part | File | Size (mm) | Volume | Colour in the build shown | Job |
|---|---|---|---|---|---|---|
| 1 | Case | [`kepler_case_v1.stl`](stl/kepler_case_v1.stl) | 132 × 146 × 74.4 | 193 cm³ | Black | Holds the Jetson and all electronics. Speaker slots and the name on the front, open back. |
| 2 | Bridge | [`companion_motor_bridge_v2.stl`](stl/companion_motor_bridge_v2.stl) | 70 × 46 × 28.8 | 20 cm³ | Black | Stands in the case and holds servo 1 (pan). |
| 3 | Board stand | [`kepler_board_stand_v1.stl`](stl/kepler_board_stand_v1.stl) | 43 × 36 × 38.4 | 13 cm³ | White | Small table for the servo adapter board. |
| 4 | Speaker bracket | [`kepler_speaker_bracket_v1.stl`](stl/kepler_speaker_bracket_v1.stl) | 38 × 32.3 × 16.7 | 8 cm³ | White | Holds the 27 mm speaker behind the slots. |
| 5 | Back panel | [`kepler_back_panel_v1.stl`](stl/kepler_back_panel_v1.stl) | 112.6 × 38.5 × 3 | 9 cm³ | White | Closes the back. Six slots for cables. Optional. |
| 6 | Lid | [`kepler_lid_v1.stl`](stl/kepler_lid_v1.stl) | 132 × 146 × 10.8 | 53 cm³ | Orange | Top cover. The microphone board hangs under it, behind the small holes. |
| 7 | Mic cover | [`kepler_mic_cover_v1.stl`](stl/kepler_mic_cover_v1.stl) | 92.4 × 74.6 × 3.1 | 10 cm³ | Orange | Clamps the microphone board and keeps the Jetson's fan air away from it. |
| 8 | Turntable | [`companion_turntable_v1.stl`](stl/companion_turntable_v1.stl) | 65 × 65 × 33.2 | 23 cm³ | Orange | Round disc on servo 1. Carries servo 2 (tilt). |
| 9 | Head | [`kepler_head_v3.stl`](stl/kepler_head_v3.stl) | 47.4 × 128 × 78.4 | 53 cm³ | Black | Holds the camera and the laser. Sits on servo 2. |

STEP files are included for the two parts that have one:
[`companion_turntable_v1.step`](step/companion_turntable_v1.step) and
[`kepler_head_v3.step`](step/kepler_head_v3.step).

The colours are only how this build was printed. Any colour works.

![The nine printed parts](../docs/images/renders/printed-parts.png)

## Bought parts

| Part | Used here |
|---|---|
| Computer | NVIDIA Jetson Orin Nano Super developer kit, 8 GB |
| Camera | Orbbec Gemini 335 (colour and depth) |
| Microphones | ReSpeaker Mic Array v2.0 (USB, four microphones, 16 kHz) |
| Speaker | 27 mm speaker on a PAM8403 amplifier board |
| Servos | 2 × Waveshare ST3215 serial bus servo, 12 V |
| Servo interface | Waveshare Bus Servo Adapter (A) |
| Servo power | 12 V supply. This build uses a bench supply set to 12.00 V with a 1.5 A limit. |
| Laser | Laserfuchs LFD650-0.4-12, an XY-MOS MOSFET board and an ESP32-S3. See the [laser guide](../docs/guides/laser.md). |
| Fasteners | M3 brass heat-set inserts, M3 and M2 screws, and the screws from the servo kits. The exact list is on page 2 of the assembly guide. |

## Build guides

Two PDFs with step pictures:

- [Part 1: assembly](../docs/guides/Kepler_Part1_Assembly.pdf) (14 pages)
- [Part 2: wiring](../docs/guides/Kepler_Part2_Wiring.pdf) (12 pages)

See [As built](#as-built) for differences between the drawings and the robot. The laser drawing shows the old 5 V plan. This build uses the ESP32 3.3 V terminal.

Step pictures are also in [`docs/images/assembly`](../docs/images/assembly).

## Wiring

![What connects to what](../docs/images/wiring/wiring-overview.png)

| Connection | Cable |
|---|---|
| Camera to Jetson | The camera's own USB cable, on a USB 3 port |
| Microphone board to Jetson | Short micro USB cable |
| Amplifier audio in | 3.5 mm plug into the audio jack of the microphone board |
| Amplifier power | USB, 5 V |
| Speaker to amplifier | Two wires, soldered |
| Servo board to Jetson | USB-A to USB-C |
| Servo 1 and servo 2 | Servo cables into the two white sockets of the servo board |
| Servo board power | 12 V into the green screw terminal. The board is printed `DC+ DC−`. |

The amplifier takes its audio from the microphone board on purpose. The
microphone board then knows what the speaker is playing, which is what its
echo cancellation needs.

More diagrams:

- [Cable routes inside the case](../docs/images/wiring/cable-routes.png)
- [Every wire, numbered, from where to where](../docs/images/wiring/inside-all-wires.png)
- [Servo board: sockets, jumper, terminal](../docs/images/wiring/servo-board.png)
- [Back of the case and the Jetson ports](../docs/images/wiring/back-ports.png)
- [Laser control, planned](../docs/images/wiring/laser-planned.png)

### Servo board settings

- Both jumpers on **B** (USB control).
- 12 V on the green screw terminal, not the round jack.
- The board is damaged above 12.6 V. Set the supply voltage before
  connecting anything.

## As built

Where the robot in the photos differs from the guides and diagrams:

| Design | As built on 24 December 2026 |
|---|---|
| Amplifier USB power straight from a Jetson port | From a USB hub on Jetson port 3, together with keyboard and mouse |
| Ethernet to the router | Wi-Fi |
| Camera cable and laser wires down through the turntable hole | Down the outside of the back |
| Back panel fitted | Not fitted |
| Thick red and black 12 V wires | Thin jumper wires, which is why the supply is limited to 1.5 A |
| Bridge held by four screws from below | Feet fixed with hot glue |
| Laser wired | Wired later and bench tested on 26 December. |

Jetson USB ports in this build: 1 servo board, 2 microphone board, 3 USB hub,
4 camera.

## Notes from the build

Things that cost time and are easy to get wrong:

- **Order in the case.** Fit the speaker bracket and speaker first, then the
  bridge. The model leaves only 0.6 mm between them.
- **Servo drive plates need the centre screw.** Without it the plate is not
  held on the servo's teeth and the head turns loosely on the shaft. With it,
  the tilt joint is too stiff to position by hand, so level and limits are
  found with small powered moves.
- **Both servos ship with ID 1.** Give one of them a new ID with only that
  servo connected. See the [neck guide](../crates/neck/README.md).
- **Never plug or unplug a servo cable while the 12 V is on.**
- **Screws in plastic only until snug.**
- **Board stand screws.** The M3 × 8 screws sit deep in the hollow legs and
  need the long arm of a hex key.
- **Camera screws.** The camera's thread is 3 mm deep. Use M3 × 6, nothing
  longer.

![Inside the case](../docs/images/photos/inside-case.jpg)

## Design files

The parts were modelled in CadQuery. The model sources are not in this
repository. The STL and STEP files above are the
exported results.
