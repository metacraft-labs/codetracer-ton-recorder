## codetracer-ton-recorder

A recorder of TON/Tolk smart contract executions that produces [CodeTracer](https://github.com/metacraft-labs/CodeTracer) traces.

> [!WARNING]
> Currently it is in a very early phase: we're welcoming contribution and discussion!

### Overview

codetracer-ton-recorder reads a Tolk source file, evaluates it statement by statement, and writes the steps as a trace for CodeTracer. It does not call the Tolk compiler or run a compiled contract: integer arithmetic runs on a real TVM, and the recorder itself does the rest. It can also turn the `vm_logs_full` output of `@ton/sandbox` into a trace. Replaying an on-chain transaction is planned and does not work yet.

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

The contract's surroundings are not read from a chain. They have fixed values:
`now()` is 1700000000, `myBalance()` is 2000000000 (2 TON), and `msgSender()`
and `myAddress()` are two made-up addresses in workchain 0.

Without a `main`, `record` starts at `onInternalMessage` and
`onExternalMessage`. Their arguments are made up too: a `coin` is 1000000000
(1 TON), an `address` and a `cell` have a fixed content, a `slice` is empty,
and everything else is 0. If the first line of the file is a comment such as
`// @recorder:messages 1 2`, `onInternalMessage` runs once for each number,
with that number in each `slice`.

Parse and trace from `@ton/sandbox` vm_logs_full output:

```bash
codetracer-ton-recorder trace-sandbox --vm-log <vm-log-file> --out-dir <dir>
```

Each step of such a trace is one TVM instruction, with the top of the stack as
the variable `tos` when it is an integer that fits into 64 bits. The log is not mapped to the source
yet: a step's line number is the number of the instruction in the log, not a
line of the Tolk file.

The `replay` command is a placeholder: reading a transaction and a contract's
state from a Liteserver is not implemented, so it ends with an error and writes
no trace.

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
* `tracer.rs` — evaluation of the Tolk source and its step-level trace
* `tvm.rs` — integer arithmetic on a real TVM
* `source_map.rs` — byte offset to line number in a source file; not used yet
* `sandbox.rs` — parser for `@ton/sandbox` vm_logs_full output
* `stack_tracker.rs` — symbolic TVM stack tracking; the trace does not use its result yet
* `replay.rs` — placeholder for on-chain transaction replay

### Testing

Test programs live in `test-programs/tolk/`. Run the test suite with:

```bash
cargo test
```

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
