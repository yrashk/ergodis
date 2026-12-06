# Ergodis capacity benchmark

Run these commands from the Ergodis checkout root. The benchmark links the Rust library from that checkout. Use Rust 1.95.0 or newer.

For the direct CBC comparison, install the CBC 2.10 development library, a C compiler and `pkg-config`. The build probes for the `cbc` package and enables the direct CBC rows when it can compile the shim. The C header supplies the sparse-matrix index type. If CBC is unavailable, the runner prints a skip reason and measures Ergodis. Set `CBC_NO_PKG_CONFIG=1` to skip direct CBC explicitly.

```sh
CAPACITY_LIBRARIES_ONLY=1 OPENBLAS_NUM_THREADS=1 \
  cargo bench --locked --manifest-path benches/capacity-divan/Cargo.toml --bench capacity
```

This mode bypasses external-program checks and runs the library rows only. The whole-orders case uses two CBC models. The first proves the best order count, then a second model fixes that count and maximizes shipped units.

To include process measurements, build the optional Ergodis CLI and optionally install MiniZinc with CBC and Gecode.

```sh
cargo build --locked --release --features parallel --bin ergodis
export ERGODIS_BIN="$PWD/target/release/ergodis"
cargo bench --locked --manifest-path benches/capacity-divan/Cargo.toml --bench capacity
cargo bench --locked --manifest-path benches/capacity-divan/Cargo.toml --bench capacity -- --diagnostics
```

Set `MINIZINC_BIN` if MiniZinc is outside `PATH`. The benchmark probes external executables and solver backends independently, prints why it skips an unavailable path, and continues running the available paths. The diagnostic run also skips unavailable backends.

The benchmark uses nine Divan samples, each with one complete solve request. It checks the objectives against an independent capacity oracle and validates witnesses. The CLI whole-orders request launches twice and uses the first stage's proven count in the second model.

## Timing scopes

| Measurement | Included work |
| --- | --- |
| Ergodis library | `solve` on prebuilt typed input, including witness construction |
| CBC library | Build and destroy a CBC model per stage through its C interface, solve, and reconstruct the witness |
| Ergodis CLI or MiniZinc/CBC | Launch, transfer of prebuilt input, model compilation where applicable, solve, response parsing and process exit |
| `--version` baseline | Launch, version output and process exit |
| One-variable solve baseline | A complete CLI request on a minimal instance, including solver setup and a trivial optimization |
| CBC `flatTime` and `solveTime` | Separate diagnostic medians from MiniZinc and CBC, with the two whole-orders stages summed per trial |

To estimate wall time beyond the minimal solver process path, subtract the one-variable median from the workload median. Use two CBC baselines for whole orders. This difference still includes workload-dependent transfer, model compilation, and output parsing. The direct library measurements include model setup and witness construction in the same process. The full Gecode fixtures get one proof attempt each in the diagnostic run. Report the proof status with elapsed time.
