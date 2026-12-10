## codetracer-ton-recorder

A recorder of TON/Tolk smart contract executions that produces [CodeTracer](https://github.com/metacraft-labs/CodeTracer) traces.

> [!WARNING]
> Currently it is in a very early phase: we're welcoming contribution and discussion!

### Overview

codetracer-ton-recorder compiles a Tolk program with the Tolk compiler, executes the compiled code on [tycho-vm](https://crates.io/crates/tycho-vm) while observing every VM step, and writes a CodeTracer trace of that execution: the steps, calls, arguments, return values and variables come from the run, mapped to the source through the compiler's debug marks. A program the compiler rejects yields no trace.

A differential oracle checks the capture path against the TON node's own TVM (the C++ emulator shipped in `@ton/sandbox`): the same call runs on both, and the oracle compares them step by step — code position, stack, exceptions, gas — and reports the first step where they differ. The node's logger cuts each log line at 128 KiB, which a stack holding a continuation reaches; such steps are compared against the node's compact log level, which prints cells as hashes and slices and builders without the cells they reference, and `check` reports how many steps were compared that way, apart from those compared in full.

Why this capture path: the alternative was to parse the node's own `vm_logs_full` log. That log is a rendering of an execution rather than the execution: it holds only what it prints, its format is not a contract, and the node cuts each line at about 128 KiB, which a stack holding a continuation reaches. Observing tycho-vm directly gives every step's position, instruction, whole stack and gas; the node's log is still used, as the oracle's side of the comparison. What that buys is bounded by the oracle: both VMs run at TVM version 12 (tycho-vm's latest), while the network's configuration is at a later version, so agreement is agreement at version 12.

Two further subcommands are not execution traces of a source program: `trace-sandbox` turns a `vm_logs_full` log into an instruction listing (step N on line N of a given file), and `replay` (an on-chain transaction from a Liteserver) is not implemented and always fails.

### Building

```bash
cargo build
npm ci --prefix js --omit=peer   # or: just js-deps
```

The recorder runs two pinned JavaScript helpers under Node (22 or newer): `js/tolk-compile.mjs` (the Tolk compiler, `@ton/tolk-js`) and `js/node-oracle.mjs` (the node's emulator, `@ton/sandbox`). It looks for them in `CODETRACER_TON_RECORDER_JS_DIR`, then in `share/codetracer-ton-recorder/js` next to the binary, then in the source tree; `CODETRACER_TON_RECORDER_NODE` names the Node binary.

### Usage

Record a get-method call (`main` by default) with integer arguments:

```bash
codetracer-ton-recorder record <tolk-file> --arg 10 --arg 32 --out-dir <dir>
codetracer-ton-recorder record <tolk-file> --method <name-or-id> --arg 5 --out-dir <dir>
# Produces a CTFS multi-stream `.ct` bundle in <dir>.
```

Record a contract's entry point receiving a message:

```bash
codetracer-ton-recorder record <tolk-file> --internal-message --msg-value 5000 --msg-body-hex 0000000100000007 --out-dir <dir>
codetracer-ton-recorder record <tolk-file> --external-message --msg-body-hex 0000000300000009 --out-dir <dir>
```

Run the differential oracle on the same call (`--steps` prints both runs):

```bash
codetracer-ton-recorder check <tolk-file> --arg 10 --arg 32
# agreement on all 8 steps (tycho-vm 8, node 8)
```

Turn `@ton/sandbox` vm_logs_full output into an instruction listing (not a source-level trace; step N sits on line N of the given file):

```bash
codetracer-ton-recorder trace-sandbox --vm-log <vm-log-file> --out-dir <dir>
```

Replay an on-chain transaction (not implemented: fetching from a Liteserver always fails, and no trace is written):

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

#### Execution context

Every run uses a fixed, reproducible context, the same on both VMs: TVM version 12, unix time 1700000000, balance 1000000000 nanotons, contract address `0:00…00`, empty persistent data, gas limit 10000000. An entry point gets the message on the stack as a transaction would put it; the inbound-message parameters in `c7` (`in.valueCoins`, `in.senderAddress`, …) are those of a get-method call (zero, `addr_none`), since a full transaction is not emulated.

#### What a trace shows, and its limits

Values are decoded to their Tolk types: integers, `bool`, `address`, structs (generic ones included), tensors, TVM tuples, unions, nullables, `string`, and a `Cell<T>` holding exactly a `T`. Anything else — a plain `cell`, `slice` or `builder`, a cell that does not hold its declared type — is shown as it is on the stack (`x{…} refs=n`), never as a guessed type. A variable is shown only when the compiler's stack layout at that step places it. An inlined call whose result goes straight into a variable, and a call a TVM exception unwound, have their return value shown as no value; so does an argument the compiler folded into an inlined body. A program with two functions that compile to identical code is refused, since the compiler's marks cannot say which of them ran. A branch that compiles to no instruction of its own has no step. Calls into child VMs (`RUNVM`) are not supported.

The execution itself is limited in three ways. It is pinned to TVM version 12 on both VMs, whatever version a network's configuration (ConfigParam 8) names; a settled transaction would have to run at its block's version, which this recorder does not do. No transaction is emulated: an entry point runs as a get-method call does, so `in.valueCoins`, `in.senderAddress` and the other inbound-message fields read their get-method defaults, not a message's values, and no action phase or bounce follows the run. Each step's code position is observed and compared by the oracle, but the trace records only source lines: the trace format's writer does not yet store program counters.

### Architecture

* `compile.rs` — runs the Tolk compiler, reads the code and its debug information
* `debug_info.rs` — the compiler's debug marks, types and functions
* `execution.rs` — executes the code on tycho-vm, observing every step (the capture path)
* `tracer.rs` — maps the observed steps to source steps, calls and variables
* `values.rs` — decodes stack values to Tolk types
* `oracle.rs` — the differential oracle against the node's emulator
* `recorder.rs` — compile, execute, write the trace
* `sandbox.rs` — parser for `@ton/sandbox` vm_logs_full output, written as an instruction listing (`trace-sandbox`)
* `replay.rs` — on-chain transaction replay (a stub: the Liteserver fetch is not implemented)

### Testing

Test programs live in `test-programs/tolk/`; each states the invocations it is recorded with (`// Recorded with:`). Run the test suite with:

```bash
just test
```

### Environment variables

* `CODETRACER_TON_RECORDER_OUT_DIR` — fallback for `--out-dir` when the flag is omitted (convention: `Recorder-CLI-Conventions.md` §5)
* `CODETRACER_TON_RECORDER_DISABLED` — set to `1` or `true` to skip recording entirely (the recorder still validates inputs and exits cleanly)
* `CODETRACER_TON_RECORDER_JS_DIR` — directory of the JavaScript helpers (`tolk-compile.mjs`, `node-oracle.mjs` and their `node_modules`)
* `CODETRACER_TON_RECORDER_NODE` — the Node binary to run them with (default `node`)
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
