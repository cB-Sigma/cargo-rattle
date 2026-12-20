//! End to end, with a real Rattle toolchain: `cargo test -- --ignored`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const TOOL: &str = env!("CARGO_BIN_EXE_cargo-rattle");

fn scratch(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    fs::create_dir_all(&folder).unwrap();
    folder
}

fn build(crate_dir: &Path, out_dir: &Path) -> Output {
    Command::new(TOOL)
        .arg("build")
        .arg("--out-dir")
        .arg(out_dir)
        .arg(crate_dir)
        .output()
        .unwrap()
}

#[test]
#[ignore = "needs a Rattle toolchain"]
fn the_demo_runs_what_rattle_proved() {
    let demo = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/adder-demo");
    let output = Command::new(env!("CARGO"))
        .args(["run", "--quiet", "--target-dir"])
        .arg(scratch("demo-target"))
        .current_dir(&demo)
        .env("CARGO_RATTLE", TOOL)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let expected = "\
2 + 3 = 5
u32::MAX + 7 saturates to 4294967295
40 + 2 = 42
sum of [1, 2, 3, 4294967295] = 4294967301
sum of nothing = 0
doubled = [2, 4, 6, 4294967294]
";
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
}

#[test]
#[ignore = "needs a Rattle toolchain"]
fn a_crate_whose_proof_fails_is_not_built() {
    let adder = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/adder");
    let broken = scratch("broken_adder");
    fs::create_dir_all(broken.join("src")).unwrap();
    fs::create_dir_all(broken.join("proofs")).unwrap();
    fs::copy(
        adder.join("proofs/Lib.antt"),
        broken.join("proofs/Lib.antt"),
    )
    .unwrap();
    let source = fs::read_to_string(adder.join("src/lib.rt")).unwrap();
    let guard = "if a > u32::MAX - b { u32::MAX } else { add(a, b) }";
    // Without the guard, nothing shows that the sum fits.
    assert!(source.contains(guard));
    fs::write(
        broken.join("src/lib.rt"),
        source.replace(guard, "add(a, b)"),
    )
    .unwrap();

    let out_dir = scratch("broken-out");
    let output = build(&broken, &out_dir);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("add-requires"));
    assert!(!out_dir.join("libbroken_adder.so").exists());
}
