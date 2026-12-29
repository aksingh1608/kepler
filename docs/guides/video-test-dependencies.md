# Kepler live video dependency review

26 December 2026 · Stage 2B · Jetson Orin Nano · Based on `096891e`

The proposed `video_test` proof uses WebRTC for transport and GStreamer for software H.264 and Opus. The Jetson already has the OpenH264 and Opus plugins. This inventory covers the Rust archives for the proof only. No package installation, model, SDK or toolchain change is included.

## Transfer plan

| Source | Archives | Compressed bytes |
|---|---:|---:|
| [crates.io](https://crates.io) via static.crates.io | 123 | 7387987 |
| Existing laptop Cargo cache, copied to the Jetson | 8 | 396159 |
| **Total missing on the Jetson** | **131** | **7784146** |

The three direct dependencies are `webrtc 0.14.0`, `gstreamer 0.23.7` and `gstreamer-app 0.23.5` (607044 bytes combined). The remaining packages are indirect dependencies. “Already locked” indicates a version in Kepler’s existing lockfile missing from both caches. “Laptop cache” indicates a locked package already available on the laptop. Each package link points to its version on crates.io.

## How this was checked

Cargo 1.100.1 resolved the pinned versions in an isolated copy of the workspace. An offline Cargo dependency tree using registry index metadata selected 343 registry packages for `aarch64-unknown-linux-gnu` with camera detection, Silero and the proposed video feature. This excludes neck control. Of the 343 packages, 213 were already in the Jetson cache. Cargo also needs the archive for the optional toml_writer dependency to resolve its manifest offline. The registry version, declared licence, compressed archive size, withdrawal status and SHA-256 entry were checked for each missing package. All 131 archive checksums were verified on both machines.

Use only the exact versions listed below and verify each against [the checksum list](video-test-archives.sha256). If Cargo needs anything else, review it first. Compressed sizes exclude HTTP overhead, registry metadata and compilation space.

## Archive inventory

| Package and source | Version | Registry licence | Bytes | Origin |
|---|---|---|---:|---|
| [aead](https://crates.io/crates/aead/0.5.2) | 0.5.2 | MIT OR Apache-2.0 | 15509 | Transitive |
| [aes](https://crates.io/crates/aes/0.8.4) | 0.8.4 | MIT OR Apache-2.0 | 124812 | Transitive |
| [aes-gcm](https://crates.io/crates/aes-gcm/0.10.3) | 0.10.3 | Apache-2.0 OR MIT | 148991 | Transitive |
| [arc-swap](https://crates.io/crates/arc-swap/1.9.5) | 1.9.5 | MIT OR Apache-2.0 | 86338 | Transitive |
| [asn1-rs](https://crates.io/crates/asn1-rs/0.6.2) | 0.6.2 | MIT OR Apache-2.0 | 90647 | Transitive |
| [asn1-rs-derive](https://crates.io/crates/asn1-rs-derive/0.5.1) | 0.5.1 | MIT OR Apache-2.0 | 9692 | Transitive |
| [asn1-rs-impl](https://crates.io/crates/asn1-rs-impl/0.2.0) | 0.2.0 | MIT/Apache-2.0 | 2261 | Transitive |
| [async-trait](https://crates.io/crates/async-trait/0.1.92) | 0.1.92 | MIT OR Apache-2.0 | 32039 | Transitive |
| [atomic_refcell](https://crates.io/crates/atomic_refcell/0.1.14) | 0.1.14 | Apache-2.0 OR MIT | 12898 | Transitive |
| [base16ct](https://crates.io/crates/base16ct/0.2.0) | 0.2.0 | Apache-2.0 OR MIT | 10240 | Transitive |
| [base64ct](https://crates.io/crates/base64ct/1.8.3) | 1.8.3 | Apache-2.0 OR MIT | 32227 | Transitive |
| [bincode](https://crates.io/crates/bincode/1.3.3) | 1.3.3 | MIT | 28958 | Transitive |
| [block-padding](https://crates.io/crates/block-padding/0.3.3) | 0.3.3 | MIT OR Apache-2.0 | 8504 | Transitive |
| [byteorder](https://crates.io/crates/byteorder/1.5.1) | 1.5.1 | Unlicense OR MIT | 24765 | Transitive |
| [cbc](https://crates.io/crates/cbc/0.1.2) | 0.1.2 | MIT OR Apache-2.0 | 23501 | Transitive |
| [ccm](https://crates.io/crates/ccm/0.5.0) | 0.5.0 | Apache-2.0 OR MIT | 242273 | Transitive |
| [cfg-expr](https://crates.io/crates/cfg-expr/0.20.11) | 0.20.11 | MIT OR Apache-2.0 | 45860 | Transitive |
| [chacha20](https://crates.io/crates/chacha20/0.9.1) | 0.9.1 | Apache-2.0 OR MIT | 23424 | Transitive |
| [chacha20poly1305](https://crates.io/crates/chacha20poly1305/0.10.1) | 0.10.1 | Apache-2.0 OR MIT | 68485 | Transitive |
| [cipher](https://crates.io/crates/cipher/0.4.4) | 0.4.4 | MIT OR Apache-2.0 | 19073 | Transitive |
| [const-oid](https://crates.io/crates/const-oid/0.9.6) | 0.9.6 | Apache-2.0 OR MIT | 45382 | Transitive |
| [crc](https://crates.io/crates/crc/3.4.0) | 3.4.0 | MIT OR Apache-2.0 | 13941 | Transitive |
| [crc-catalog](https://crates.io/crates/crc-catalog/2.5.0) | 2.5.0 | MIT OR Apache-2.0 | 18057 | Transitive |
| [crypto-bigint](https://crates.io/crates/crypto-bigint/0.5.5) | 0.5.5 | Apache-2.0 OR MIT | 83384 | Transitive |
| [ctr](https://crates.io/crates/ctr/0.9.2) | 0.9.2 | MIT OR Apache-2.0 | 18344 | Transitive |
| [curve25519-dalek](https://crates.io/crates/curve25519-dalek/4.1.3) | 4.1.3 | BSD-3-Clause | 306017 | Transitive |
| [der](https://crates.io/crates/der/0.7.10) | 0.7.10 | Apache-2.0 OR MIT | 90111 | Transitive |
| [der-parser](https://crates.io/crates/der-parser/9.0.0) | 9.0.0 | MIT/Apache-2.0 | 63191 | Transitive |
| [deranged](https://crates.io/crates/deranged/0.5.9) | 0.5.9 | MIT OR Apache-2.0 | 27842 | Laptop cache |
| [dtls](https://crates.io/crates/dtls/0.13.0) | 0.13.0 | MIT OR Apache-2.0 | 142180 | Transitive |
| [ecdsa](https://crates.io/crates/ecdsa/0.16.9) | 0.16.9 | Apache-2.0 OR MIT | 31406 | Transitive |
| [elliptic-curve](https://crates.io/crates/elliptic-curve/0.13.8) | 0.13.8 | Apache-2.0 OR MIT | 63198 | Transitive |
| [ff](https://crates.io/crates/ff/0.13.1) | 0.13.1 | MIT/Apache-2.0 | 18607 | Transitive |
| [futures](https://crates.io/crates/futures/0.3.34) | 0.3.34 | MIT OR Apache-2.0 | 61966 | Transitive |
| [futures-executor](https://crates.io/crates/futures-executor/0.3.34) | 0.3.34 | MIT OR Apache-2.0 | 18560 | Transitive |
| [futures-io](https://crates.io/crates/futures-io/0.3.34) | 0.3.34 | MIT OR Apache-2.0 | 9189 | Transitive |
| [ghash](https://crates.io/crates/ghash/0.5.1) | 0.5.1 | Apache-2.0 OR MIT | 9482 | Transitive |
| [gio-sys](https://crates.io/crates/gio-sys/0.20.10) | 0.20.10 | MIT | 86258 | Transitive |
| [glib](https://crates.io/crates/glib/0.20.12) | 0.20.12 | MIT | 294373 | Transitive |
| [glib-macros](https://crates.io/crates/glib-macros/0.20.12) | 0.20.12 | MIT | 77304 | Transitive |
| [glib-sys](https://crates.io/crates/glib-sys/0.20.10) | 0.20.10 | MIT | 67282 | Transitive |
| [gobject-sys](https://crates.io/crates/gobject-sys/0.20.10) | 0.20.10 | MIT | 22623 | Transitive |
| [group](https://crates.io/crates/group/0.13.0) | 0.13.0 | MIT/Apache-2.0 | 16526 | Transitive |
| [gstreamer](https://crates.io/crates/gstreamer/0.23.7) | 0.23.7 | MIT OR Apache-2.0 | 354670 | Direct |
| [gstreamer-app](https://crates.io/crates/gstreamer-app/0.23.5) | 0.23.5 | MIT OR Apache-2.0 | 55427 | Direct |
| [gstreamer-app-sys](https://crates.io/crates/gstreamer-app-sys/0.23.5) | 0.23.5 | MIT | 39095 | Transitive |
| [gstreamer-base](https://crates.io/crates/gstreamer-base/0.23.6) | 0.23.6 | MIT OR Apache-2.0 | 74290 | Transitive |
| [gstreamer-base-sys](https://crates.io/crates/gstreamer-base-sys/0.23.6) | 0.23.6 | MIT | 48902 | Transitive |
| [gstreamer-sys](https://crates.io/crates/gstreamer-sys/0.23.6) | 0.23.6 | MIT | 100318 | Transitive |
| [heck](https://crates.io/crates/heck/0.5.0) | 0.5.0 | MIT OR Apache-2.0 | 11517 | Transitive |
| [hex](https://crates.io/crates/hex/0.4.3) | 0.4.3 | MIT OR Apache-2.0 | 13299 | Transitive |
| [hkdf](https://crates.io/crates/hkdf/0.12.4) | 0.12.4 | MIT OR Apache-2.0 | 171163 | Transitive |
| [hmac](https://crates.io/crates/hmac/0.12.1) | 0.12.1 | MIT OR Apache-2.0 | 42657 | Transitive |
| [inout](https://crates.io/crates/inout/0.1.4) | 0.1.4 | MIT OR Apache-2.0 | 11280 | Transitive |
| [interceptor](https://crates.io/crates/interceptor/0.15.0) | 0.15.0 | MIT OR Apache-2.0 | 88770 | Transitive |
| [itertools](https://crates.io/crates/itertools/0.14.0) | 0.14.0 | MIT OR Apache-2.0 | 152715 | Transitive |
| [lock_api](https://crates.io/crates/lock_api/0.5.0) | 0.5.0 | MIT OR Apache-2.0 | 44935 | Transitive |
| [md-5](https://crates.io/crates/md-5/0.10.6) | 0.10.6 | MIT OR Apache-2.0 | 16161 | Transitive |
| [memoffset](https://crates.io/crates/memoffset/0.7.1) | 0.7.1 | MIT | 8556 | Transitive |
| [muldiv](https://crates.io/crates/muldiv/1.0.1) | 1.0.1 | MIT | 4901 | Transitive |
| [num-bigint](https://crates.io/crates/num-bigint/0.4.8) | 0.4.8 | MIT OR Apache-2.0 | 109961 | Transitive |
| [num-conv](https://crates.io/crates/num-conv/0.2.2) | 0.2.2 | MIT OR Apache-2.0 | 7441 | Laptop cache |
| [num-rational](https://crates.io/crates/num-rational/0.4.2) | 0.4.2 | MIT OR Apache-2.0 | 28159 | Transitive |
| [oid-registry](https://crates.io/crates/oid-registry/0.7.1) | 0.7.1 | MIT OR Apache-2.0 | 15220 | Transitive |
| [opaque-debug](https://crates.io/crates/opaque-debug/0.3.1) | 0.3.1 | MIT OR Apache-2.0 | 7066 | Transitive |
| [option-operations](https://crates.io/crates/option-operations/0.5.0) | 0.5.0 | MIT/Apache-2.0 | 19262 | Transitive |
| [p256](https://crates.io/crates/p256/0.13.2) | 0.13.2 | Apache-2.0 OR MIT | 63434 | Transitive |
| [p384](https://crates.io/crates/p384/0.13.1) | 0.13.1 | Apache-2.0 OR MIT | 193022 | Transitive |
| [parking_lot](https://crates.io/crates/parking_lot/0.13.0) | 0.13.0 | MIT OR Apache-2.0 | 49448 | Transitive |
| [parking_lot_core](https://crates.io/crates/parking_lot_core/0.10.0) | 0.10.0 | MIT OR Apache-2.0 | 38357 | Transitive |
| [paste](https://crates.io/crates/paste/1.0.15) | 1.0.15 | MIT OR Apache-2.0 | 18374 | Transitive |
| [pem](https://crates.io/crates/pem/3.0.6) | 3.0.6 | MIT | 18362 | Transitive |
| [pem-rfc7468](https://crates.io/crates/pem-rfc7468/0.7.0) | 0.7.0 | Apache-2.0 OR MIT | 24159 | Transitive |
| [pin-utils](https://crates.io/crates/pin-utils/0.1.1) | 0.1.1 | MIT OR Apache-2.0 | 8444 | Transitive |
| [pkcs8](https://crates.io/crates/pkcs8/0.10.2) | 0.10.2 | Apache-2.0 OR MIT | 26360 | Transitive |
| [pkg-config](https://crates.io/crates/pkg-config/0.3.34) | 0.3.34 | MIT OR Apache-2.0 | 21370 | Laptop cache |
| [poly1305](https://crates.io/crates/poly1305/0.8.0) | 0.8.0 | Apache-2.0 OR MIT | 32633 | Transitive |
| [polyval](https://crates.io/crates/polyval/0.6.2) | 0.6.2 | Apache-2.0 OR MIT | 18425 | Transitive |
| [portable-atomic](https://crates.io/crates/portable-atomic/1.15.0) | 1.15.0 | Apache-2.0 OR MIT | 202705 | Already locked |
| [powerfmt](https://crates.io/crates/powerfmt/0.2.1) | 0.2.1 | MIT OR Apache-2.0 | 16184 | Laptop cache |
| [primeorder](https://crates.io/crates/primeorder/0.13.6) | 0.13.6 | Apache-2.0 OR MIT | 21296 | Transitive |
| [proc-macro-crate](https://crates.io/crates/proc-macro-crate/3.5.0) | 3.5.0 | MIT OR Apache-2.0 | 12709 | Transitive |
| [rand_core](https://crates.io/crates/rand_core/0.6.4) | 0.6.4 | MIT OR Apache-2.0 | 22666 | Transitive |
| [rcgen](https://crates.io/crates/rcgen/0.13.2) | 0.13.2 | MIT OR Apache-2.0 | 77836 | Transitive |
| [rfc6979](https://crates.io/crates/rfc6979/0.4.0) | 0.4.0 | Apache-2.0 OR MIT | 9140 | Transitive |
| [rtcp](https://crates.io/crates/rtcp/0.14.0) | 0.14.0 | MIT OR Apache-2.0 | 92162 | Transitive |
| [rtp](https://crates.io/crates/rtp/0.14.0) | 0.14.0 | MIT OR Apache-2.0 | 99960 | Transitive |
| [rustc_version](https://crates.io/crates/rustc_version/0.4.1) | 0.4.1 | MIT OR Apache-2.0 | 12245 | Transitive |
| [rusticata-macros](https://crates.io/crates/rusticata-macros/4.1.0) | 4.1.0 | MIT/Apache-2.0 | 11746 | Transitive |
| [rustversion](https://crates.io/crates/rustversion/1.0.23) | 1.0.23 | MIT OR Apache-2.0 | 21013 | Laptop cache |
| [sdp](https://crates.io/crates/sdp/0.10.0) | 0.10.0 | MIT OR Apache-2.0 | 69440 | Transitive |
| [sec1](https://crates.io/crates/sec1/0.7.3) | 0.7.3 | Apache-2.0 OR MIT | 17979 | Transitive |
| [semver](https://crates.io/crates/semver/1.0.28) | 1.0.28 | MIT OR Apache-2.0 | 33064 | Transitive |
| [serde_spanned](https://crates.io/crates/serde_spanned/1.1.3) | 1.1.3 | MIT OR Apache-2.0 | 11176 | Transitive |
| [sha2](https://crates.io/crates/sha2/0.10.9) | 0.10.9 | MIT OR Apache-2.0 | 29271 | Transitive |
| [signature](https://crates.io/crates/signature/2.2.0) | 2.2.0 | Apache-2.0 OR MIT | 15531 | Transitive |
| [smol_str](https://crates.io/crates/smol_str/0.2.2) | 0.2.2 | MIT OR Apache-2.0 | 15840 | Transitive |
| [socket2](https://crates.io/crates/socket2/0.5.10) | 0.5.10 | MIT OR Apache-2.0 | 58169 | Transitive |
| [spki](https://crates.io/crates/spki/0.7.3) | 0.7.3 | Apache-2.0 OR MIT | 16409 | Transitive |
| [stun](https://crates.io/crates/stun/0.9.0) | 0.9.0 | MIT OR Apache-2.0 | 86738 | Transitive |
| [substring](https://crates.io/crates/substring/1.4.5) | 1.4.5 | MIT OR Apache-2.0 | 7634 | Transitive |
| [synstructure](https://crates.io/crates/synstructure/0.13.2) | 0.13.2 | MIT | 18950 | Transitive |
| [system-deps](https://crates.io/crates/system-deps/7.0.8) | 7.0.8 | MIT OR Apache-2.0 | 30092 | Transitive |
| [target-lexicon](https://crates.io/crates/target-lexicon/0.13.5) | 0.13.5 | Apache-2.0 WITH LLVM-exception | 26928 | Transitive |
| [time](https://crates.io/crates/time/0.3.55) | 0.3.55 | MIT OR Apache-2.0 | 279955 | Laptop cache |
| [time-core](https://crates.io/crates/time-core/0.1.9) | 0.1.9 | MIT OR Apache-2.0 | 10320 | Laptop cache |
| [time-macros](https://crates.io/crates/time-macros/0.2.32) | 0.2.32 | MIT OR Apache-2.0 | 33664 | Transitive |
| [tokio-util](https://crates.io/crates/tokio-util/0.7.20) | 0.7.20 | MIT | 149783 | Transitive |
| [toml](https://crates.io/crates/toml/1.2.3+spec-1.1.0) | 1.2.3+spec-1.1.0 | MIT OR Apache-2.0 | 57827 | Transitive |
| [toml_datetime](https://crates.io/crates/toml_datetime/1.1.3+spec-1.1.0) | 1.1.3+spec-1.1.0 | MIT OR Apache-2.0 | 18227 | Transitive |
| [toml_edit](https://crates.io/crates/toml_edit/0.25.22+spec-1.1.0) | 0.25.22+spec-1.1.0 | MIT OR Apache-2.0 | 69040 | Transitive |
| [toml_parser](https://crates.io/crates/toml_parser/1.1.7+spec-1.1.0) | 1.1.7+spec-1.1.0 | MIT OR Apache-2.0 | 36690 | Transitive |
| [toml_writer](https://crates.io/crates/toml_writer/1.2.0+spec-1.1.0) | 1.2.0+spec-1.1.0 | MIT OR Apache-2.0 | 19388 | Cargo resolution |
| [turn](https://crates.io/crates/turn/0.11.0) | 0.11.0 | MIT OR Apache-2.0 | 109973 | Transitive |
| [universal-hash](https://crates.io/crates/universal-hash/0.5.1) | 0.5.1 | MIT OR Apache-2.0 | 9146 | Transitive |
| [uuid](https://crates.io/crates/uuid/1.30.0) | 1.30.0 | Apache-2.0 OR MIT | 69341 | Transitive |
| [version-compare](https://crates.io/crates/version-compare/0.2.2) | 0.2.2 | MIT | 14479 | Transitive |
| [waitgroup](https://crates.io/crates/waitgroup/0.1.2) | 0.1.2 | Apache-2.0 | 6154 | Transitive |
| [webrtc](https://crates.io/crates/webrtc/0.14.0) | 0.14.0 | MIT OR Apache-2.0 | 196947 | Direct |
| [webrtc-data](https://crates.io/crates/webrtc-data/0.12.0) | 0.12.0 | MIT OR Apache-2.0 | 63029 | Transitive |
| [webrtc-ice](https://crates.io/crates/webrtc-ice/0.14.0) | 0.14.0 | MIT OR Apache-2.0 | 138911 | Transitive |
| [webrtc-mdns](https://crates.io/crates/webrtc-mdns/0.10.0) | 0.10.0 | MIT OR Apache-2.0 | 75471 | Transitive |
| [webrtc-media](https://crates.io/crates/webrtc-media/0.11.0) | 0.11.0 | MIT OR Apache-2.0 | 78403 | Transitive |
| [webrtc-sctp](https://crates.io/crates/webrtc-sctp/0.13.0) | 0.13.0 | MIT OR Apache-2.0 | 139847 | Transitive |
| [webrtc-srtp](https://crates.io/crates/webrtc-srtp/0.16.0) | 0.16.0 | MIT OR Apache-2.0 | 76774 | Transitive |
| [webrtc-util](https://crates.io/crates/webrtc-util/0.12.0) | 0.12.0 | MIT OR Apache-2.0 | 103625 | Transitive |
| [winnow](https://crates.io/crates/winnow/1.0.5) | 1.0.5 | MIT | 188758 | Transitive |
| [x25519-dalek](https://crates.io/crates/x25519-dalek/2.0.1) | 2.0.1 | BSD-3-Clause | 87820 | Transitive |
| [x509-parser](https://crates.io/crates/x509-parser/0.16.0) | 0.16.0 | MIT OR Apache-2.0 | 92925 | Transitive |
| [yasna](https://crates.io/crates/yasna/0.5.2) | 0.5.2 | MIT OR Apache-2.0 | 34859 | Transitive |
| [zeroize_derive](https://crates.io/crates/zeroize_derive/1.5.0) | 1.5.0 | Apache-2.0 OR MIT | 12034 | Laptop cache |

## Excluded from the transfer

These entries appear in the proposed cross-platform lockfile but are outside the selected Jetson dependency tree.

- `curve25519-dalek-derive 0.1.1`
- `fiat-crypto 0.2.9`
- `redox_syscall 0.9.5`
- `winapi 0.3.9`
- `winapi-i686-pc-windows-gnu 0.4.0`
- `winapi-x86_64-pc-windows-gnu 0.4.0`
