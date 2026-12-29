# Contributing to Kepler

Keep each change focused. Use Rust for software and firmware. The project page uses HTML, CSS and JavaScript. Keep the existing shell wrappers small.

## Local development

Use a Linux laptop and a current Rust toolchain with edition 2024 support. Work from the repository root. Keep hardware access behind a Cargo feature or outside the default workspace build. Do not require a Jetson, account, model, research data or device for the default tests.

The [design notes](docs/project.md) describe the components. Put shared events and configuration in kepler-core. Send the latest image over the sight channel. Keep camera frames off the broadcast bus. Test with synthetic inputs. Describe tool behavior in general terms and test new wording.

Keep credentials, SSH destinations, measured device settings, identifying data, local model files and test results out of Git. Use placeholders in [the example](config/kepler.example.toml). Check the main and firmware lockfiles when changing dependencies. Record licence and checksum changes. Prefer locked offline builds when dependencies are cached.

Before submitting, run and fix any failures.

```sh
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
```

For site changes run `node site/pack.mjs` from the root to rebuild the local assets. Serve site over HTTP. Check the [viewer](site/viewer.js) with keyboard, touch and reduced motion.

## Hardware changes

Keep bench procedures separate from automated tests. Only the operator controls power, starts demonstrations and issues hardware commands. Confirm the power state before servo work. Keep both cutoffs accessible. Preserve the measured limits, independent laser checks and verified release on shutdown. Do not change system packages or rebuild cached TensorRT components against incompatible headers.

In a pull request, list the checks performed, what changed, and any remaining risks. Label measurements from the robot separately from software checks. Include only sanitised evidence.
