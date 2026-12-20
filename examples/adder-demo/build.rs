//! Proves and builds the Rattle crate beside this one, and tells Cargo how to link it.

use std::env;
use std::process::Command;

fn main() {
    let tool = env::var("CARGO_RATTLE").unwrap_or_else(|_| "cargo-rattle".to_owned());
    let out_dir = format!("{}/rattle", env::var("OUT_DIR").unwrap());
    let output = Command::new(&tool)
        .args(["build", "--cargo", "--out-dir", &out_dir, "../adder"])
        // Optimize the Rattle code when Cargo optimizes the Rust code.
        .args((env::var("PROFILE").as_deref() == Ok("release")).then_some("--release"))
        .output()
        .unwrap_or_else(|error| panic!("can't run {tool}: {error}; install cargo-rattle, or set CARGO_RATTLE"));
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "cargo-rattle failed");
    print!("{}", String::from_utf8_lossy(&output.stdout));
    println!("cargo::rerun-if-env-changed=CARGO_RATTLE");
}
