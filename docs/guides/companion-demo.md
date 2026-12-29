# Running the companion

Run everything from the laptop, in `~/Kepler`. The boot service stays off.

## Start

```sh
scripts/companion-demo.sh
```

One command starts the head, the voice, the laser and the live preview, for
60 minutes and 90° each side. Give other values with `--run [minutes] [pan-deg]`.
The preview address is printed and opened in the browser. Keep it private.

Before the start: 12 V on, pointer USB connected, cables slack over the whole
range, head within 3° of centre, both power switches in reach. Get everyone's
consent: speech, and in a conversation audio, video and pictures, go to OpenAI
(and to Google with the Gemini voice).

The first start measures the laser calibration (up to two minutes). Stay out of
the camera view for that. The result is saved in `config/kepler.toml` with a
backup and reused by every later start. Measure again with `--calibrate` after
the camera, the laser or its mount has moved.

From "Companion ready" until the stop the head is powered, whether or not
anybody is in view.

## What to say

Say "Hey Kepler" first. English and German both work.

- "Can you see me?", "Find me." The head turns over its whole range until it
  sees you, then follows you. It also searches by itself after losing you.
- "Scan the area." Five views from left to right, with a description of each.
- "Can you see the 3D printer?", "Where is the lamp?", "Point at the red book."
  Kepler checks the current picture, then where it last saw the thing, then the
  whole room. With a calibration it lights what it finds. If it finds nothing it
  asks for a hint. "Laser aus." switches the light off.
- "Look at the kitchen.", "Find the workbench and stop there." Places are
  recognised by sight. Kepler stays there until "Follow me."
- "Point at me.", "Point at the cup in my hand." Also things on you or beside
  you. The controller tries to avoid eyes and redirects to the body. Detection can fail. Keep the beam
  away from faces.
- If something is out of reach, Kepler says which way to turn its base.
- "What do you see?", "What is behind me?" The voice sees the live video and
  can answer directly.
- "That is not an orange." Kepler takes a new full-size picture, turns the head to
  the thing if that helps, and keeps or corrects its answer. The picture decides,
  not who said it.
- "This", "that one", "the other one", "what I am pointing at". If two things
  fit, Kepler asks one short question.
- "Find my bottle and check if it is empty." Several steps in one request.
- "What do you remember about this place?"
- "Look left forty degrees.", "What am I holding?", "What changed?"
- "Follow my left hand.", "Folge mir wieder."
- "Remember that …", "Remind me in five minutes." Saved notes are read only to
  the owner alone, once the owner's face was matched in the conversation.

## What Kepler remembers

Things and places are saved with their head angles in
`private/companion/profile.json` on the Jetson and survive a restart. During a
conversation each new view is described once in the background. Between
conversations only the local detector adds things and no picture is sent. A thing
that moved is updated, and one that is missing in several looks is dropped. When
two views no longer fit, Kepler says so, starts a new map and keeps the old one
with its taught places. Back in the old place it uses the old map again. Turning
the base counts as a new place, because the angles change.

If Kepler cannot do something it gives the reason in one sentence. The log
has the same reason.

Names you use, corrections and habits are kept in `private/companion/lessons.json`.
Delete a line there, or the file, to make Kepler forget them.

## Second voice: Gemini Live

Add the line `GEMINI_API_KEY=` with the key behind it to `~/Kepler/.env` on the
Jetson and set `backend = "gemini"` under `[live]` in `config/kepler.toml`. Sound and
one picture a second then go to Google. Older versions do not know the setting, so
remove the line before going back to one.

## Stop

Ctrl-C in the run terminal, or from another one:

```sh
scripts/companion-demo.sh --stop
```

The head parks, torque goes off and the laser controller confirms OFF. The
summary then lists what was used. A requested stop does not count as a failure.
**On unexpected movement or light, or an unconfirmed release, switch off 12 V
and pull the pointer USB at once. Do not wait for SSH.**

## Other commands

- `scripts/companion-demo.sh --check`: software and files only, no devices.
- `scripts/companion-demo.sh --calibrate`: measure the laser again, then stop.
- `scripts/full-test.sh --no-laser 10 90`: everything except the laser.
- `scripts/demo-view.sh`: the live preview by itself, during a run.
- `scripts/demo-build.sh`: on the Jetson, after pulling a new commit.

Each run has its own folder in `~/.kepler-runs/` on the Jetson. A calibration
view without a clear dot leaves two pictures there. They are taken only while
nobody is detected in view.
