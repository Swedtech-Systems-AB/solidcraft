# Kernel build speed: commands for kernel work

Measured on the Swedtech agent PC (24 threads, mbx compile cache, machine gate), December 2026.
Branch `perf/kernel-build-5min`.

## Commands

Run cargo **from inside the solidcraft checkout**, through the gate, with a VS 2022 MSVC
environment loaded (see "Traps"):

```bash
cd <solidcraft worktree>

# (a) edit the kernel, rebuild the STEP import example. dev: the solidcore crates at opt-level 0.
~/.agent-tools/gate 'cargo build -p solidcraft-kernel-solidcore --example measure_undo'

# (a') when the example's run time is what you measure (benchmarks, long STEP imports with
#      healing): the solidcore crates at opt-level 2, as dev had them before.
~/.agent-tools/gate 'cargo build --profile kernel-bench -p solidcraft-kernel-solidcore --example measure_undo'
#      binary: target/kernel-bench/examples/measure_undo.exe

# (b1) the kernel's own unit tests (nested workspace solidcore/)
~/.agent-tools/gate 'cargo test --manifest-path solidcore/Cargo.toml -p solidcore-kernel --lib <filter>'

# (b2) adapter and engine tests
~/.agent-tools/gate 'cargo test -p solidcraft-engine -p solidcraft-kernel-solidcore --no-default-features --features solidcraft-engine/solidcore --lib --test integration <filter>'
```

Edit, build and measure in **one** worktree. mbx forces `CARGO_INCREMENTAL=0` and gives a crate
you edit its own incremental state ("learned incremental"): a workspace member from its first
edit, a solidcore crate (a path dependency outside the root workspace) from its third. It does
this only for crates at opt-level 0, or with `lto = "off"`, which is why dev builds the solidcore
crates at opt-level 0 and `kernel-bench` sets `lto = "off"`. Each profile (dev, kernel-bench)
keeps its own cache entries: switching between them costs a build of each once, not each time.

## Traps

- **The gate decides from the shell's cwd, not from a `cd` inside the command.** From a session
  that started in a SwedtechCAD checkout, `cd <solidcraft> && cargo ...` runs in the gate's
  sccache mode: mbx is taken off PATH and plain rustup cargo builds with no cache at all
  (incremental on, every crate compiled). Call the gate yourself after the `cd`, as above.
- **`LNK1104: msvcrt.lib`**: in mbx mode without an MSVC environment, rustc picks VS 18
  Insiders' `link.exe`, which ships no x64 CRT. Load VS 2022 first (`vcvars64.bat`; the gate
  caches its environment in `%LOCALAPPDATA%\agent-gate\msvc-env.json`).
- `cargo test -p solidcore-kernel` from the root fails ("requires dev-dependencies and is not a
  member of the workspace"): the solidcore crates are tested in their own workspace,
  `--manifest-path solidcore/Cargo.toml`.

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

## Measured (4-5 builds sharing the machine; compare within a row)

| Loop | Before | After |
|---|---|---|
| (a) one-line edit in solidcore-kernel heal code, rebuild `measure_undo` | 881 s | 415 s |
|  - solidcore-kernel compile | 868 s | 272 s |
|  - solidcore-ops / offset / blend | 274 / 230 / 218 s | 19 / 17 / 36 s |
| (c) fresh worktree, `measure_undo` (same load: opt-level 1 against 0) | 770 s | 529 s |
| (b1) kernel lib tests, nested workspace, fresh build | 703 s | 639 s |
| (b1) kernel test binary PDB | 1.16 GB | 580 MB |

`cargo test --manifest-path solidcore/Cargo.toml -p solidcore-kernel --lib heal`: 170 passed.

Left on the critical path of (a): the kernel's frontend (~160 s to its metadata under load: 1.2 M
lines type-checked on one thread) and solidcraft-kernel-solidcore (139 s, recompiled after every
kernel edit). (b1) is one 1.2 M-line crate with 6 954 tests compiled by one rustc; getting it
under 5 minutes needs the tests or the crate split.
