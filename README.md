# cargo-rattle

Use verified [Rattle](https://github.com/anthropics/rattle) libraries from Rust and Cargo.

`cargo rattle build` checks the proofs of a Rattle library and of the crates below it, builds them into one
shared object, and writes Rust bindings for its exports. The examples here call a small proved crate, and
upstream's verified zlib, from programs that `cargo run` starts.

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
in the layout that rattleup installs. `tools/install-toolchain.sh` downloads the release that cargo-rattle is
tested with, about 900 MB, and checks it against a SHA-256 pinned in the script. That build is unofficial:
read the script, and upstream's warnings, before you trust it.

```sh
git clone https://github.com/cB-Sigma/cargo-rattle
cd cargo-rattle
sh tools/install-toolchain.sh
cargo install cargo-rattle    # or `cargo install --path .` for this checkout
cargo rattle doctor
cd examples/adder-demo
cargo run
```

```
2 + 3 = 5
u32::MAX + 7 saturates to 4294967295
40 + 2 = 42
40 + 2, checked = Some(42)
u32::MAX + 1, checked = None
sum of [1, 2, 3, 4294967295] = 4294967301
sum of nothing = 0
doubled = [2, 4, 6, 4294967294]
Stats { count: 4, sum: 4294967306 }
merged = Stats { count: 5, sum: 4294967406 }
```

[`examples/adder`](examples/adder) is a Rattle crate with contracts, a struct and six exported functions.
[`examples/adder-demo`](examples/adder-demo) is a Cargo package whose build script runs
`cargo-rattle build --cargo`, which proves the crate, builds `libadder.so`, writes `adder.rs` and prints the
lines that tell Cargo how to link it. The demo takes the bindings with `include!`. If a proof fails, the
build fails and prints Rattle's counterexample.

## A real library: upstream's verified zlib

[`examples/zlib-demo`](examples/zlib-demo) calls the
[verified zlib](https://github.com/anthropics/rattle/blob/main/rattle/examples/zlib/README.md) that ships
with Rattle. Its sources are not copied here: a script fetches just that example from upstream.

```sh
sh tools/fetch-zlib-source.sh ~/rattle-src
export RATTLE_SRC=~/rattle-src
cd examples/zlib-demo
cargo run --release
```

```
level  0: 108890 bytes -> 108906 bytes, round trip ok
level  1: 108890 bytes -> 5236 bytes, round trip ok
level  6: 108890 bytes -> 3589 bytes, round trip ok
level 10: 108890 bytes -> 3620 bytes, round trip ok
a stream from another zlib (5137 bytes) decodes to the same text
a short buffer, a damaged stream and an empty input are each handled
```

The build proves all eleven crates, upstream's ten and the small one in
[`rattle/zlib_ffi`](examples/zlib-demo/rattle/zlib_ffi), in about 80 seconds on four cores. The demo also
checks the result against [flate2](https://crates.io/crates/flate2), an independent zlib, in both directions.

`zlib_ffi` shows the pattern for a function with a precondition. Upstream's `compress` requires an output
buffer with room for the worst case, which Rust can't prove. So the export tests the room itself and
returns 0 without it, and Rattle proves that the test is enough. Its own contract then restates upstream's
theorem at the boundary:

```rattle
pub extern "C" fn zlib_compress(data: &[u8], level: u8, out: &mut [u8]) -> usize
    ensures decodes { 0 < result → twin.decode (take result out.new) ≡ Some data.now }
```

## Commands

| Command | What it does |
|---|---|
| `cargo rattle build CRATE_DIR` | Check the proofs, then write `lib<name>.so` and `<name>.rs` into `target/rattle` |
| `cargo rattle doctor` | Check the machine, the toolchain, `cc` and `rustc` |

Options of `build`:

| Option | Meaning |
|---|---|
| `--out-dir DIR` | Where the shared object, the bindings and the steps' files go |
| `--name NAME` | The crate's name, if not the folder's or the manifest's |
| `--release` | Optimize each crate with `-O3` |
| `--unproved` | Check no proofs. Rattle makes no guarantees for such a build |
| `--cargo` | Print the `cargo::` lines that link the library, for a build script |
| `-v` | Print each command |

A crate whose files, compiler and dependencies are unchanged since its last build in the same `--out-dir` is
not proved or compiled again.

## Crates below a crate: `Rattle.toml`

A crate that uses other Rattle crates lists them in a `Rattle.toml` in its folder. The file names every crate
below it, even indirectly, so crates from another source tree need no files of their own.

```toml
name = "zlib_ffi"   # optional; the folder's name otherwise
deps = ["zip"]      # the crates that this one uses, apart from the standard library

[crates.zip]
path = "${RATTLE_SRC}/rattle/examples/zlib/zip"
deps = ["format"]

[crates.format]
path = "${RATTLE_SRC}/rattle/examples/zlib/format"
```

A path is relative to the manifest's folder, and `${NAME}` stands for an environment variable. Each crate has
upstream's layout: `src/lib.rt`, and optionally `specs/`, `lemmas/` and `proofs/`.

## How it works

Rattle can join a library crate's code into a foreign executable or shared object
([upstream's notes](https://github.com/anthropics/rattle/blob/main/rattle/compiler/backend/abi/ffi/README.md#a-library)).
Under Bazel that is `rattle_library`, `rattle_exports` and `rattle_join`. `cargo rattle build` runs the same
compiler steps, for each crate after the crates that it uses:

1. `contracts`, `theorem` and `typing` check the crate's contracts, proofs and types.
2. `interface`, `bodies` and `object` compile it.

Then, once:

3. `imports` writes an object that names the exported functions.
4. `cc -shared` links that object into an *image*, with `-z nodelete`, as upstream requires.
5. `link --image` adds the Rattle code to the image. The result is `lib<name>.so`, which Rust links as usual.

## Bindings

`build` reads the top crate's source and writes a Rust function for each `pub extern "C" fn` that has
`#[unsafe(no_mangle)]` or `#[unsafe(export_name = "..")]`.

| The export | Its wrapper |
|---|---|
| Has no `requires` clause and no raw pointer | Safe |
| Has a `requires` clause, or a raw pointer | `unsafe`, with the clause quoted under `# Safety` |
| Has `requires` clauses that are all simple arithmetic | Also a safe `NAME_checked`, which returns an `Option` |
| Has a type that isn't listed below | None, and `build` prints a warning that says why |

The types that can cross:

- **Numbers, `bool` and `char`**, as parameters and results.
- **Slices of those**, `&[u8]` or `&mut [u32]`, as parameters. A slice crosses as its address and its length,
  as Rattle passes one to C.
- **`#[repr(C)]` structs** that are `pub`, have named fields that are all `pub`, and hold only numbers,
  `bool`s, `char`s, arrays of them, or other such structs. The bindings define the same struct in Rust.
  A struct with a private field is refused, since the field may have an invariant that Rust could break.
- **References** to a number or to such a struct, `&Stats` or `&mut u32`, as parameters.
- **Raw pointers** to those, which make the wrapper `unsafe`.

A function can't return a slice or a string. To return bytes, take a `&mut [u8]` to write into and return
the length, as the zlib example does. Text crosses as a `&[u8]`.

### Checked wrappers

Nothing proves that a Rust caller meets a `requires` clause. Where every clause of an export is a comparison
of sums, products and powers of its unsigned integer parameters, slice lengths and literals, the bindings
also have a function that tests the clauses first:

```rust
/// Calls [`adder_add_exact`] if its `requires` holds, and returns `None` if it doesn't:
///
/// a + b < 2 ^ 32
pub fn adder_add_exact_checked(a: u32, b: u32) -> Option<u32> { .. }
```

The test computes in 128 bits with checked operations, and a clause that overflows them counts as failing.
So it can refuse a call that the clause allows, but it never allows one that the clause refuses. A clause
with subtraction, division, signed numbers or a function of the specs gets no test, and its export has only
the `unsafe` wrapper. For those, check in Rattle, as `zlib_ffi` does.

The source is read as text, not parsed by the compiler. An export that a macro writes isn't found.

## Limits today

- The bindings cover the top crate's exports only, and no callbacks, enums, or structs with unnamed fields.
- A crate's `axioms`, `unproved` modules and `processor` from upstream's Bazel rules have no option here,
  so a crate that needs one can't be built yet.
- A library that uses `std` has to mark a `#[global_allocator]`, as the examples do.
- The shared object is found through an rpath to Cargo's build folder, so the program isn't relocatable.
- Nothing is cached between `--out-dir`s, so each Cargo profile proves the crates once for itself.

## What a proof still covers

Be clear about this before relying on anything built here:

- The proofs are about the Rattle crates' own contracts. No theorem covers the joined program, and
  upstream says that a program which foreign code calls into gets no verdict.
- Rust callers have to meet each function's `requires` clause. Nothing proves that they do, though a
  checked wrapper tests it.
- A contract can say less than it seems to. Read the contracts of what you call.
- Rattle is an unaudited research preview with known holes, and upstream does not maintain it.
- Only x86-64 Linux with AVX2 is supported.

## Tests

```sh
cargo test                        # unit tests, no toolchain needed
cargo test -- --include-ignored   # also the end-to-end tests
```

The end-to-end tests need a Rattle toolchain, and `RATTLE_SRC` as the zlib example does. CI runs both on
every push. A tag `vX.Y.Z` that matches the version in `Cargo.toml` publishes to crates.io and creates the
GitHub release.

## License

Apache License 2.0. See [LICENSE](LICENSE).
