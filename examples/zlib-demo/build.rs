//! Proves and builds upstream's verified zlib with the crate in rattle/zlib_ffi, and tells Cargo how to link it.
//!
//! Needs RATTLE_SRC, the folder of a checkout of https://github.com/anthropics/rattle.

use std::env;
use std::process::Command;

fn main() {
    println!("cargo::rerun-if-env-changed=CARGO_RATTLE");
    println!("cargo::rerun-if-env-changed=RATTLE_SRC");
    let tool = env::var("CARGO_RATTLE").unwrap_or_else(|_| "cargo-rattle".to_owned());
    let out_dir = format!("{}/rattle", env::var("OUT_DIR").unwrap());
    let output = Command::new(&tool)
        .args(["build", "--cargo", "--out-dir", &out_dir, "rattle/zlib_ffi"])
        // Optimize the Rattle code when Cargo optimizes the Rust code.
        .args((env::var("PROFILE").as_deref() == Ok("release")).then_some("--release"))
        .output()
        .unwrap_or_else(|error| panic!("can't run {tool}: {error}; install cargo-rattle, or set CARGO_RATTLE"));
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "cargo-rattle failed");
    print!("{}", String::from_utf8_lossy(&output.stdout));
}
