## Reprobuild dev env + build recipe for codetracer-ton-recorder.
##
## Mirrors the dev shell declared in ``flake.nix`` (Linux/macOS) and
## the Windows DIY env declared in ``env.ps1``. ``repro build`` /
## ``repro test`` reproduce the same artefacts and the same test set
## that ``just build`` / ``just test`` produce today.
##
## Per ``codetracer-specs/Repo-Requirements.md`` §2.8 the recipe
## expresses build and test execution NATIVELY through typed-tool
## edges (`cargo.build`, `cargo.test`). It does NOT delegate the Rust
## build / test to `shell(command = "bash scripts/...")` wrappers —
## delegation defeats the engine's incremental-build, action-cache,
## per-test invalidation, and the CI sharding the engine grows into per
## ``reprobuild-specs/CI-Sharding.md``. The ONE ``sh.shell`` edge below
## wraps the repo's CLI-convention verification script, which is not a
## cargo target — it is a POSIX-shell assertion harness that ``just
## test`` runs after ``cargo test`` (see ``Justfile`` ``test:``), so it
## is modelled as its own execute edge rather than dropped.
##
## On Windows the recipe drives real reprobuild tool provisioning via
## the tarball entries the ``uses:`` packages declare (cargo, rustc,
## rustfmt, nim, nimble, capnp). On Linux/macOS the Nix flake
## continues to supply the same toolchain. Either path produces
## byte-equivalent build outputs and the same test pass/fail set —
## CI cross-checks this through the side-by-side `ci.yml` (nix) +
## `ci-reprobuild.yml` (reprobuild) flow per Repo-Requirements §2.9.
##
## TON: test corpus is pre-compiled TVM .boc fixtures.

import std/os
import repro_project_dsl
import repro_dsl_stdlib/foreign_env
# A bare `uses: "chocolatey"` does not load the package's definition: it
# is not one of the stdlib's bundled selectors. Without this import Windows
# tarball provisioning finds no realization for it, and path mode looks for
# an executable named `chocolatey` rather than `choco`. Importing the module
# gives it its declared pinned tarball (choco 2.4.3).
import repro_dsl_stdlib/packages/chocolatey
import repro_dsl_stdlib/packages/sh
import "../codetracer-trace-format-nim/build_writer_artifacts"

package codetracer_ton_recorder:
  # Declare the tool provisioning the engine adopts automatically. On
  # Linux/macOS the nix dev shell puts cargo / rustc / nim / nimble / capnp
  # / zstd on PATH (and pkg-config / openssl), so the weak-local PATH
  # resolver is the right default. Windows has no dev shell that puts the
  # Rust toolchain on PATH, so there the ``uses:`` packages are realized
  # from their declared tarballs, as the header above describes. Without a
  # default ``repro build`` refuses to run with "typed tool provisioning is
  # required for uses declarations".
  defaultToolProvisioning (when defined(windows): tarball else: path)

  # CI clones these siblings beside the checkout (.github/sibling-repos and
  # the `siblings:` list in cross-repo-tests.yml), and the clone actions
  # resolve each one from the committed lock, so the lock must pin them.
  # No build edge declares them with `uses:`: they are pinned, not used.
  # nim-stew and nim-results are the trace-format Nim package's nimble
  # `requires`; the ct-print edge below compiles from these checkouts.
  pinned:
    "codetracer"
    "codetracer-trace-format"
    "codetracer-trace-format-nim"
    "codetracer-vscode-extension"
    "nix-blockchain-development"
    "nim-stew"
    "nim-results"

  uses:
    # Rust toolchain — declared by version so the tarball-direct
    # provisioning entries in repro_dsl_stdlib/packages/cargo.nim /
    # rustc.nim / rustfmt.nim resolve on Windows. On Linux/macOS the
    # nix flake supplies the same versions.
    "rustc >=1.88"
    "cargo >=1.88"
    # C compiler driver — rustc links through `cc`, and build scripts
    # (cc-rs, the Nim FFI) compile C. Declaring it puts its directory on
    # each explicitly bound cargo edge's PATH. Windows links with MSVC instead.
    when defined(linux):
      "gcc"
    elif defined(macosx):
      "clang"

    # Nim toolchain — codetracer_trace_writer_nim's build.rs compiles
    # a static library at cargo build time; actions bind these scoped tools.
    "nim >=2.2 <3.0"
    "nimble"
    "git"

    # Cap'n Proto schema compiler used by the sibling trace-format
    # crates' build.rs (capnpc over the trace schema) at cargo build
    # time. The recorder itself has no build.rs.
    "capnp"

    # libzstd headers + library, needed when linking the Nim FFI
    # static library into the cargo build.
    "zstd"
    # zstd.h + libzstd for the sibling ct-print edge
    # (``build_writer_artifacts.buildCtPrint`` compiles and links against
    # them; ``zstd`` is the CLI only). The constructor cannot provision a
    # tool from inside ``build:`` and refuses a recipe that omits it.
    when not defined(windows):
      "zstd-dev"

    # pkg-config + OpenSSL — openssl-sys consults pkg-config to find
    # OpenSSL on Linux/macOS. The Windows build uses the rustls-tls
    # feature instead so neither is on the windows toolchain floor.
    when not defined(windows):
      "pkg-config"
      "openssl"

    # POSIX shell — drives the CLI-convention verification edge below,
    # the same ``bash tests/verify-cli-convention-no-silent-skip.sh``
    # step ``just test`` runs after ``cargo test``.
    "sh"
    "bash"
    "dirname"
    "grep"
    # `choco pack` / `choco push` in .github/workflows/publish-chocolatey.yml.
    # Windows-guarded because Chocolatey is a Windows package manager with no
    # POSIX build, so an unguarded entry would fail to resolve on Linux/macOS.
    when defined(windows):
      "chocolatey"

  executable codetracerTonRecorder:
    name: "codetracer-ton-recorder"

  devEnv:
    when not defined(windows):
      useFlakeDevShell()

    activity "default"

  build:
    # ---- Primary build edge (the `default` collection) ----------------
    #
    # Native cargo build for the recorder binary. Enrolled into the
    # conventional ``default`` collection per
    # reprobuild-specs/Build-Graph-Collections.md §"`default`"; this
    # makes ``repro build`` (no positional target) materialise this
    # edge's closure.
    const binarySuffix = (when defined(windows): ".exe" else: "")
    const recorderBinary =
      "target/release/codetracer-ton-recorder" & binarySuffix

    let recorderBuild = cargo.build(
      locked = true,
      release = true,
      actionId = "codetracer-ton-recorder.cargo-build",
      extraInputs = @[
        "Cargo.toml", "Cargo.lock",
        "src"
      ],
      extraOutputs = @[recorderBinary])
    for action in [recorderBuild]:
      appendRegisteredActionToolIdentityRefs(action.id,
        ["cargo", "rustc", "nim", "nimble", "git", "capnp", "zstd"])
      when defined(linux):
        appendRegisteredActionToolIdentityRefs(action.id, ["gcc", "pkg-config", "openssl"])
      elif defined(macosx):
        appendRegisteredActionToolIdentityRefs(action.id, ["clang", "pkg-config", "openssl"])

    discard collect("default", @[recorderBuild])

    # ---- Test-binary build + run edges (the `test` collection) -------
    #
    # Two-stage shape per Repo-Requirements.md §2.8: `cargo.test(noRun =
    # true)` builds every cargo test binary into
    # `target/debug/deps/<crate>-<hash>` (the engine tracks the deps
    # directory as the build edge's effect set because the hashed
    # filename floats with input content); `cargo.test(noRun = false)`
    # then runs the binaries in one cargo invocation. The execute edge
    # depends on the build edge so the engine only re-runs tests when
    # an input changed since the last successful execution.
    #
    # Per-test execute edges fall out automatically once the
    # ct-test-runner cargo adapter lands per
    # reprobuild-specs/Test-Edges-And-Parallel-Runner.milestones.org
    # §M4 — the whole-binary edge becomes a fan-out point without
    # changing this recipe.

    # Reprobuild runs every `build:` body once more while the provider
    # starts, with no request and so no project root
    # (`activeProviderProjectRoot()` is empty). Only a real invocation
    # registers this package's graph: the startup pass's registrations are
    # reset before it. The decoder's dependency directories are absolute paths
    # under the project root, and `buildCtPrint` refuses any other, so in the
    # startup pass the decoder and the test edges are not constructed.
    # `providerStartupBodyActive()` says which pass this is.
    if not providerStartupBodyActive():
      let testsBuild = cargo.test(
        locked = true,
        noRun = true,
        actionId = "codetracer-ton-recorder.cargo-test-build",
        extraInputs = @[
          "Cargo.toml", "Cargo.lock",
          "src", "tests"
        ],
        extraOutputs = @["target/debug/deps"])

      # ct-print is the decoder the ct-print-backed tests run. It is built from
      # the sibling codetracer-trace-format-nim checkout, and the tests run only
      # after it exists: without this edge they skip, and a skip passes.
      # POSIX-only, like the sibling recorders' decoder edge.
      #
      # ct-print imports the trace-format Nim package's nimble `requires`
      # (`stew`, `results`). They are compiled from the pinned sibling
      # checkouts named here and from nowhere else: `buildCtPrint` passes
      # `--noNimblePath` with these directories, and Reprobuild compiles Nim on
      # a scratch HOME, so the user's `~/.nimble` (which the cargo build's
      # `build.rs` populates) is never visible to this edge.
      when not defined(windows):
        const nimRoot = "../codetracer-trace-format-nim"
        const nimDependencyRoots = ["../nim-stew", "../nim-results"]
        var nimDependencyDirs: seq[string] = @[]
        for dependencyRoot in nimDependencyRoots:
          nimDependencyDirs.add(normalizedPath(activeProviderProjectRoot() / dependencyRoot))
        let decoderBuild = buildCtPrint(nimRoot, nimDependencyDirs = nimDependencyDirs)
        let decoderBinary = ctPrintPath(nimRoot)

      let testsRun = cargo.test(
        locked = true,
        actionId = "codetracer-ton-recorder.cargo-test-run",
        after = (when not defined(windows): @[testsBuild.action, decoderBuild]
                 else: @[testsBuild.action]),
        extraInputs = (when not defined(windows):
          @["Cargo.toml", "Cargo.lock",
            "src", "tests",
            "target/debug/deps", decoderBinary]
          else:
          @["Cargo.toml", "Cargo.lock",
            "src", "tests",
            "target/debug/deps"]))

      for action in [testsBuild.action, testsRun.action]:
        appendRegisteredActionToolIdentityRefs(action.id,
          ["cargo", "rustc", "nim", "nimble", "git", "capnp", "zstd"])
        when defined(linux):
          appendRegisteredActionToolIdentityRefs(action.id, ["gcc", "pkg-config", "openssl"])
        elif defined(macosx):
          appendRegisteredActionToolIdentityRefs(action.id, ["clang", "pkg-config", "openssl"])

      # ---- CLI-convention verification edge -----------------------------
      #
      # ``just test`` runs ``bash
      # tests/verify-cli-convention-no-silent-skip.sh`` after ``cargo
      # test``. The script asserts the recorder's ``--help`` / ``--version``
      # surface complies with ``Recorder-CLI-Conventions.md`` (no
      # ``--format`` leak, ``--out-dir`` / ``ct print`` present, the two
      # ``CODETRACER_TON_RECORDER_*`` env-var fallbacks referenced in
      # source). It is not a cargo target, so it is modelled as its own
      # ``sh.shell`` execute edge rather than dropped — reproducing the
      # repo's full ``just test`` set. The script itself does ``cargo build
      # --locked --quiet`` (a no-op once the recorder is built), then runs
      # the freshly-built debug binary via ``cargo run``; ``after`` the
      # cargo test-build edge guarantees the crate is compiled before the
      # script runs. Non-cacheable: the script inspects a runtime binary
      # via automatic monitoring and asserts on ``--help`` text, so it is
      # re-run every ``repro test`` pass (matching ``just test``).
      let cliVerify = shell(
        command = "bash tests/verify-cli-convention-no-silent-skip.sh",
        actionId = "codetracer-ton-recorder.verify-cli-convention",
        after = @[testsBuild.action],
        extraInputs = @[
          "tests/verify-cli-convention-no-silent-skip.sh",
          "Cargo.toml", "Cargo.lock", "src"
        ],
        cacheable = false)

      appendRegisteredActionToolIdentityRefs(cliVerify.id,
        ["sh", "bash", "dirname", "grep", "cargo", "rustc", "nim", "nimble", "git", "capnp", "zstd"])
      when defined(linux):
        appendRegisteredActionToolIdentityRefs(cliVerify.id, ["gcc", "pkg-config", "openssl"])
      elif defined(macosx):
        appendRegisteredActionToolIdentityRefs(cliVerify.id, ["clang", "pkg-config", "openssl"])
      discard collect("test", @[testsRun.action, cliVerify])
