# cargo-rattle

Use verified [Rattle](https://github.com/anthropics/rattle) libraries from Rust and Cargo.

**Status: first milestone works.** `cargo rattle build` checks a Rattle library crate's proofs and builds it
into a shared object, and the example in this repository calls it from a program that `cargo run` starts.
It has been run only against the unofficial prebuilt compiler from
[rattleup](https://github.com/mikamika06/rattleup), at upstream commit `3237c1496`. Unofficial, and not
affiliated with or endorsed by Anthropic.

## Why

Rattle is a Rust-like language whose programs carry machine-checked proofs. Upstream builds everything with
Bazel, and lists incremental adoption inside an existing Rust crate graph as an open question. Few people
will write whole programs in Rattle soon. The realistic use is to put one proved component, such as a parser
for untrusted input, into a Rust program that already exists. cargo-rattle aims to make that one command.

## Try it

You need x86-64 Linux with AVX2, a C compiler, Rust, and a Rattle toolchain in `~/.rattle` or `$RATTLE_HOME`,
in the layout that rattleup installs.

```sh
cargo install --path .
cargo rattle doctor
cd examples/adder-demo
cargo run
```

```
2 + 3 = 5
u32::MAX + 7 saturates to 4294967295
```

[`examples/adder`](examples/adder) is a Rattle crate with one contract and one exported function.
[`examples/adder-demo`](examples/adder-demo) is a Cargo package whose build script runs
`cargo-rattle build --cargo`, which proves the crate, builds `libadder.so` and prints the lines that tell
Cargo how to link it. If a proof fails, the build fails and prints Rattle's counterexample.

## Commands

| Command | What it does |
|---|---|
| `cargo rattle build CRATE_DIR` | Check the crate's proofs, then build `lib<name>.so` into `target/rattle` |
| `cargo rattle doctor` | Check the machine, the toolchain, `cc` and `rustc` |

Options of `build`: `--out-dir DIR`, `--name NAME`, `--unproved` (check no proofs), `--cargo` (print the
`cargo::` lines for a build script), `-v`.

## How it works

Rattle can join a library crate's code into a foreign executable or shared object
([upstream's notes](https://github.com/anthropics/rattle/blob/main/rattle/compiler/backend/abi/ffi/README.md#a-library)).
Under Bazel that is `rattle_exports` and `rattle_join`. `cargo rattle build` runs the same compiler steps:

1. `theorem` and `typing` check the crate's contracts and proofs against the standard library's.
2. `bodies` and `object` compile the crate.
3. `imports` writes an object that names the exported functions.
4. `cc -shared` links that object into an *image*, with `-z nodelete`, as upstream requires.
5. `link --image` adds the Rattle code to the image. The result is `lib<name>.so`, which Rust links as usual.

## Limits today

- One crate that depends only on the standard library. No dependencies between Rattle crates yet.
- Bindings are written by hand, as an `extern "C"` block. Nothing generates them yet.
- Dev builds only, with no `-O3`.
- A library that uses `std` has to mark a `#[global_allocator]`, as the example does.
- The shared object is found through an rpath to Cargo's build folder, so the program isn't relocatable.

## Next

- Generate safe Rust wrappers from the crate's `extern "C"` exports, with each contract in the docs.
- Check a wrapper's `requires` clauses at run time where they can be decided.
- Dependencies between Rattle crates, and release builds.

## What a proof still covers

Be clear about this before relying on anything built here:

- The proofs are about the Rattle crate's own contracts. No theorem covers the joined program, and
  upstream says that a program which foreign code calls into gets no verdict.
- Rust callers have to meet each function's `requires` clause. Nothing proves that they do.
- Rattle is an unaudited research preview with known holes, and upstream does not maintain it.
- Only x86-64 Linux with AVX2 is supported.

## Tests

```sh
cargo test                        # unit tests, no toolchain needed
cargo test -- --include-ignored   # also the end-to-end tests, which need a Rattle toolchain
```

## License

Apache License 2.0. See [LICENSE](LICENSE).
