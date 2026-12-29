# WebRTC ICE 0.14.0

This is the Rust source and manifest from the
[webrtc-ice 0.14.0 archive](https://crates.io/crates/webrtc-ice/0.14.0).
The archive digest is in ../../docs/guides/video-test-archives.sha256.
The original licences accompany this copy.

Kepler changes the selected pair's consent timer in src/candidate/mod.rs
and src/agent/{agent_internal,agent_selector,agent_stats}.rs. The upstream
keepalive timer is reset by ordinary RTP in both directions. During live
media it may never send another Binding request. The public timeout setting
cannot decouple the checks from media. Kepler uses the existing authenticated ICE
transactions on a separate clock and exposes their counters to the proof.
See [RFC 7675 section 5.1](https://www.rfc-editor.org/rfc/rfc7675#section-5.1).
Remove this patch when the upstream implementation passes the continuous
media test in crates/kepler/examples/video/peer.rs.
Kepler also changes the example subnet in the unit tests to 172.22.0.0/16.
