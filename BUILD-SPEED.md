# Kernel build speed: commands for kernel work

Measured on the Swedtech agent PC (24 threads, 32 GB RAM, mbx compile cache, machine gate),
December 2026. Branch `perf/kernel-build-5min`.

## Commands

Run cargo **from inside the solidcraft checkout**, through the gate, with a VS 2022 MSVC
environment loaded (see "Traps"):

```bash
cd <solidcraft worktree>

# (a) edit the kernel, check that it builds, run the example on small inputs.
#     dev: the solidcore crates at opt-level 0 (fast to rebuild, slow and stack-hungry to run).
~/.agent-tools/gate 'cargo build -p solidcraft-kernel-solidcore --example measure_undo'

# (a') time the example, or run a large STEP import with healing: kernel-bench, the solidcore
#      crates at opt-level 2 as dev had them before. Binary: target/kernel-bench/examples/.
~/.agent-tools/gate 'cargo build --profile kernel-bench -p solidcraft-kernel-solidcore --example measure_undo'

# (b1) the kernel's own unit tests (nested workspace solidcore/, opt-level 0 as always)
~/.agent-tools/gate 'cargo test --manifest-path solidcore/Cargo.toml -p solidcore-kernel --lib <filter>'

# (b2) adapter and engine tests (the test profile: solidcore crates at opt-level 2, as before)
~/.agent-tools/gate 'cargo test -p solidcraft-engine -p solidcraft-kernel-solidcore --no-default-features --features solidcraft-engine/solidcore --lib --test integration <filter>'
```

Profiles: `dev` builds the solidcore crates at opt-level 0; `test` (every `cargo test`) and `ci`
keep opt-level 2 for them; `kernel-bench` is dev with opt-level 2 for them and `lto = "off"`.
Each profile has its own cache entries in mbx: switching costs one build of each, once.

Edit, build and measure in **one** worktree. mbx forces `CARGO_INCREMENTAL=0` and gives an edited
crate (and the crates built on it) its own incremental state, "learned incremental": a workspace
member from its first edit, a solidcore crate (a path dependency outside the root workspace) from
its third, and only at opt-level 0 or with `lto = "off"`. Its first incremental build is slower.

## Traps

- **The gate decides from the shell's cwd, not from a `cd` inside the command.** From a session
  that started in a SwedtechCAD checkout, `cd <solidcraft> && cargo ...` runs in the gate's
  sccache mode: mbx is taken off PATH and plain rustup cargo builds with no cache, into a real
  `target` directory on C: that mbx never prunes (13.8 GB in this worktree before it was found).
  Call the gate yourself after the `cd`, as above.
- **`LNK1104: msvcrt.lib`**: in mbx mode without an MSVC environment, rustc picks VS 18
  Insiders' `link.exe`, which ships no x64 CRT. Load VS 2022 first (`vcvars64.bat`; the gate
  caches its environment in `%LOCALAPPDATA%\agent-gate\msvc-env.json`).
- `cargo test -p solidcore-kernel` from the root fails ("requires dev-dependencies and is not a
  member of the workspace"): the solidcore crates are tested in their own workspace,
  `--manifest-path solidcore/Cargo.toml`.
- **Unoptimised kernel code overflows kernel worker stacks.** With the solidcore crates at
  opt-level 0 the engine's unit tests aborted: `thread '<unknown>' has overflowed its stack`, also
  with `RUST_MIN_STACK` at 64 MiB, so a thread with an explicit stack (the 8 MiB `KERNEL_STACK` of
  crates/kernel-solidcore/src/par.rs). Hence the `test` profile keeps opt-level 2. A dev-built
  `measure_undo` on a large STEP file can hit the same: time and run large inputs with kernel-bench.

## Why it was slow

- `solidcore-kernel` is 1.2 M lines in one crate. Every solidcore crate above it recompiles after
  any edit to it: solidcore-blend 250 k lines, solidcore-ops 221 k, solidcore 201 k,
  solidcore-offset 110 k, threads, sweep, step, tess, ..., then smlib and
  solidcraft-kernel-solidcore (154 k, a workspace member).
- The solidcore crates are non-member path dependencies, so `[profile.dev.package."*"]
  opt-level = 2` built them all at opt-level 2 in dev. mbx compiles them without incremental, so a
  kernel edit meant a full opt-level-2 compile of 1.2 M lines plus the chain above it.
- The nested `solidcore/` workspace had no dev profile: full debug info, a 1.16 GB PDB for the
  kernel's test binary.
- (b2): `solidcraft-engine` is 720 k lines; `--lib` compiles it twice (the library the integration
  test links, and its own unit-test harness of 10 857 tests), at opt-level 1, without incremental.
  The harness alone: 7 000 CPU-s, ~60 min wall with other builds running, 10 GB RSS.
- (a) and (b2) do not share a kernel build: the engine's dependencies turn on extra features in
  crates the kernel chain uses (syn `visit` from yoke-derive, allocator-api2 `std` from wasmtime,
  serde_json `raw_value`/`unbounded_depth`, log `std`), so each command builds its own
  solidcore-kernel. (Now they also differ by profile.)

## Measured (other builds sharing the machine; compare within a row)

| Loop | Before | After |
|---|---|---|
| (a) one-line edit in solidcore-kernel heal code, rebuild `measure_undo` (dev) | 881 s | 415 s |
|  - solidcore-kernel compile | 868 s | 272 s |
|  - solidcore-ops / offset / blend | 274 / 230 / 218 s | 19 / 17 / 36 s |
| (c) fresh worktree, `measure_undo` (dev; same load: opt-level 1 against 0) | 770 s | 529 s |
| (b1) kernel lib tests, nested workspace, fresh build | 703 s | 639 s |
| (b1) kernel test binary PDB | 1.16 GB | 580 MB |
| (b2) build + full suite, fresh worktree | 72 m build, 17 m tests | unchanged: `cargo test` builds every crate with the settings it had before |

(b2) full suite at the base config: 10 754 passed, 51 failed, 52 ignored; the 51 failures are
there without these changes (most are mesh-convert, cadir, OpenUSD and native-import tests the
`--no-default-features` build leaves out). With this branch (d31482ad7f, fresh worktree): build
74 m, suite 1 173 s, the same 10 754 passed and the identical 51 failures, no stack overflow. `cargo test --manifest-path solidcore/Cargo.toml -p
solidcore-kernel --lib heal`: 170 passed.

## Not done (measured, rejected or open)

- Engine and adapter crates at dev opt-level 0: the (b2) build took 31 min instead of 72 (engine
  harness 1 045 s instead of ~60 min) but the suite overflowed a stack; rejected.
- The kernel at opt-level 1: its compile took 725 s against 297 s at opt-level 0 under the same
  load, no better than opt-level 2.
- Left on the critical path of (a): the kernel's frontend (~160 s to its metadata under load: 1.2 M
  lines type-checked on one thread) and solidcraft-kernel-solidcore (139 s, recompiled after
  every kernel edit). (b1) and (b2) stay over 5 minutes until the kernel and the engine are split
  into smaller crates (or their unit tests moved out of the 1.2 M and 720 k-line crates).
