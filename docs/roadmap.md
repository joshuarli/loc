# Roadmap

This is the single plan for this repository's current and future work. When campaigns exist, they are sections below and their items interleave in **Sequence**.


## LOCC-3 · native x86 scanner mutation evidence

The [first native musl trial](https://github.com/joshuarli/loc/actions/runs/51994811465/job/160761096713) at PR head `9dc10532712d77ca57c0ec0c3f2936c826ef7a57` proved the real Rust AVX2/POPCNT/LZCNT/BMI1 detector returns true and all eight scanner tests pass. Of 96 selected and executed mutants, 67 were caught, 22 refused by the compiler for unused-variable/import warnings, six timed out and one survived. Each timeout log already shows failed direct scanner assertions; the suite waited on the whole-program counting test. The ordinary tests remain unchanged, including that whole-program fixture; the mutation runner uses serial libtest fail-fast so actual red assertions can terminate the test process promptly. The correction's hosted result is pending.

One arithmetic equivalent is deliberately executed, not excluded or added to caught totals: `src/analysis/masks.rs:192:4: replace | with ^ in scan_block`. Both intrinsic results are cast from unsigned 32-bit masks to `u64`; the low operand is in `[0, 2^32-1]` and the high operand occupies exactly bits 32–63 after shifting. Therefore their AND is zero and OR equals XOR for every possible pair. The scalar mask oracle exercises all byte values at every position, including the 31/32 boundary and high bit 63. The gate admits only this exact missed identity while the two checked source expressions remain unchanged. Any other missed mutant, timeout, incomplete identity set or unqualified host fails the gate.
