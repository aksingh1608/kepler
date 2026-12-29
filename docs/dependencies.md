# Third-party code

Kepler's own code uses MIT. Third-party components retain their own terms. This repository distributes source. It does not include model weights, a Jetson system image, SDK binaries or linked executables.

The [vendored ICE patch](../vendor/webrtc-ice/KEPLER.md) includes the original [MIT](../vendor/webrtc-ice/LICENSE-MIT) and [Apache-2.0](../vendor/webrtc-ice/LICENSE-APACHE) licences. The [site viewer](../site/viewer.js) is part of Kepler and uses the browser's WebGL API.

The table covers distinct registry releases pinned by the [workspace](../Cargo.lock) and [ESP32 firmware](../firmware/laser/Cargo.lock), including optional and platform-specific packages. Sources are the package manifests, archive inventories, Rust toolchain notices and registry metadata. A slash in older declarations indicates alternatives. Preserve notices when redistributing third-party code. Check redistribution terms separately for binaries, models and native libraries.

| Package | Version | Declared licence |
|---|---|---|
| [adler2](https://crates.io/crates/adler2/2.0.1) | 2.0.1 | 0BSD OR MIT OR Apache-2.0 |
| [aead](https://crates.io/crates/aead/0.5.2) | 0.5.2 | MIT OR Apache-2.0 |
| [aes](https://crates.io/crates/aes/0.8.4) | 0.8.4 | MIT OR Apache-2.0 |
| [aes](https://crates.io/crates/aes/0.9.4) | 0.9.4 | MIT OR Apache-2.0 |
| [aes-gcm](https://crates.io/crates/aes-gcm/0.10.3) | 0.10.3 | Apache-2.0 OR MIT |
| [aho-corasick](https://crates.io/crates/aho-corasick/1.1.5) | 1.1.5 | Unlicense OR MIT |
| [aligned](https://crates.io/crates/aligned/0.4.3) | 0.4.3 | MIT OR Apache-2.0 |
| [anyhow](https://crates.io/crates/anyhow/1.0.105) | 1.0.105 | MIT OR Apache-2.0 |
| [arc-swap](https://crates.io/crates/arc-swap/1.9.5) | 1.9.5 | MIT OR Apache-2.0 |
| [as-slice](https://crates.io/crates/as-slice/0.2.1) | 0.2.1 | MIT OR Apache-2.0 |
| [asn1-rs](https://crates.io/crates/asn1-rs/0.6.2) | 0.6.2 | MIT OR Apache-2.0 |
| [asn1-rs-derive](https://crates.io/crates/asn1-rs-derive/0.5.1) | 0.5.1 | MIT OR Apache-2.0 |
| [asn1-rs-impl](https://crates.io/crates/asn1-rs-impl/0.2.0) | 0.2.0 | MIT/Apache-2.0 |
| [async-trait](https://crates.io/crates/async-trait/0.1.92) | 0.1.92 | MIT OR Apache-2.0 |
| [atomic-waker](https://crates.io/crates/atomic-waker/1.1.2) | 1.1.2 | Apache-2.0 OR MIT |
| [atomic_refcell](https://crates.io/crates/atomic_refcell/0.1.14) | 0.1.14 | Apache-2.0 OR MIT |
| [autocfg](https://crates.io/crates/autocfg/1.5.2) | 1.5.2 | Apache-2.0 OR MIT |
| [axum](https://crates.io/crates/axum/0.8.9) | 0.8.9 | MIT |
| [axum-core](https://crates.io/crates/axum-core/0.5.6) | 0.5.6 | MIT |
| [base16ct](https://crates.io/crates/base16ct/0.2.0) | 0.2.0 | Apache-2.0 OR MIT |
| [base64](https://crates.io/crates/base64/0.22.1) | 0.22.1 | MIT OR Apache-2.0 |
| [base64](https://crates.io/crates/base64/0.23.1) | 0.23.1 | MIT OR Apache-2.0 |
| [base64ct](https://crates.io/crates/base64ct/1.8.3) | 1.8.3 | Apache-2.0 OR MIT |
| [bincode](https://crates.io/crates/bincode/1.3.3) | 1.3.3 | MIT |
| [bindgen](https://crates.io/crates/bindgen/0.71.1) | 0.71.1 | BSD-3-Clause |
| [bitfield](https://crates.io/crates/bitfield/0.19.5) | 0.19.5 | MIT OR Apache-2.0 |
| [bitfield-macros](https://crates.io/crates/bitfield-macros/0.19.5) | 0.19.5 | MIT OR Apache-2.0 |
| [bitflags](https://crates.io/crates/bitflags/1.3.2) | 1.3.2 | MIT/Apache-2.0 |
| [bitflags](https://crates.io/crates/bitflags/2.13.2) | 2.13.2 | MIT OR Apache-2.0 |
| [block-buffer](https://crates.io/crates/block-buffer/0.10.4) | 0.10.4 | MIT OR Apache-2.0 |
| [block-buffer](https://crates.io/crates/block-buffer/0.12.3) | 0.12.3 | MIT OR Apache-2.0 |
| [block-device-driver](https://crates.io/crates/block-device-driver/0.2.0) | 0.2.0 | MIT |
| [block-padding](https://crates.io/crates/block-padding/0.3.3) | 0.3.3 | MIT OR Apache-2.0 |
| [bumpalo](https://crates.io/crates/bumpalo/3.20.4) | 3.20.4 | MIT OR Apache-2.0 |
| [bytemuck](https://crates.io/crates/bytemuck/1.25.2) | 1.25.2 | Zlib OR Apache-2.0 OR MIT |
| [byteorder](https://crates.io/crates/byteorder/1.5.1) | 1.5.1 | Unlicense OR MIT |
| [byteorder-lite](https://crates.io/crates/byteorder-lite/0.1.0) | 0.1.0 | Unlicense OR MIT |
| [bytes](https://crates.io/crates/bytes/1.12.2) | 1.12.2 | MIT |
| [bzip2](https://crates.io/crates/bzip2/0.4.4) | 0.4.4 | MIT/Apache-2.0 |
| [bzip2](https://crates.io/crates/bzip2/0.6.1) | 0.6.1 | MIT OR Apache-2.0 |
| [bzip2-sys](https://crates.io/crates/bzip2-sys/0.1.13+1.0.8) | 0.1.13+1.0.8 | MIT/Apache-2.0 |
| [cbc](https://crates.io/crates/cbc/0.1.2) | 0.1.2 | MIT OR Apache-2.0 |
| [cc](https://crates.io/crates/cc/1.15.0) | 1.15.0 | MIT OR Apache-2.0 |
| [ccm](https://crates.io/crates/ccm/0.5.0) | 0.5.0 | Apache-2.0 OR MIT |
| [cexpr](https://crates.io/crates/cexpr/0.6.0) | 0.6.0 | Apache-2.0/MIT |
| [cfg-expr](https://crates.io/crates/cfg-expr/0.20.11) | 0.20.11 | MIT OR Apache-2.0 |
| [cfg-if](https://crates.io/crates/cfg-if/1.0.5) | 1.0.5 | MIT OR Apache-2.0 |
| [cfg_aliases](https://crates.io/crates/cfg_aliases/0.2.2) | 0.2.2 | MIT |
| [chacha20](https://crates.io/crates/chacha20/0.10.2) | 0.10.2 | MIT OR Apache-2.0 |
| [chacha20](https://crates.io/crates/chacha20/0.9.1) | 0.9.1 | Apache-2.0 OR MIT |
| [chacha20poly1305](https://crates.io/crates/chacha20poly1305/0.10.1) | 0.10.1 | Apache-2.0 OR MIT |
| [cipher](https://crates.io/crates/cipher/0.4.4) | 0.4.4 | MIT OR Apache-2.0 |
| [cipher](https://crates.io/crates/cipher/0.5.3) | 0.5.3 | MIT OR Apache-2.0 |
| [clang-sys](https://crates.io/crates/clang-sys/1.9.1) | 1.9.1 | Apache-2.0 |
| [cmov](https://crates.io/crates/cmov/0.5.4) | 0.5.4 | Apache-2.0 OR MIT |
| [const-oid](https://crates.io/crates/const-oid/0.10.3) | 0.10.3 | Apache-2.0 OR MIT |
| [const-oid](https://crates.io/crates/const-oid/0.9.6) | 0.9.6 | Apache-2.0 OR MIT |
| [constant_time_eq](https://crates.io/crates/constant_time_eq/0.6.2) | 0.6.2 | CC0-1.0 OR MIT-0 OR Apache-2.0 |
| [core-foundation](https://crates.io/crates/core-foundation/0.10.1) | 0.10.1 | MIT OR Apache-2.0 |
| [core-foundation-sys](https://crates.io/crates/core-foundation-sys/0.8.7) | 0.8.7 | MIT OR Apache-2.0 |
| [cpubits](https://crates.io/crates/cpubits/0.1.1) | 0.1.1 | MIT OR Apache-2.0 |
| [cpufeatures](https://crates.io/crates/cpufeatures/0.2.17) | 0.2.17 | MIT OR Apache-2.0 |
| [cpufeatures](https://crates.io/crates/cpufeatures/0.3.2) | 0.3.2 | MIT OR Apache-2.0 |
| [crc](https://crates.io/crates/crc/3.4.0) | 3.4.0 | MIT OR Apache-2.0 |
| [crc-catalog](https://crates.io/crates/crc-catalog/2.5.0) | 2.5.0 | MIT OR Apache-2.0 |
| [crc32fast](https://crates.io/crates/crc32fast/1.5.6) | 1.5.6 | MIT OR Apache-2.0 |
| [critical-section](https://crates.io/crates/critical-section/1.2.0) | 1.2.0 | MIT OR Apache-2.0 |
| [crypto-bigint](https://crates.io/crates/crypto-bigint/0.5.5) | 0.5.5 | Apache-2.0 OR MIT |
| [crypto-common](https://crates.io/crates/crypto-common/0.1.7) | 0.1.7 | MIT OR Apache-2.0 |
| [crypto-common](https://crates.io/crates/crypto-common/0.2.2) | 0.2.2 | MIT OR Apache-2.0 |
| [ctr](https://crates.io/crates/ctr/0.9.2) | 0.9.2 | MIT OR Apache-2.0 |
| [ctutils](https://crates.io/crates/ctutils/0.4.9) | 0.4.9 | Apache-2.0 OR MIT |
| [curve25519-dalek](https://crates.io/crates/curve25519-dalek/4.1.3) | 4.1.3 | BSD-3-Clause |
| [curve25519-dalek-derive](https://crates.io/crates/curve25519-dalek-derive/0.1.1) | 0.1.1 | MIT/Apache-2.0 |
| [darling](https://crates.io/crates/darling/0.21.3) | 0.21.3 | MIT |
| [darling](https://crates.io/crates/darling/0.24.1) | 0.24.1 | MIT |
| [darling_core](https://crates.io/crates/darling_core/0.21.3) | 0.21.3 | MIT |
| [darling_core](https://crates.io/crates/darling_core/0.24.1) | 0.24.1 | MIT |
| [darling_macro](https://crates.io/crates/darling_macro/0.21.3) | 0.21.3 | MIT |
| [darling_macro](https://crates.io/crates/darling_macro/0.24.1) | 0.24.1 | MIT |
| [data-encoding](https://crates.io/crates/data-encoding/2.11.1) | 2.11.1 | MIT |
| [deflate64](https://crates.io/crates/deflate64/0.1.12) | 0.1.12 | MIT |
| [delegate](https://crates.io/crates/delegate/0.13.5) | 0.13.5 | MIT OR Apache-2.0 |
| [der](https://crates.io/crates/der/0.7.10) | 0.7.10 | Apache-2.0 OR MIT |
| [der-parser](https://crates.io/crates/der-parser/9.0.0) | 9.0.0 | MIT/Apache-2.0 |
| [deranged](https://crates.io/crates/deranged/0.5.9) | 0.5.9 | MIT OR Apache-2.0 |
| [digest](https://crates.io/crates/digest/0.10.7) | 0.10.7 | MIT OR Apache-2.0 |
| [digest](https://crates.io/crates/digest/0.11.3) | 0.11.3 | MIT OR Apache-2.0 |
| [displaydoc](https://crates.io/crates/displaydoc/0.2.7) | 0.2.7 | MIT OR Apache-2.0 |
| [document-features](https://crates.io/crates/document-features/0.2.12) | 0.2.12 | MIT OR Apache-2.0 |
| [dotenvy](https://crates.io/crates/dotenvy/0.15.7) | 0.15.7 | MIT |
| [dtls](https://crates.io/crates/dtls/0.13.0) | 0.13.0 | MIT OR Apache-2.0 |
| [ecdsa](https://crates.io/crates/ecdsa/0.16.9) | 0.16.9 | Apache-2.0 OR MIT |
| [either](https://crates.io/crates/either/1.19.0) | 1.19.0 | MIT OR Apache-2.0 |
| [elliptic-curve](https://crates.io/crates/elliptic-curve/0.13.8) | 0.13.8 | Apache-2.0 OR MIT |
| [embassy-futures](https://crates.io/crates/embassy-futures/0.1.2) | 0.1.2 | MIT OR Apache-2.0 |
| [embassy-sync](https://crates.io/crates/embassy-sync/0.8.0) | 0.8.0 | MIT OR Apache-2.0 |
| [embassy-sync](https://crates.io/crates/embassy-sync/0.9.0) | 0.9.0 | MIT OR Apache-2.0 |
| [embassy-time](https://crates.io/crates/embassy-time/0.5.2) | 0.5.2 | MIT OR Apache-2.0 |
| [embassy-time-driver](https://crates.io/crates/embassy-time-driver/0.2.3) | 0.2.3 | MIT OR Apache-2.0 |
| [embassy-usb-driver](https://crates.io/crates/embassy-usb-driver/0.3.0) | 0.3.0 | MIT OR Apache-2.0 |
| [embassy-usb-synopsys-otg](https://crates.io/crates/embassy-usb-synopsys-otg/0.5.0) | 0.5.0 | MIT OR Apache-2.0 |
| [embedded-hal](https://crates.io/crates/embedded-hal/0.2.7) | 0.2.7 | MIT OR Apache-2.0 |
| [embedded-hal](https://crates.io/crates/embedded-hal/1.0.0) | 1.0.0 | MIT OR Apache-2.0 |
| [embedded-hal-async](https://crates.io/crates/embedded-hal-async/1.0.0) | 1.0.0 | MIT OR Apache-2.0 |
| [embedded-io](https://crates.io/crates/embedded-io/0.7.1) | 0.7.1 | MIT OR Apache-2.0 |
| [embedded-io-async](https://crates.io/crates/embedded-io-async/0.7.0) | 0.7.0 | MIT OR Apache-2.0 |
| [enumset](https://crates.io/crates/enumset/1.1.15) | 1.1.15 | MIT/Apache-2.0 |
| [enumset_derive](https://crates.io/crates/enumset_derive/0.15.1) | 0.15.1 | MIT/Apache-2.0 |
| [equivalent](https://crates.io/crates/equivalent/1.0.3) | 1.0.3 | Apache-2.0 OR MIT |
| [errno](https://crates.io/crates/errno/0.3.15) | 0.3.15 | MIT OR Apache-2.0 |
| [esp-bootloader-esp-idf](https://crates.io/crates/esp-bootloader-esp-idf/0.7.0) | 0.7.0 | MIT OR Apache-2.0 |
| [esp-config](https://crates.io/crates/esp-config/0.9.0) | 0.9.0 | MIT OR Apache-2.0 |
| [esp-hal](https://crates.io/crates/esp-hal/1.3.0) | 1.3.0 | MIT OR Apache-2.0 |
| [esp-hal-procmacros](https://crates.io/crates/esp-hal-procmacros/0.24.0) | 0.24.0 | MIT OR Apache-2.0 |
| [esp-metadata-generated](https://crates.io/crates/esp-metadata-generated/0.7.0) | 0.7.0 | MIT OR Apache-2.0 |
| [esp-riscv-rt](https://crates.io/crates/esp-riscv-rt/0.16.0) | 0.16.0 | MIT OR Apache-2.0 |
| [esp-rom-sys](https://crates.io/crates/esp-rom-sys/0.1.6) | 0.1.6 | MIT OR Apache-2.0 |
| [esp-sync](https://crates.io/crates/esp-sync/0.4.0) | 0.4.0 | MIT OR Apache-2.0 |
| [esp32](https://crates.io/crates/esp32/0.43.0) | 0.43.0 | MIT OR Apache-2.0 |
| [esp32c2](https://crates.io/crates/esp32c2/0.32.0) | 0.32.0 | MIT OR Apache-2.0 |
| [esp32c3](https://crates.io/crates/esp32c3/0.35.0) | 0.35.0 | MIT OR Apache-2.0 |
| [esp32c5](https://crates.io/crates/esp32c5/0.5.0) | 0.5.0 | MIT OR Apache-2.0 |
| [esp32c6](https://crates.io/crates/esp32c6/0.26.0) | 0.26.0 | MIT OR Apache-2.0 |
| [esp32c61](https://crates.io/crates/esp32c61/0.6.0) | 0.6.0 | MIT OR Apache-2.0 |
| [esp32h2](https://crates.io/crates/esp32h2/0.22.0) | 0.22.0 | MIT OR Apache-2.0 |
| [esp32h4](https://crates.io/crates/esp32h4/0.1.0) | 0.1.0 | MIT OR Apache-2.0 |
| [esp32p4](https://crates.io/crates/esp32p4/0.5.0) | 0.5.0 | MIT OR Apache-2.0 |
| [esp32s2](https://crates.io/crates/esp32s2/0.34.0) | 0.34.0 | MIT OR Apache-2.0 |
| [esp32s3](https://crates.io/crates/esp32s3/0.38.0) | 0.38.0 | MIT OR Apache-2.0 |
| [esp32s31](https://crates.io/crates/esp32s31/0.4.0) | 0.4.0 | MIT OR Apache-2.0 |
| [fdeflate](https://crates.io/crates/fdeflate/0.3.7) | 0.3.7 | MIT OR Apache-2.0 |
| [ff](https://crates.io/crates/ff/0.13.1) | 0.13.1 | MIT/Apache-2.0 |
| [fiat-crypto](https://crates.io/crates/fiat-crypto/0.2.9) | 0.2.9 | MIT OR Apache-2.0 OR BSD-1-Clause |
| [filetime](https://crates.io/crates/filetime/0.2.30) | 0.2.30 | MIT/Apache-2.0 |
| [find-msvc-tools](https://crates.io/crates/find-msvc-tools/0.1.18) | 0.1.18 | MIT OR Apache-2.0 |
| [flate2](https://crates.io/crates/flate2/1.1.11) | 1.1.11 | MIT OR Apache-2.0 |
| [fnv](https://crates.io/crates/fnv/1.0.7) | 1.0.7 | Apache-2.0 / MIT |
| [font8x8](https://crates.io/crates/font8x8/0.3.1) | 0.3.1 | MIT |
| [form_urlencoded](https://crates.io/crates/form_urlencoded/1.2.3) | 1.2.3 | MIT OR Apache-2.0 |
| [fugit](https://crates.io/crates/fugit/0.5.0) | 0.5.0 | MIT OR Apache-2.0 |
| [futures](https://crates.io/crates/futures/0.3.34) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-channel](https://crates.io/crates/futures-channel/0.3.34) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-core](https://crates.io/crates/futures-core/0.3.34) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-executor](https://crates.io/crates/futures-executor/0.3.34) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-io](https://crates.io/crates/futures-io/0.3.34) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-macro](https://crates.io/crates/futures-macro/0.3.34) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-sink](https://crates.io/crates/futures-sink/0.3.34) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-task](https://crates.io/crates/futures-task/0.3.34) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-util](https://crates.io/crates/futures-util/0.3.34) | 0.3.34 | MIT OR Apache-2.0 |
| [gcd](https://crates.io/crates/gcd/2.3.0) | 2.3.0 | MIT/Apache-2.0 |
| [generic-array](https://crates.io/crates/generic-array/0.14.7) | 0.14.7 | MIT |
| [getrandom](https://crates.io/crates/getrandom/0.2.17) | 0.2.17 | MIT OR Apache-2.0 |
| [getrandom](https://crates.io/crates/getrandom/0.3.4) | 0.3.4 | MIT OR Apache-2.0 |
| [getrandom](https://crates.io/crates/getrandom/0.4.4) | 0.4.4 | MIT OR Apache-2.0 |
| [ghash](https://crates.io/crates/ghash/0.5.1) | 0.5.1 | Apache-2.0 OR MIT |
| [ghash](https://crates.io/crates/ghash/0.6.0) | 0.6.0 | Apache-2.0 OR MIT |
| [gio-sys](https://crates.io/crates/gio-sys/0.20.10) | 0.20.10 | MIT |
| [glib](https://crates.io/crates/glib/0.20.12) | 0.20.12 | MIT |
| [glib-macros](https://crates.io/crates/glib-macros/0.20.12) | 0.20.12 | MIT |
| [glib-sys](https://crates.io/crates/glib-sys/0.20.10) | 0.20.10 | MIT |
| [glob](https://crates.io/crates/glob/0.3.4) | 0.3.4 | MIT OR Apache-2.0 |
| [gobject-sys](https://crates.io/crates/gobject-sys/0.20.10) | 0.20.10 | MIT |
| [group](https://crates.io/crates/group/0.13.0) | 0.13.0 | MIT/Apache-2.0 |
| [gstreamer](https://crates.io/crates/gstreamer/0.23.7) | 0.23.7 | MIT OR Apache-2.0 |
| [gstreamer-app](https://crates.io/crates/gstreamer-app/0.23.5) | 0.23.5 | MIT OR Apache-2.0 |
| [gstreamer-app-sys](https://crates.io/crates/gstreamer-app-sys/0.23.5) | 0.23.5 | MIT |
| [gstreamer-base](https://crates.io/crates/gstreamer-base/0.23.6) | 0.23.6 | MIT OR Apache-2.0 |
| [gstreamer-base-sys](https://crates.io/crates/gstreamer-base-sys/0.23.6) | 0.23.6 | MIT |
| [gstreamer-sys](https://crates.io/crates/gstreamer-sys/0.23.6) | 0.23.6 | MIT |
| [hash32](https://crates.io/crates/hash32/0.3.1) | 0.3.1 | MIT OR Apache-2.0 |
| [hashbrown](https://crates.io/crates/hashbrown/0.17.2) | 0.17.2 | MIT OR Apache-2.0 |
| [heapless](https://crates.io/crates/heapless/0.9.4) | 0.9.4 | MIT OR Apache-2.0 |
| [heck](https://crates.io/crates/heck/0.5.0) | 0.5.0 | MIT OR Apache-2.0 |
| [hex](https://crates.io/crates/hex/0.4.3) | 0.4.3 | MIT OR Apache-2.0 |
| [hkdf](https://crates.io/crates/hkdf/0.12.4) | 0.12.4 | MIT OR Apache-2.0 |
| [hmac](https://crates.io/crates/hmac/0.12.1) | 0.12.1 | MIT OR Apache-2.0 |
| [hmac](https://crates.io/crates/hmac/0.13.0) | 0.13.0 | MIT OR Apache-2.0 |
| [http](https://crates.io/crates/http/1.6.0) | 1.6.0 | MIT OR Apache-2.0 |
| [http-body](https://crates.io/crates/http-body/1.1.0) | 1.1.0 | MIT |
| [http-body-util](https://crates.io/crates/http-body-util/0.1.5) | 0.1.5 | MIT |
| [httparse](https://crates.io/crates/httparse/1.10.1) | 1.10.1 | MIT OR Apache-2.0 |
| [httpdate](https://crates.io/crates/httpdate/1.0.4) | 1.0.4 | MIT OR Apache-2.0 |
| [hybrid-array](https://crates.io/crates/hybrid-array/0.4.16) | 0.4.16 | MIT OR Apache-2.0 |
| [hyper](https://crates.io/crates/hyper/1.13.1) | 1.13.1 | MIT |
| [hyper-rustls](https://crates.io/crates/hyper-rustls/0.27.11) | 0.27.11 | Apache-2.0 OR ISC OR MIT |
| [hyper-util](https://crates.io/crates/hyper-util/0.1.22) | 0.1.22 | MIT |
| [icu_collections](https://crates.io/crates/icu_collections/2.4.0) | 2.4.0 | Unicode-3.0 |
| [icu_locale_core](https://crates.io/crates/icu_locale_core/2.4.0) | 2.4.0 | Unicode-3.0 |
| [icu_normalizer](https://crates.io/crates/icu_normalizer/2.4.0) | 2.4.0 | Unicode-3.0 |
| [icu_normalizer_data](https://crates.io/crates/icu_normalizer_data/2.4.0) | 2.4.0 | Unicode-3.0 |
| [icu_properties](https://crates.io/crates/icu_properties/2.4.0) | 2.4.0 | Unicode-3.0 |
| [icu_properties_data](https://crates.io/crates/icu_properties_data/2.4.0) | 2.4.0 | Unicode-3.0 |
| [icu_provider](https://crates.io/crates/icu_provider/2.4.0) | 2.4.0 | Unicode-3.0 |
| [ident_case](https://crates.io/crates/ident_case/1.0.1) | 1.0.1 | MIT/Apache-2.0 |
| [idna](https://crates.io/crates/idna/1.1.0) | 1.1.0 | MIT OR Apache-2.0 |
| [idna_adapter](https://crates.io/crates/idna_adapter/1.2.2) | 1.2.2 | Apache-2.0 OR MIT |
| [image](https://crates.io/crates/image/0.25.10) | 0.25.10 | MIT OR Apache-2.0 |
| [indexmap](https://crates.io/crates/indexmap/2.15.0) | 2.15.0 | Apache-2.0 OR MIT |
| [indoc](https://crates.io/crates/indoc/2.0.9) | 2.0.9 | MIT OR Apache-2.0 |
| [inout](https://crates.io/crates/inout/0.1.4) | 0.1.4 | MIT OR Apache-2.0 |
| [inout](https://crates.io/crates/inout/0.2.6) | 0.2.6 | MIT OR Apache-2.0 |
| [instability](https://crates.io/crates/instability/0.3.14) | 0.3.14 | MIT |
| [interceptor](https://crates.io/crates/interceptor/0.15.0) | 0.15.0 | MIT OR Apache-2.0 |
| [io-kit-sys](https://crates.io/crates/io-kit-sys/0.4.1) | 0.4.1 | MIT / Apache-2.0 |
| [ipnet](https://crates.io/crates/ipnet/2.12.3) | 2.12.3 | MIT OR Apache-2.0 |
| [itertools](https://crates.io/crates/itertools/0.13.0) | 0.13.0 | MIT OR Apache-2.0 |
| [itertools](https://crates.io/crates/itertools/0.14.0) | 0.14.0 | MIT OR Apache-2.0 |
| [itoa](https://crates.io/crates/itoa/1.0.19) | 1.0.19 | MIT OR Apache-2.0 |
| [jiff](https://crates.io/crates/jiff/0.2.46) | 0.2.46 | Unlicense OR MIT |
| [jiff-core](https://crates.io/crates/jiff-core/0.1.8) | 0.1.8 | Unlicense OR MIT |
| [jiff-static](https://crates.io/crates/jiff-static/0.2.46) | 0.2.46 | Unlicense OR MIT |
| [jobserver](https://crates.io/crates/jobserver/0.1.36) | 0.1.36 | MIT OR Apache-2.0 |
| [jpeg-encoder](https://crates.io/crates/jpeg-encoder/0.7.1) | 0.7.1 | (MIT OR Apache-2.0) AND IJG |
| [js-sys](https://crates.io/crates/js-sys/0.3.107) | 0.3.107 | MIT OR Apache-2.0 |
| [lazy_static](https://crates.io/crates/lazy_static/1.5.1) | 1.5.1 | MIT OR Apache-2.0 |
| [libbz2-rs-sys](https://crates.io/crates/libbz2-rs-sys/0.2.8) | 0.2.8 | bzip2-1.0.6 |
| [libc](https://crates.io/crates/libc/0.2.192) | 0.2.192 | MIT OR Apache-2.0 |
| [libloading](https://crates.io/crates/libloading/0.8.9) | 0.8.9 | ISC |
| [libloading](https://crates.io/crates/libloading/0.9.1) | 0.9.1 | ISC |
| [linux-raw-sys](https://crates.io/crates/linux-raw-sys/0.12.1) | 0.12.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| [litemap](https://crates.io/crates/litemap/0.8.3) | 0.8.3 | Unicode-3.0 |
| [litrs](https://crates.io/crates/litrs/1.1.0) | 1.1.0 | MIT OR Apache-2.0 |
| [lock_api](https://crates.io/crates/lock_api/0.5.0) | 0.5.0 | MIT OR Apache-2.0 |
| [log](https://crates.io/crates/log/0.4.35) | 0.4.35 | MIT OR Apache-2.0 |
| [lru-slab](https://crates.io/crates/lru-slab/0.1.3) | 0.1.3 | MIT OR Apache-2.0 OR Zlib |
| [lzma-rust2](https://crates.io/crates/lzma-rust2/0.26.1) | 0.26.1 | Apache-2.0 |
| [mach2](https://crates.io/crates/mach2/0.4.3) | 0.4.3 | BSD-2-Clause OR MIT OR Apache-2.0 |
| [matchers](https://crates.io/crates/matchers/0.2.0) | 0.2.0 | MIT |
| [matchit](https://crates.io/crates/matchit/0.8.4) | 0.8.4 | MIT AND BSD-3-Clause |
| [matrixmultiply](https://crates.io/crates/matrixmultiply/0.3.11) | 0.3.11 | MIT/Apache-2.0 |
| [md-5](https://crates.io/crates/md-5/0.10.6) | 0.10.6 | MIT OR Apache-2.0 |
| [memchr](https://crates.io/crates/memchr/2.8.4) | 2.8.4 | Unlicense OR MIT |
| [memoffset](https://crates.io/crates/memoffset/0.7.1) | 0.7.1 | MIT |
| [mime](https://crates.io/crates/mime/0.3.18) | 0.3.18 | MIT OR Apache-2.0 |
| [mime_guess](https://crates.io/crates/mime_guess/2.0.5) | 2.0.5 | MIT |
| [minimal-lexical](https://crates.io/crates/minimal-lexical/0.2.1) | 0.2.1 | MIT/Apache-2.0 |
| [miniz_oxide](https://crates.io/crates/miniz_oxide/0.8.9) | 0.8.9 | MIT OR Zlib OR Apache-2.0 |
| [miniz_oxide](https://crates.io/crates/miniz_oxide/0.9.1) | 0.9.1 | MIT OR Zlib OR Apache-2.0 |
| [mio](https://crates.io/crates/mio/1.2.6) | 1.2.6 | MIT |
| [moxcms](https://crates.io/crates/moxcms/0.8.2) | 0.8.2 | BSD-3-Clause OR Apache-2.0 |
| [muldiv](https://crates.io/crates/muldiv/1.0.1) | 1.0.1 | MIT |
| [mutex-traits](https://crates.io/crates/mutex-traits/1.0.1) | 1.0.1 | MIT OR Apache-2.0 |
| [nb](https://crates.io/crates/nb/0.1.3) | 0.1.3 | MIT OR Apache-2.0 |
| [nb](https://crates.io/crates/nb/1.1.0) | 1.1.0 | MIT OR Apache-2.0 |
| [ndarray](https://crates.io/crates/ndarray/0.17.2) | 0.17.2 | MIT OR Apache-2.0 |
| [nix](https://crates.io/crates/nix/0.26.4) | 0.26.4 | MIT |
| [nix](https://crates.io/crates/nix/0.32.0) | 0.32.0 | MIT |
| [nom](https://crates.io/crates/nom/7.1.3) | 7.1.3 | MIT |
| [nu-ansi-term](https://crates.io/crates/nu-ansi-term/0.50.3) | 0.50.3 | MIT |
| [num-bigint](https://crates.io/crates/num-bigint/0.4.8) | 0.4.8 | MIT OR Apache-2.0 |
| [num-complex](https://crates.io/crates/num-complex/0.4.6) | 0.4.6 | MIT OR Apache-2.0 |
| [num-conv](https://crates.io/crates/num-conv/0.2.2) | 0.2.2 | MIT OR Apache-2.0 |
| [num-integer](https://crates.io/crates/num-integer/0.1.47) | 0.1.47 | MIT OR Apache-2.0 |
| [num-rational](https://crates.io/crates/num-rational/0.4.2) | 0.4.2 | MIT OR Apache-2.0 |
| [num-traits](https://crates.io/crates/num-traits/0.2.19) | 0.2.19 | MIT OR Apache-2.0 |
| [object](https://crates.io/crates/object/0.37.3) | 0.37.3 | Apache-2.0 OR MIT |
| [oid-registry](https://crates.io/crates/oid-registry/0.7.1) | 0.7.1 | MIT OR Apache-2.0 |
| [once_cell](https://crates.io/crates/once_cell/1.21.4) | 1.21.4 | MIT OR Apache-2.0 |
| [onnx-protobuf](https://crates.io/crates/onnx-protobuf/0.2.3) | 0.2.3 | MPL-2.0 |
| [opaque-debug](https://crates.io/crates/opaque-debug/0.3.1) | 0.3.1 | MIT OR Apache-2.0 |
| [option-operations](https://crates.io/crates/option-operations/0.5.0) | 0.5.0 | MIT/Apache-2.0 |
| [orbbec](https://crates.io/crates/orbbec/0.1.0) | 0.1.0 | MIT |
| [orbbec-sys](https://crates.io/crates/orbbec-sys/0.1.0) | 0.1.0 | MIT |
| [ort](https://crates.io/crates/ort/2.0.0-rc.11) | 2.0.0-rc.11 | MIT OR Apache-2.0 |
| [ort-sys](https://crates.io/crates/ort-sys/2.0.0-rc.11) | 2.0.0-rc.11 | MIT OR Apache-2.0 |
| [p256](https://crates.io/crates/p256/0.13.2) | 0.13.2 | Apache-2.0 OR MIT |
| [p384](https://crates.io/crates/p384/0.13.1) | 0.13.1 | Apache-2.0 OR MIT |
| [parking_lot](https://crates.io/crates/parking_lot/0.13.0) | 0.13.0 | MIT OR Apache-2.0 |
| [parking_lot_core](https://crates.io/crates/parking_lot_core/0.10.0) | 0.10.0 | MIT OR Apache-2.0 |
| [paste](https://crates.io/crates/paste/1.0.15) | 1.0.15 | MIT OR Apache-2.0 |
| [pbkdf2](https://crates.io/crates/pbkdf2/0.13.0) | 0.13.0 | MIT OR Apache-2.0 |
| [pem](https://crates.io/crates/pem/3.0.6) | 3.0.6 | MIT |
| [pem-rfc7468](https://crates.io/crates/pem-rfc7468/0.7.0) | 0.7.0 | Apache-2.0 OR MIT |
| [percent-encoding](https://crates.io/crates/percent-encoding/2.3.2) | 2.3.2 | MIT OR Apache-2.0 |
| [pin-project-lite](https://crates.io/crates/pin-project-lite/0.2.19) | 0.2.19 | Apache-2.0 OR MIT |
| [pin-utils](https://crates.io/crates/pin-utils/0.1.1) | 0.1.1 | MIT OR Apache-2.0 |
| [pkcs8](https://crates.io/crates/pkcs8/0.10.2) | 0.10.2 | Apache-2.0 OR MIT |
| [pkg-config](https://crates.io/crates/pkg-config/0.3.34) | 0.3.34 | MIT OR Apache-2.0 |
| [png](https://crates.io/crates/png/0.18.1) | 0.18.1 | MIT OR Apache-2.0 |
| [poly1305](https://crates.io/crates/poly1305/0.8.0) | 0.8.0 | Apache-2.0 OR MIT |
| [polyval](https://crates.io/crates/polyval/0.6.2) | 0.6.2 | Apache-2.0 OR MIT |
| [polyval](https://crates.io/crates/polyval/0.7.3) | 0.7.3 | Apache-2.0 OR MIT |
| [portable-atomic](https://crates.io/crates/portable-atomic/1.15.0) | 1.15.0 | Apache-2.0 OR MIT |
| [portable-atomic-util](https://crates.io/crates/portable-atomic-util/0.2.8) | 0.2.8 | Apache-2.0 OR MIT |
| [potential_utf](https://crates.io/crates/potential_utf/0.1.6) | 0.1.6 | Unicode-3.0 |
| [powerfmt](https://crates.io/crates/powerfmt/0.2.1) | 0.2.1 | MIT OR Apache-2.0 |
| [ppmd-rust](https://crates.io/crates/ppmd-rust/1.6.0) | 1.6.0 | CC0-1.0 OR MIT-0 |
| [ppv-lite86](https://crates.io/crates/ppv-lite86/0.2.21) | 0.2.21 | MIT OR Apache-2.0 |
| [prettyplease](https://crates.io/crates/prettyplease/0.2.37) | 0.2.37 | MIT OR Apache-2.0 |
| [primeorder](https://crates.io/crates/primeorder/0.13.6) | 0.13.6 | Apache-2.0 OR MIT |
| [proc-macro-crate](https://crates.io/crates/proc-macro-crate/3.5.0) | 3.5.0 | MIT OR Apache-2.0 |
| [proc-macro2](https://crates.io/crates/proc-macro2/1.0.107) | 1.0.107 | MIT OR Apache-2.0 |
| [proc-macro2](https://crates.io/crates/proc-macro2/1.0.109) | 1.0.109 | MIT OR Apache-2.0 |
| [protobuf](https://crates.io/crates/protobuf/3.4.0) | 3.4.0 | MIT |
| [protobuf-support](https://crates.io/crates/protobuf-support/3.4.0) | 3.4.0 | MIT |
| [pxfm](https://crates.io/crates/pxfm/0.2.2) | 0.2.2 | BSD-3-Clause OR Apache-2.0 |
| [quinn](https://crates.io/crates/quinn/0.11.12) | 0.11.12 | MIT OR Apache-2.0 |
| [quinn-proto](https://crates.io/crates/quinn-proto/0.11.19) | 0.11.19 | MIT OR Apache-2.0 |
| [quinn-udp](https://crates.io/crates/quinn-udp/0.5.16) | 0.5.16 | MIT OR Apache-2.0 |
| [quote](https://crates.io/crates/quote/1.0.47) | 1.0.47 | MIT OR Apache-2.0 |
| [r-efi](https://crates.io/crates/r-efi/5.3.0) | 5.3.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later |
| [r-efi](https://crates.io/crates/r-efi/7.2.0) | 7.2.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later |
| [rand](https://crates.io/crates/rand/0.10.5) | 0.10.5 | MIT OR Apache-2.0 |
| [rand](https://crates.io/crates/rand/0.9.5) | 0.9.5 | MIT OR Apache-2.0 |
| [rand_chacha](https://crates.io/crates/rand_chacha/0.9.0) | 0.9.0 | MIT OR Apache-2.0 |
| [rand_core](https://crates.io/crates/rand_core/0.10.1) | 0.10.1 | MIT OR Apache-2.0 |
| [rand_core](https://crates.io/crates/rand_core/0.6.4) | 0.6.4 | MIT OR Apache-2.0 |
| [rand_core](https://crates.io/crates/rand_core/0.9.5) | 0.9.5 | MIT OR Apache-2.0 |
| [rand_pcg](https://crates.io/crates/rand_pcg/0.10.3) | 0.10.3 | MIT OR Apache-2.0 |
| [rawpointer](https://crates.io/crates/rawpointer/0.2.1) | 0.2.1 | MIT/Apache-2.0 |
| [rcgen](https://crates.io/crates/rcgen/0.13.2) | 0.13.2 | MIT OR Apache-2.0 |
| [redox_syscall](https://crates.io/crates/redox_syscall/0.9.5) | 0.9.5 | MIT |
| [regex](https://crates.io/crates/regex/1.13.2) | 1.13.2 | MIT OR Apache-2.0 |
| [regex-automata](https://crates.io/crates/regex-automata/0.4.19) | 0.4.19 | MIT OR Apache-2.0 |
| [regex-syntax](https://crates.io/crates/regex-syntax/0.8.12) | 0.8.12 | MIT OR Apache-2.0 |
| [reqwest](https://crates.io/crates/reqwest/0.12.28) | 0.12.28 | MIT OR Apache-2.0 |
| [rfc6979](https://crates.io/crates/rfc6979/0.4.0) | 0.4.0 | Apache-2.0 OR MIT |
| [ring](https://crates.io/crates/ring/0.17.14) | 0.17.14 | Apache-2.0 AND ISC |
| [riscv](https://crates.io/crates/riscv/0.15.0) | 0.15.0 | ISC |
| [riscv-macros](https://crates.io/crates/riscv-macros/0.3.0) | 0.3.0 | MIT OR Apache-2.0 |
| [riscv-pac](https://crates.io/crates/riscv-pac/0.2.0) | 0.2.0 | ISC |
| [riscv-rt](https://crates.io/crates/riscv-rt/0.16.0) | 0.16.0 | ISC |
| [riscv-rt-macros](https://crates.io/crates/riscv-rt-macros/0.6.1) | 0.6.1 | MIT OR Apache-2.0 |
| [riscv-target-parser](https://crates.io/crates/riscv-target-parser/0.1.3) | 0.1.3 | ISC |
| [rtcp](https://crates.io/crates/rtcp/0.14.0) | 0.14.0 | MIT OR Apache-2.0 |
| [rtp](https://crates.io/crates/rtp/0.14.0) | 0.14.0 | MIT OR Apache-2.0 |
| [rustc-hash](https://crates.io/crates/rustc-hash/2.1.5) | 2.1.5 | Apache-2.0 OR MIT |
| [rustc_version](https://crates.io/crates/rustc_version/0.4.1) | 0.4.1 | MIT OR Apache-2.0 |
| [rusticata-macros](https://crates.io/crates/rusticata-macros/4.1.0) | 4.1.0 | MIT/Apache-2.0 |
| [rustix](https://crates.io/crates/rustix/1.1.6) | 1.1.6 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| [rustls](https://crates.io/crates/rustls/0.23.49) | 0.23.49 | Apache-2.0 OR ISC OR MIT |
| [rustls-pki-types](https://crates.io/crates/rustls-pki-types/1.16.0) | 1.16.0 | MIT OR Apache-2.0 |
| [rustls-webpki](https://crates.io/crates/rustls-webpki/0.103.17) | 0.103.17 | ISC |
| [rustversion](https://crates.io/crates/rustversion/1.0.23) | 1.0.23 | MIT OR Apache-2.0 |
| [ryu](https://crates.io/crates/ryu/1.0.23) | 1.0.23 | Apache-2.0 OR BSL-1.0 |
| [scopeguard](https://crates.io/crates/scopeguard/1.2.0) | 1.2.0 | MIT OR Apache-2.0 |
| [sdio](https://crates.io/crates/sdio/0.5.4) | 0.5.4 | MIT OR Apache-2.0 |
| [sdp](https://crates.io/crates/sdp/0.10.0) | 0.10.0 | MIT OR Apache-2.0 |
| [sec1](https://crates.io/crates/sec1/0.7.3) | 0.7.3 | Apache-2.0 OR MIT |
| [semver](https://crates.io/crates/semver/1.0.28) | 1.0.28 | MIT OR Apache-2.0 |
| [serde](https://crates.io/crates/serde/1.0.230) | 1.0.230 | MIT OR Apache-2.0 |
| [serde_core](https://crates.io/crates/serde_core/1.0.230) | 1.0.230 | MIT OR Apache-2.0 |
| [serde_derive](https://crates.io/crates/serde_derive/1.0.230) | 1.0.230 | MIT OR Apache-2.0 |
| [serde_json](https://crates.io/crates/serde_json/1.0.157) | 1.0.157 | MIT OR Apache-2.0 |
| [serde_path_to_error](https://crates.io/crates/serde_path_to_error/0.1.20) | 0.1.20 | MIT OR Apache-2.0 |
| [serde_spanned](https://crates.io/crates/serde_spanned/0.6.9) | 0.6.9 | MIT OR Apache-2.0 |
| [serde_spanned](https://crates.io/crates/serde_spanned/1.1.3) | 1.1.3 | MIT OR Apache-2.0 |
| [serde_urlencoded](https://crates.io/crates/serde_urlencoded/0.7.1) | 0.7.1 | MIT/Apache-2.0 |
| [serde_yaml](https://crates.io/crates/serde_yaml/0.9.34+deprecated) | 0.9.34+deprecated | MIT OR Apache-2.0 |
| [serialport](https://crates.io/crates/serialport/4.10.1) | 4.10.1 | MPL-2.0 |
| [sha1](https://crates.io/crates/sha1/0.10.7) | 0.10.7 | MIT OR Apache-2.0 |
| [sha1](https://crates.io/crates/sha1/0.11.0) | 0.11.0 | MIT OR Apache-2.0 |
| [sha2](https://crates.io/crates/sha2/0.10.9) | 0.10.9 | MIT OR Apache-2.0 |
| [sha2](https://crates.io/crates/sha2/0.11.3) | 0.11.3 | MIT OR Apache-2.0 |
| [sharded-slab](https://crates.io/crates/sharded-slab/0.1.7) | 0.1.7 | MIT |
| [sherpa-onnx](https://crates.io/crates/sherpa-onnx/2.0.4) | 2.0.4 | Apache-2.0 |
| [sherpa-onnx-sys](https://crates.io/crates/sherpa-onnx-sys/2.0.4) | 2.0.4 | Apache-2.0 |
| [shlex](https://crates.io/crates/shlex/1.3.0) | 1.3.0 | MIT OR Apache-2.0 |
| [shlex](https://crates.io/crates/shlex/2.0.1) | 2.0.1 | MIT OR Apache-2.0 |
| [signal-hook-registry](https://crates.io/crates/signal-hook-registry/1.4.9) | 1.4.9 | MIT OR Apache-2.0 |
| [signature](https://crates.io/crates/signature/2.2.0) | 2.2.0 | Apache-2.0 OR MIT |
| [simd-adler32](https://crates.io/crates/simd-adler32/0.3.10) | 0.3.10 | MIT |
| [slab](https://crates.io/crates/slab/0.4.12) | 0.4.12 | MIT |
| [smallvec](https://crates.io/crates/smallvec/1.16.7) | 1.16.7 | MIT OR Apache-2.0 |
| [smol_str](https://crates.io/crates/smol_str/0.2.2) | 0.2.2 | MIT OR Apache-2.0 |
| [socket2](https://crates.io/crates/socket2/0.5.10) | 0.5.10 | MIT OR Apache-2.0 |
| [socket2](https://crates.io/crates/socket2/0.6.7) | 0.6.7 | MIT OR Apache-2.0 |
| [somni-expr](https://crates.io/crates/somni-expr/0.3.2) | 0.3.2 | MIT OR Apache-2.0 |
| [somni-parser](https://crates.io/crates/somni-parser/0.3.1) | 0.3.1 | MIT OR Apache-2.0 |
| [somni-template](https://crates.io/crates/somni-template/0.3.2) | 0.3.2 | MIT OR Apache-2.0 |
| [spki](https://crates.io/crates/spki/0.7.3) | 0.7.3 | Apache-2.0 OR MIT |
| [stable_deref_trait](https://crates.io/crates/stable_deref_trait/1.2.1) | 1.2.1 | MIT OR Apache-2.0 |
| [static_cell](https://crates.io/crates/static_cell/2.1.1) | 2.1.1 | MIT OR Apache-2.0 |
| [strsim](https://crates.io/crates/strsim/0.11.1) | 0.11.1 | MIT |
| [strum](https://crates.io/crates/strum/0.27.2) | 0.27.2 | MIT |
| [strum_macros](https://crates.io/crates/strum_macros/0.27.2) | 0.27.2 | MIT |
| [stun](https://crates.io/crates/stun/0.9.0) | 0.9.0 | MIT OR Apache-2.0 |
| [substring](https://crates.io/crates/substring/1.4.5) | 1.4.5 | MIT OR Apache-2.0 |
| [subtle](https://crates.io/crates/subtle/2.6.1) | 2.6.1 | BSD-3-Clause |
| [syn](https://crates.io/crates/syn/2.0.119) | 2.0.119 | MIT OR Apache-2.0 |
| [syn](https://crates.io/crates/syn/3.0.10) | 3.0.10 | MIT OR Apache-2.0 |
| [sync_wrapper](https://crates.io/crates/sync_wrapper/1.0.3) | 1.0.3 | Apache-2.0 |
| [synstructure](https://crates.io/crates/synstructure/0.13.2) | 0.13.2 | MIT |
| [synstructure](https://crates.io/crates/synstructure/0.14.0) | 0.14.0 | MIT |
| [system-deps](https://crates.io/crates/system-deps/7.0.8) | 7.0.8 | MIT OR Apache-2.0 |
| [tar](https://crates.io/crates/tar/0.4.47) | 0.4.47 | MIT OR Apache-2.0 |
| [target-lexicon](https://crates.io/crates/target-lexicon/0.13.5) | 0.13.5 | Apache-2.0 WITH LLVM-exception |
| [tensorrt-infer](https://crates.io/crates/tensorrt-infer/0.1.0) | 0.1.0 | MIT |
| [tensorrt-infer-sys](https://crates.io/crates/tensorrt-infer-sys/0.1.0) | 0.1.0 | MIT |
| [termcolor](https://crates.io/crates/termcolor/1.4.1) | 1.4.1 | Unlicense OR MIT |
| [thiserror](https://crates.io/crates/thiserror/1.0.69) | 1.0.69 | MIT OR Apache-2.0 |
| [thiserror](https://crates.io/crates/thiserror/2.0.21) | 2.0.21 | MIT OR Apache-2.0 |
| [thiserror-impl](https://crates.io/crates/thiserror-impl/1.0.69) | 1.0.69 | MIT OR Apache-2.0 |
| [thiserror-impl](https://crates.io/crates/thiserror-impl/2.0.21) | 2.0.21 | MIT OR Apache-2.0 |
| [thread_local](https://crates.io/crates/thread_local/1.1.10) | 1.1.10 | MIT OR Apache-2.0 |
| [time](https://crates.io/crates/time/0.3.55) | 0.3.55 | MIT OR Apache-2.0 |
| [time-core](https://crates.io/crates/time-core/0.1.9) | 0.1.9 | MIT OR Apache-2.0 |
| [time-macros](https://crates.io/crates/time-macros/0.2.32) | 0.2.32 | MIT OR Apache-2.0 |
| [tinystr](https://crates.io/crates/tinystr/0.8.5) | 0.8.5 | Unicode-3.0 |
| [tinyvec](https://crates.io/crates/tinyvec/1.13.3) | 1.13.3 | Zlib OR Apache-2.0 OR MIT |
| [tokio](https://crates.io/crates/tokio/1.55.0) | 1.55.0 | MIT |
| [tokio-macros](https://crates.io/crates/tokio-macros/2.7.2) | 2.7.2 | MIT |
| [tokio-rustls](https://crates.io/crates/tokio-rustls/0.26.6) | 0.26.6 | MIT OR Apache-2.0 |
| [tokio-tungstenite](https://crates.io/crates/tokio-tungstenite/0.29.0) | 0.29.0 | MIT |
| [tokio-tungstenite](https://crates.io/crates/tokio-tungstenite/0.30.0) | 0.30.0 | MIT |
| [tokio-util](https://crates.io/crates/tokio-util/0.7.20) | 0.7.20 | MIT |
| [toml](https://crates.io/crates/toml/0.8.23) | 0.8.23 | MIT OR Apache-2.0 |
| [toml](https://crates.io/crates/toml/1.2.3+spec-1.1.0) | 1.2.3+spec-1.1.0 | MIT OR Apache-2.0 |
| [toml_datetime](https://crates.io/crates/toml_datetime/0.6.11) | 0.6.11 | MIT OR Apache-2.0 |
| [toml_datetime](https://crates.io/crates/toml_datetime/1.1.3+spec-1.1.0) | 1.1.3+spec-1.1.0 | MIT OR Apache-2.0 |
| [toml_edit](https://crates.io/crates/toml_edit/0.22.27) | 0.22.27 | MIT OR Apache-2.0 |
| [toml_edit](https://crates.io/crates/toml_edit/0.25.22+spec-1.1.0) | 0.25.22+spec-1.1.0 | MIT OR Apache-2.0 |
| [toml_parser](https://crates.io/crates/toml_parser/1.1.7+spec-1.1.0) | 1.1.7+spec-1.1.0 | MIT OR Apache-2.0 |
| [toml_write](https://crates.io/crates/toml_write/0.1.2) | 0.1.2 | MIT OR Apache-2.0 |
| [toml_writer](https://crates.io/crates/toml_writer/1.2.0+spec-1.1.0) | 1.2.0+spec-1.1.0 | MIT OR Apache-2.0 |
| [tower](https://crates.io/crates/tower/0.5.3) | 0.5.3 | MIT |
| [tower-http](https://crates.io/crates/tower-http/0.6.11) | 0.6.11 | MIT |
| [tower-layer](https://crates.io/crates/tower-layer/0.3.3) | 0.3.3 | MIT |
| [tower-service](https://crates.io/crates/tower-service/0.3.3) | 0.3.3 | MIT |
| [tracing](https://crates.io/crates/tracing/0.1.45) | 0.1.45 | MIT |
| [tracing-attributes](https://crates.io/crates/tracing-attributes/0.1.32) | 0.1.32 | MIT |
| [tracing-core](https://crates.io/crates/tracing-core/0.1.37) | 0.1.37 | MIT |
| [tracing-log](https://crates.io/crates/tracing-log/0.2.0) | 0.2.0 | MIT |
| [tracing-subscriber](https://crates.io/crates/tracing-subscriber/0.3.24) | 0.3.24 | MIT |
| [try-lock](https://crates.io/crates/try-lock/0.2.5) | 0.2.5 | MIT |
| [tungstenite](https://crates.io/crates/tungstenite/0.29.0) | 0.29.0 | MIT OR Apache-2.0 |
| [tungstenite](https://crates.io/crates/tungstenite/0.30.0) | 0.30.0 | MIT OR Apache-2.0 |
| [turn](https://crates.io/crates/turn/0.11.0) | 0.11.0 | MIT OR Apache-2.0 |
| [typed-path](https://crates.io/crates/typed-path/0.13.0) | 0.13.0 | MIT OR Apache-2.0 |
| [typenum](https://crates.io/crates/typenum/1.20.1) | 1.20.1 | MIT OR Apache-2.0 |
| [unescaper](https://crates.io/crates/unescaper/0.1.10) | 0.1.10 | MIT OR GPL-3.0-only |
| [unicase](https://crates.io/crates/unicase/2.10.0) | 2.10.0 | MIT OR Apache-2.0 |
| [unicode-ident](https://crates.io/crates/unicode-ident/1.0.27) | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| [universal-hash](https://crates.io/crates/universal-hash/0.5.1) | 0.5.1 | MIT OR Apache-2.0 |
| [universal-hash](https://crates.io/crates/universal-hash/0.6.1) | 0.6.1 | MIT OR Apache-2.0 |
| [unsafe-libyaml](https://crates.io/crates/unsafe-libyaml/0.2.11) | 0.2.11 | MIT |
| [untrusted](https://crates.io/crates/untrusted/0.9.0) | 0.9.0 | ISC |
| [ureq](https://crates.io/crates/ureq/2.12.1) | 2.12.1 | MIT OR Apache-2.0 |
| [url](https://crates.io/crates/url/2.5.9) | 2.5.9 | MIT OR Apache-2.0 |
| [utf8_iter](https://crates.io/crates/utf8_iter/1.1.0) | 1.1.0 | Apache-2.0 OR MIT |
| [utf_types](https://crates.io/crates/utf_types/1.0.0) | 1.0.0 | Apache-2.0 OR MIT |
| [uuid](https://crates.io/crates/uuid/1.30.0) | 1.30.0 | Apache-2.0 OR MIT |
| [valuable](https://crates.io/crates/valuable/0.1.1) | 0.1.1 | MIT |
| [vcell](https://crates.io/crates/vcell/0.1.3) | 0.1.3 | MIT OR Apache-2.0 |
| [version-compare](https://crates.io/crates/version-compare/0.2.2) | 0.2.2 | MIT |
| [version_check](https://crates.io/crates/version_check/0.9.5) | 0.9.5 | MIT/Apache-2.0 |
| [void](https://crates.io/crates/void/1.0.2) | 1.0.2 | MIT |
| [waitgroup](https://crates.io/crates/waitgroup/0.1.2) | 0.1.2 | Apache-2.0 |
| [want](https://crates.io/crates/want/0.3.2) | 0.3.2 | MIT |
| [wasi](https://crates.io/crates/wasi/0.11.1+wasi-snapshot-preview1) | 0.11.1+wasi-snapshot-preview1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| [wasip2](https://crates.io/crates/wasip2/1.0.4+wasi-0.2.12) | 1.0.4+wasi-0.2.12 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| [wasm-bindgen](https://crates.io/crates/wasm-bindgen/0.2.130) | 0.2.130 | MIT OR Apache-2.0 |
| [wasm-bindgen-futures](https://crates.io/crates/wasm-bindgen-futures/0.4.80) | 0.4.80 | MIT OR Apache-2.0 |
| [wasm-bindgen-macro](https://crates.io/crates/wasm-bindgen-macro/0.2.130) | 0.2.130 | MIT OR Apache-2.0 |
| [wasm-bindgen-macro-support](https://crates.io/crates/wasm-bindgen-macro-support/0.2.130) | 0.2.130 | MIT OR Apache-2.0 |
| [wasm-bindgen-shared](https://crates.io/crates/wasm-bindgen-shared/0.2.130) | 0.2.130 | MIT OR Apache-2.0 |
| [web-sys](https://crates.io/crates/web-sys/0.3.107) | 0.3.107 | MIT OR Apache-2.0 |
| [web-time](https://crates.io/crates/web-time/1.1.0) | 1.1.0 | MIT OR Apache-2.0 |
| [webpki-roots](https://crates.io/crates/webpki-roots/0.26.11) | 0.26.11 | CDLA-Permissive-2.0 |
| [webpki-roots](https://crates.io/crates/webpki-roots/1.0.12) | 1.0.12 | CDLA-Permissive-2.0 |
| [webrtc](https://crates.io/crates/webrtc/0.14.0) | 0.14.0 | MIT OR Apache-2.0 |
| [webrtc-data](https://crates.io/crates/webrtc-data/0.12.0) | 0.12.0 | MIT OR Apache-2.0 |
| [webrtc-mdns](https://crates.io/crates/webrtc-mdns/0.10.0) | 0.10.0 | MIT OR Apache-2.0 |
| [webrtc-media](https://crates.io/crates/webrtc-media/0.11.0) | 0.11.0 | MIT OR Apache-2.0 |
| [webrtc-sctp](https://crates.io/crates/webrtc-sctp/0.13.0) | 0.13.0 | MIT OR Apache-2.0 |
| [webrtc-srtp](https://crates.io/crates/webrtc-srtp/0.16.0) | 0.16.0 | MIT OR Apache-2.0 |
| [webrtc-util](https://crates.io/crates/webrtc-util/0.12.0) | 0.12.0 | MIT OR Apache-2.0 |
| [winapi](https://crates.io/crates/winapi/0.3.9) | 0.3.9 | MIT/Apache-2.0 |
| [winapi-i686-pc-windows-gnu](https://crates.io/crates/winapi-i686-pc-windows-gnu/0.4.0) | 0.4.0 | MIT/Apache-2.0 |
| [winapi-util](https://crates.io/crates/winapi-util/0.1.11) | 0.1.11 | Unlicense OR MIT |
| [winapi-x86_64-pc-windows-gnu](https://crates.io/crates/winapi-x86_64-pc-windows-gnu/0.4.0) | 0.4.0 | MIT/Apache-2.0 |
| [windows-link](https://crates.io/crates/windows-link/0.101.0) | 0.101.0 | MIT OR Apache-2.0 |
| [windows-link](https://crates.io/crates/windows-link/0.2.1) | 0.2.1 | MIT OR Apache-2.0 |
| [windows-sys](https://crates.io/crates/windows-sys/0.52.0) | 0.52.0 | MIT OR Apache-2.0 |
| [windows-sys](https://crates.io/crates/windows-sys/0.61.2) | 0.61.2 | MIT OR Apache-2.0 |
| [windows-targets](https://crates.io/crates/windows-targets/0.52.6) | 0.52.6 | MIT OR Apache-2.0 |
| [windows_aarch64_gnullvm](https://crates.io/crates/windows_aarch64_gnullvm/0.52.6) | 0.52.6 | MIT OR Apache-2.0 |
| [windows_aarch64_msvc](https://crates.io/crates/windows_aarch64_msvc/0.52.6) | 0.52.6 | MIT OR Apache-2.0 |
| [windows_i686_gnu](https://crates.io/crates/windows_i686_gnu/0.52.6) | 0.52.6 | MIT OR Apache-2.0 |
| [windows_i686_gnullvm](https://crates.io/crates/windows_i686_gnullvm/0.52.6) | 0.52.6 | MIT OR Apache-2.0 |
| [windows_i686_msvc](https://crates.io/crates/windows_i686_msvc/0.52.6) | 0.52.6 | MIT OR Apache-2.0 |
| [windows_x86_64_gnu](https://crates.io/crates/windows_x86_64_gnu/0.52.6) | 0.52.6 | MIT OR Apache-2.0 |
| [windows_x86_64_gnullvm](https://crates.io/crates/windows_x86_64_gnullvm/0.52.6) | 0.52.6 | MIT OR Apache-2.0 |
| [windows_x86_64_msvc](https://crates.io/crates/windows_x86_64_msvc/0.52.6) | 0.52.6 | MIT OR Apache-2.0 |
| [winnow](https://crates.io/crates/winnow/0.7.15) | 0.7.15 | MIT |
| [winnow](https://crates.io/crates/winnow/1.0.5) | 1.0.5 | MIT |
| [wit-bindgen](https://crates.io/crates/wit-bindgen/0.57.1) | 0.57.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| [writeable](https://crates.io/crates/writeable/0.6.4) | 0.6.4 | Unicode-3.0 |
| [x25519-dalek](https://crates.io/crates/x25519-dalek/2.0.1) | 2.0.1 | BSD-3-Clause |
| [x509-parser](https://crates.io/crates/x509-parser/0.16.0) | 0.16.0 | MIT OR Apache-2.0 |
| [xattr](https://crates.io/crates/xattr/1.7.0) | 1.7.0 | MIT OR Apache-2.0 |
| [xtensa-lx](https://crates.io/crates/xtensa-lx/0.13.0) | 0.13.0 | MIT OR Apache-2.0 |
| [xtensa-lx-rt](https://crates.io/crates/xtensa-lx-rt/0.24.0) | 0.24.0 | MIT OR Apache-2.0 |
| [xtensa-lx-rt-proc-macros](https://crates.io/crates/xtensa-lx-rt-proc-macros/0.5.0) | 0.5.0 | MIT OR Apache-2.0 |
| [yasna](https://crates.io/crates/yasna/0.5.2) | 0.5.2 | MIT OR Apache-2.0 |
| [yoke](https://crates.io/crates/yoke/0.8.4) | 0.8.4 | Unicode-3.0 |
| [yoke-derive](https://crates.io/crates/yoke-derive/0.8.4) | 0.8.4 | Unicode-3.0 |
| [zerocopy](https://crates.io/crates/zerocopy/0.8.66) | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT |
| [zerocopy-derive](https://crates.io/crates/zerocopy-derive/0.8.66) | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT |
| [zerofrom](https://crates.io/crates/zerofrom/0.1.8) | 0.1.8 | Unicode-3.0 |
| [zerofrom-derive](https://crates.io/crates/zerofrom-derive/0.1.8) | 0.1.8 | Unicode-3.0 |
| [zeroize](https://crates.io/crates/zeroize/1.9.2) | 1.9.2 | Apache-2.0 OR MIT |
| [zeroize_derive](https://crates.io/crates/zeroize_derive/1.5.0) | 1.5.0 | Apache-2.0 OR MIT |
| [zerotrie](https://crates.io/crates/zerotrie/0.2.5) | 0.2.5 | Unicode-3.0 |
| [zerovec](https://crates.io/crates/zerovec/0.11.9) | 0.11.9 | Unicode-3.0 |
| [zerovec-derive](https://crates.io/crates/zerovec-derive/0.11.7) | 0.11.7 | Unicode-3.0 |
| [zip](https://crates.io/crates/zip/9.10.0) | 9.10.0 | MIT |
| [zlib-rs](https://crates.io/crates/zlib-rs/0.6.10) | 0.6.10 | Zlib |
| [zmij](https://crates.io/crates/zmij/1.0.23) | 1.0.23 | MIT |
| [zopfli](https://crates.io/crates/zopfli/0.8.4) | 0.8.4 | Apache-2.0 |
| [zstd](https://crates.io/crates/zstd/0.14.5) | 0.14.5 | BSD-3-Clause |
| [zstd-safe](https://crates.io/crates/zstd-safe/8.4.0) | 8.4.0 | BSD-3-Clause |
| [zstd-sys](https://crates.io/crates/zstd-sys/2.2.0+zstd.1.6.0) | 2.2.0+zstd.1.6.0 | BSD-3-Clause AND BSD-2-Clause |
| [zune-core](https://crates.io/crates/zune-core/0.5.5) | 0.5.5 | MIT OR Apache-2.0 OR Zlib |
| [zune-jpeg](https://crates.io/crates/zune-jpeg/0.5.17) | 0.5.17 | MIT OR Apache-2.0 OR Zlib |
