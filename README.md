# cargo-rattle

Use verified [Rattle](https://github.com/anthropics/rattle) libraries from Rust and Cargo.

**Status: early scaffold.** Only `cargo rattle doctor` works. Nothing here has been run against a real Rattle
compiler yet. Unofficial, and not affiliated with or endorsed by Anthropic.

## Why

Rattle is a Rust-like language whose programs carry machine-checked proofs. Upstream builds everything with
Bazel, and lists incremental adoption inside an existing Rust crate graph as an open question. Few people
will write whole programs in Rattle soon. The realistic use is to put one proved component, such as a parser
for untrusted input, into a Rust program that already exists. cargo-rattle aims to make that one command.

## Plan

Rattle can already join a library crate's code into a foreign executable or shared object
([upstream's notes](https://github.com/anthropics/rattle/blob/main/rattle/compiler/backend/abi/ffi/README.md#a-library)).
Under Bazel that is `rattle_exports` and `rattle_join`. By hand, the steps are:

1. Compile the Rattle crate and the crates below it to objects.
2. `rattle imports` writes an object with the names of the exported functions.
3. The system linker links that object into an *image*: an executable, or a shared object.
4. `rattle link --image IMAGE` adds the Rattle code to the image. Only the joined file can be run or loaded.

cargo-rattle will run these steps for a Cargo project:

- **`cargo rattle build`** builds a Rattle crate into a joined shared object that Rust links as usual.
- **Generated bindings** give each `extern "C"` export a safe Rust wrapper, with its contract in the docs.
- **Run-time checks of `requires` clauses** in the wrappers, where a clause can be decided, since Rust
  callers cannot prove them.
- **`cargo rattle doctor`** checks the machine and the toolchain. This exists today.

### First milestone

One small proved Rattle function, called from a binary that `cargo run` starts. Until that works, the plan
above is untested.

## What a proof still covers

Be clear about this before relying on anything built here:

- The proofs are about the Rattle crate's own contracts. No theorem covers the joined program, and
  upstream says that a program which foreign code calls into gets no verdict.
- Rust callers have to meet each function's `requires` clause. Nothing proves that they do.
- Rattle is an unaudited research preview with known holes, and upstream does not maintain it.
- Only x86-64 Linux with AVX2 is supported.

## Using it

```sh
cargo install --path .
cargo rattle doctor
```

`doctor` looks for the `rattle` compiler in `$RATTLE_HOME/bin`, then `~/.rattle/bin`, then `PATH`.

## License

Apache License 2.0. See [LICENSE](LICENSE).
