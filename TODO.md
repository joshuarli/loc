Prefix: LOCC
Next: 6

# Open work
### LOCC-3 · P2 · Qualify x86 scanner mutation coverage

- **Area:** counting tests
- **Where:** src/analysis/masks.rs::BlockScanner and scan_block
- **Problem:** Unproven: ARM mutation runs cannot exercise the x86 AVX2 scanner decisions; scanner tests return early when the required CPU features are absent, so those runs do not establish x86 coverage.
- **Recommendation:** On an x86 host with AVX2, POPCNT, LZCNT and BMI1, exercise the scanner boundary tests and assess the x86-specific mutation survivors; add behavioral coverage where they expose a real gap.
- **Fix with:** test-audit
- **Effort:** M

### LOCC-1 · P3 · Benchmark real CLI journeys and validate completed work

- **Area:** benchmarks
- **Where:** benches/bench.rs and src/analysis.rs::bench::count_as
- **Problem:** The existing generated-tree and fixture workloads discard counts without a correctness oracle and omit CLI startup, filtering, stdin, diff, process memory and I/O; in-memory cases are synthetic. Encoding sample-length mutations in count_as remain unqualified.
- **Recommendation:** Add representative CLI workloads with literal output and completed-work checks, cover encoding sample boundaries in the benchmark helper, and record process-wide CPU, memory and I/O separately from timing.
- **Fix with:** bench-pyramid
- **Effort:** M

### LOCC-2 · P3 · Make benchmark comparisons attributable and paired

- **Area:** benchmarks
- **Where:** benches/baseline.json and tools/bench.py
- **Problem:** The stored baseline is host-specific; selective runs do not perform interleaved revision comparisons or collect profiler, syscall and process-footprint evidence. Busy-host measurements are not absolute performance verdicts.
- **Recommendation:** Qualify paired comparisons across revisions, host readiness and separate CPU, allocation and I/O attribution for the representative workloads.
- **Fix with:** bench-pyramid
- **Effort:** M

### LOCC-4 · P3 · Avoid the cargo-binstall fallback for aarch64 mutation runs

- **Area:** ci · mutation
- **Where:** .github/workflows/mutation-trial.yml; Makefile mutants-diff
- **Problem:** The `Shebang mutation` workflow still runs on every pull request. Docs-only changes are now classified as irrelevant, and PR #61 classified `.github/workflows/actions.lock` as irrelevant, so these changes select no mutants and pass. The workflow still installs cargo-mutants 27.1.0 through `taiki-e/install-action`; its aarch64 Linux fallback to cargo-binstall remains the outstanding concern.
- **Recommendation:** Install cargo-mutants from a pinned owned or cargo source rather than through install-action's aarch64 fallback.
- **Fix with:** none
- **Effort:** S

### LOCC-5 · P3 · Terminal version output omits the maintainer footer

- **Area:** Owned-tool CLI
- **Where:** `src/cli/version.rs`; `src/cli/help.rs`; https://github.com/joshuarli/usr/blob/728d4a2b/dotfiles/base/.agents/standards/design-cli.md#owned-tools
- **Problem:** `loc --version` prints its version and revision without the maintainer footer that the owned-tool contract asks for on a terminal.
- **Recommendation:** On a terminal, end the version output with the maintainer footer once. Keep the redirected output as it is, because scripts read it. Test both on a PTY and redirected.
- **Acceptance:** A PTY test and a redirected test cover the version output, and the next release prints it.
- **Fix with:** none
- **Effort:** S

