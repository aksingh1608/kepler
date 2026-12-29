# Live video proof on the Jetson

On the laptop, put one destination such as `user@jetson-host` in the ignored `config/jetson.local`. Run `export KEPLER_HOST="$(cat config/jetson.local)"` from the project root for direct SSH commands.

Use this standalone test before enabling live video in the companion. Keep the 12 V off. The test build excludes neck and serial control. Leave the companion stopped so both programs do not compete for the camera and audio devices.

The operator starts one GPT-Live 1.2 session for up to 60 seconds. The proof shares microphone audio and the current colour view with OpenAI as soon as the session starts. Anyone in view or earshot should know before you start. There is no wake phrase. The proof has no tools, owner matching, picture archive or room map. It sends silence during playback and for a short echo tail.

## Run from the laptop

```sh
ssh -t "$KEPLER_HOST" '
  . ~/.cargo/env
  export OB_SDK_ROOT=$HOME/opt/OrbbecSDK_v2.10.6
  cd ~/Kepler || exit 1
  if pgrep -x companion_test >/dev/null || pgrep -x video_test >/dev/null; then
    echo "Another test is running"
    exit 1
  fi
  export LD_LIBRARY_PATH="$OB_SDK_ROOT/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
  exec ./target/release/examples/video_test run 60
'
```

The same terminal shows the measurements. Press Ctrl-C to finish early. The test also stops automatically at the time limit. If the SSH terminal disconnects, check from the laptop with `ssh "$KEPLER_HOST" 'pgrep -ax video_test'`. An empty result means the process is gone.

## Check the live view

1. Wait for “First video frame submitted.” Stand in good light and ask “What do you see?”
2. Hold one hand about 0.5 m from the camera, with three fingers well separated and in frame. Ask “How many fingers am I holding up?” Keep them still through the answer.
3. Switch to one finger and ask “And now?” Check that Kepler uses the updated view.
4. Ask “Was siehst du jetzt?” while holding a cup. Wait until Kepler finishes each answer before speaking again.

Leave the session open until it stops itself. Look for both “Requested duration reached.” at 60 seconds and “Live close confirmed.” Keep the timestamped WebRTC state changes, the consent check and Binding reply counts, and the final close reason and usage. An early disconnect or missing close blocks integration. The expected frame count is about 300 at 5 fps.

Check that the spoken answers match both finger counts and the object. Record first sound, mean process CPU and detector fps. Compare detection with the previous 28 fps baseline. Frame submission alone cannot establish what the model received. This proof intentionally tests the raw stream. In the companion, fine details require a new full-size look.

First sound measures the interval from the estimated end of speech to the first audible PCM handed to playback. If a response precedes Silero's endpoint, the log labels a fallback estimate based on the last loud input. CPU is the proof process's share of the whole machine, including the detector and codecs. It excludes child processes and GPU usage.

[OpenAI's GPT-Live 1.2 rates](https://developers.openai.com/api/docs/models/gpt-live-1.2) are USD 0.07 per minute while sharing video and USD 0.05 per minute for active audio alone. The terminal estimate excludes setup and teardown. No other model or tool runs in the proof.

## Implementation notes

The [Live WebRTC guide](https://developers.openai.com/api/docs/guides/voice-webrtc?api=live#share-video) describes the shared connection. The offer contains bidirectional Opus, send-only H.264 and the oai-events channel. The HTTP session creation request supplies the offer. Media starts after session.started. Shutdown stops the media producers, requests session.close and closes the peer.

The [listed crates](video-test-dependencies.md) are optional under the video-proof feature. The normal companion still uses its existing audio session and on-demand pictures. Never start the live test as part of a build or automated check.

The [local ICE patch](../../vendor/webrtc-ice/KEPLER.md) refreshes consent even when both peers continuously send audio. Counts include initial verified Binding replies. Compare their increase over time. Do not copy SDP, ICE credentials, image data or API keys into logs.
