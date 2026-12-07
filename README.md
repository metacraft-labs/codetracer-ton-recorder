## codetracer-ton-recorder

A recorder of TON/Tolk smart contract executions that produces [CodeTracer](https://github.com/metacraft-labs/CodeTracer) traces.

> [!WARNING]
> Currently it is in a very early phase: we're welcoming contribution and discussion!

### Overview

codetracer-ton-recorder executes Tolk programs on TVM, captures step-level traces with symbolic stack tracking, and emits structured trace files compatible with CodeTracer. It can also parse `vm_logs_full` output from `@ton/sandbox` and replay on-chain transactions.

### Building

```bash
cargo build
```

### Usage

Record a trace from a Tolk source file:

```bash
codetracer-ton-recorder record <tolk-file> --out-dir <dir>
# Produces a CTFS multi-stream `.ct` bundle plus trace_metadata.json /
# trace_paths.json in <dir>.
```

Parse and trace from `@ton/sandbox` vm_logs_full output:

```bash
codetracer-ton-recorder trace-sandbox --vm-log <vm-log-file> --out-dir <dir>
```

Replay an on-chain transaction:

```bash
codetracer-ton-recorder replay --tx-hash <hash> --address <addr> --out-dir <dir>
```

The recorder always writes traces in the canonical CodeTracer CTFS
multi-stream format (see
`Recorder-CLI-Conventions.md`
§4). To convert a recorded `.ct` bundle to JSON or text for
inspection, use `ct print` (shipped with
[`codetracer-trace-format-nim`](https://github.com/metacraft-labs/codetracer-trace-format-nim)).

However, you probably want to use it in combination with CodeTracer, which would be released soon.

### Architecture

The recorder is organized into the following modules:

* `recorder.rs` — top-level recording orchestration and trace file output
* `tracer.rs` — step-level TVM execution tracing
* `tvm.rs` — TVM execution engine integration
* `source_map.rs` — mapping from TVM instructions back to Tolk source locations
* `sandbox.rs` — parser for `@ton/sandbox` vm_logs_full output
* `stack_tracker.rs` — symbolic TVM stack tracking to recover variable names
* `replay.rs` — on-chain transaction replay

### Testing

Test programs live in `test-programs/tolk/`. Run the test suite with:

```bash
cargo test
# or, with the ct-print build and the CLI and toolchain-floor checks:
just test
```

`just test` fails, rather than skipping the trace-decoding tests, when it
cannot build `ct-print`. It prints a `TEST-COUNTS: executed=N passed=N
failed=N skipped=N` line at the end, as every CI test job that runs `cargo`
or WebdriverIO does.

#### What CI runs

| Recipe or suite | Where |
|---|---|
| `just lint`, `just test` (which covers `test-rust` and `verify-rust-floor`) | `ci.yml`, every change, Linux x64/arm64 and macOS arm64 |
| `verify-package` for every channel (deb and rpm built first) | `ci.yml`, every change, Linux x64 |
| `repro build`, `repro test` | `ci-reprobuild.yml`, every change, Linux, macOS and Windows |
| WebdriverIO smoke and deep tests in the VS Code extension | `cross-repo-tests.yml`, every change |

`repro test` reports the build graph rather than per-test results, so the
`ci-reprobuild.yml` jobs carry no `TEST-COUNTS:` line.

Not run by CI: `build-package nix`, because the generated
`packaging/nix/default.nix` builds from the source tree alone and the crate's
path dependencies on `../codetracer-trace-format` are outside it
(`verify-package nix` checks only that the derivation exists), and the
`publish-*` workflows, which run on a release tag and need the package
registries' credentials.

### Environment variables

* `CODETRACER_TON_RECORDER_OUT_DIR` — fallback for `--out-dir` when the flag is omitted (convention: `Recorder-CLI-Conventions.md` §5)
* `CODETRACER_TON_RECORDER_DISABLED` — set to `1` or `true` to skip recording entirely (the recorder still validates inputs and exits cleanly)
* `CODETRACER_TON_RECORDER_LOG_LEVEL` — recorder log verbosity (advisory)
* `RUST_LOG` — controls log verbosity (standard `env_logger` syntax, e.g. `RUST_LOG=debug`)

### Contributing

We'd be very happy if the community finds this useful, and if anyone wants to:

* Use and test the TON/Tolk support or CodeTracer.
* Provide feedback and discuss alternative implementation ideas: in the issue tracker, or in our [discord](https://discord.gg/qSDCAFMP).
* Contribute code to enhance the TON/Tolk support of CodeTracer.
* Provide [sponsorship](https://opencollective.com/codetracer), so we can hire dedicated full-time maintainers for this project.

### Legal info

LICENSE: MIT

Copyright (c) 2025 Metacraft Labs Ltd
