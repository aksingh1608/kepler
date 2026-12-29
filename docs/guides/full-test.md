# Operator vision checks

On the laptop, put one destination such as `user@jetson-host` in the ignored `config/jetson.local`. Run `export KEPLER_HOST="$(cat config/jetson.local)"` from the project root for direct SSH commands.

Start with the motor supply **off**. Keep the separately powered pointer disconnected. Use the existing clone on the laptop, with the Jetson idle and the service inactive. Keep everyone informed and remove private material from view. Do not start a parallel test.

```sh
cd ~/Kepler
scripts/full-test.sh --vision-local 420
```

This attached run uses the installed detector and pose worker, without audio, a cloud session, a persistent profile or a serial device. It leaves the old companion log alone. Wait for the local vision line and advancing RATES. Use the terminal for markers. Type `end` and press Enter to finish. Ctrl-C is also handled. Do not use the powered demo stop script for a vision check.

Only after the local check, if everyone agrees to audio and video sharing, repeat the same sequence with the motor supply still off.

```sh
scripts/full-test.sh --vision-live 420
```

This explicitly requests Live video and pictures. It keeps configured owner matching, disables optional scene uploads and unprompted comments, and uses the ordinary wake and timeout rules. Idle speech clips still go to OpenAI for wake transcription. During a conversation audio, video, local context, tool outputs and requested pictures can leave the room. Expect WebSocket audio fallback if video fails. The script runs neither calibration nor powered preflight. There is no serial access in either vision mode. For the separate powered procedure, see [Running the companion](companion-demo.md).

## Six-minute scene and shutdown check

Only the attached vision checks belong in this plan. Keep the whole body and wrists in view with steady lighting. Start standing about 1.2 m away with a cup on a table. Use a helper at the laptop when possible. Pretype each exact label below, press Enter **at the onset** of that action and wait for its MARK. Labels never enter the conversation. A helper should stay outside the picture. Keep the scene stable for a few seconds between trials. Stay silent in the local run. In Live, start with “Hey Kepler, can you see me?” and wake again after an idle close. Keep the rapid gesture and the follow-up in the same conversation.

| Approximate time | Independent labels and actions | Live questions only |
|---|---|---|
| 0–50 s | `none` stay still for four seconds. `sitting` sit. `standing` stand with knees visible. | “What am I doing now?” |
| 50–100 s | `left_raised` lift your own left hand, hold about 0.6 s. `lowered` lower it before asking. Repeat with `right_raised` and `lowered`. | “Welche Hand habe ich gerade gehoben?” Then “What did I just do?” |
| 100–150 s | `wave` wave side to side three times. `none` pass an open hand close to the resting cup without lifting it, with both hands below shoulder height. | “Was hat sich verändert?” Check for false pickup or wave. |
| 150–205 s | `picked_up` lift the cup slowly. Hold it. `put_down` put it back and separate both hands. Repeat the two actions silently before asking. | “What am I doing now?” Then “What did I just do?” |
| 205–255 s | `turned_away` turn around. `facing` turn back. `left` leave the frame for five seconds. `returned` come back. | “Was hat sich verändert?” Ask about time out of view. Expect uncertainty. |
| 255–315 s | `fingers_near` show separated fingers at 0.5 m, then `fingers_far` at 1.2 m. Change the count. Write down each count independently. | “How many fingers am I holding up?” and “Wie viele Finger zeige ich jetzt?” |
| 315–380 s | Repeat a marked raise and lowering during a longer answer. Use `none` with still hands as a final control. | Wait until playback ends, then ask “What did I just do?” |

Repeat the gesture without any Live link using the local command. For an actual drop test, only interrupt an isolated upstream connection under your control, never the SSH network. If no separate uplink exists, keep the forced-drop trial unscored. During a drop expect local ACTION records and continued RATES. A new session starts with fresh context and does not replay old requests. The local-only pass tests operation with no cloud, not mid-session recovery.

End with `end`. The report pairs each marker with the first matching local estimate before the next marker or four seconds, whichever comes first. The next acknowledged revision within eight seconds is a delivery proxy. It cannot prove the particular sentence was retained, examined or spoken. A negative trial under two seconds is too short. Check false positives and failures manually. The printed p50 and p95 use matched trials only. Operator timing includes reaction and SSH lag. Record correct, incorrect or unscored separately for each spoken answer and finger count. Do not award credit for a tool invocation alone. Send only redacted RATES, ACTION, MARK, SCENE, FEATURE and summary lines plus those human scores.

See [implementation and rollback](companion-v2.md) and the [later supervised shutdown checklist](shutdown-review.md).

## Checking pictures separately

Leave the 12 V off and the companion stopped. From the laptop run

```sh
scripts/full-test.sh --check-look "How many fingers am I holding up?"
```

When the camera is ready, keep your shoulders and wrist in view and hold three separated fingers through the countdown. Try your usual 1.2 m distance first. One fresh picture, the question and detector facts go to OpenAI. A recent, unambiguous wrist or object box enables a detail crop from the 1280×720 original. Check `crop=true`. If wrist selection is uncertain, a finger question uses the full frame. This explicit check enables pictures for this process only. It starts no microphone, owner matcher, live session or serial driver. The answer and timings appear in the terminal. The test leaves `~/companion.log` alone.

In the companion, ask “Can you see my hands?” and expect an answer from scene facts and live video without a detail call. Then ask “How many fingers am I holding up?” and “Wie viele Finger zeige ich jetzt?” with different counts. Listen for an acknowledgement and answer. Try a readable non-private label. For a scan, check for `kind=map` for each new picture and `FEATURE room_map ok` for save or reuse. Reusing the map sends no picture.

Each `look` line reports milliseconds for capture, encoding and connection, JPEG and JSON byte counts, local upload time through TLS flush, first response byte from connection start, wait from flush to that byte, HTTP status and token counts. A zero upload time can mean local buffering. Remote receipt and model processing can both contribute to the wait. Unknown means the milestone was never observed. The video lines report encoded H.264 payload kb/s before RTP overhead and the number of frames withheld to prioritise photos.

## Optional boot service

Installed under `~/.config/systemd/user/kepler.service` on the Jetson. The unit runs `kepler --companion run` with normal config, including the calibrated range. It can arm when someone enters view. Legacy spoken CLI modes are retired. Enabling lingering lets the user manager start at boot before login. Enable only after verifying travel, cable clearance and safe startup. These laptop commands enable for future boots or disable and stop.

```sh
ssh "$KEPLER_HOST" 'loginctl enable-linger "$USER" && systemctl --user enable kepler.service'
ssh "$KEPLER_HOST" 'systemctl --user disable --now kepler.service'
```

Disabling the service leaves the user's linger preference unchanged. Use `journalctl --user -u kepler.service` on the Jetson to verify startup and shutdown. The unit does not retry failures automatically.
