# Conversation and local memory

The [supervised companion](guides/companion-demo.md) listens for its name. Try “Hey Kepler” or “Hallo Kepler”. Ask for a change of language or a short German correction. Speech while Kepler answers can be lost. Interruption detection picked up the speaker in tests.

## Requests

| Goal | Example | Limit |
|---|---|---|
| Find an object | “Wo ist mein Handy?” | A saved location can be stale. Ask for a fresh look. |
| Check a scene | “Was halte ich?” | Overlap and missing depth can mislead the detector. |
| Remember a preference | “Remember that my printer uses a 0.4 mm nozzle.” | A recent face match cannot prove who spoke. |
| Set a reminder | “Remind me in five minutes to check the printer.” | Delivery can wait for a conversation. Avoid critical alarms. |

These are examples of requests. See [the status table](../README.md#status) for measurements.

## Stored information

Room maps retain directions. Moving the base can invalidate bearings. Local face templates require consent. Keep reference photos, records and backups out of version control. Removing a local record does not delete copies sent to a service.

The separate typed interface is `cargo run -p kepler -- --text-chat`. Its assistant settings in the [example configuration](../config/kepler.example.toml) allow a memory directory, language practice and a local monitor. Without a directory, the profile lasts for that session. The saved profile is plain text. Recent exchanges and saved notes can accompany model requests. Never store secrets.

The optional monitor uses loopback. Local programs can access it without a login. It can show short text cards and camera-relative markers. It does not control a printer. The old room and speech entry points are retired. The optional speaker embedding check is separate from the companion's local face matcher.
