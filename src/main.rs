//! `cargo rattle`: use Rattle libraries from Cargo projects.

mod bindings;
mod steps;
mod toolchain;

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;
use toolchain::Toolchain;

const USAGE: &str = "\
cargo-rattle: use Rattle libraries from Cargo projects (experimental)

Usage: cargo rattle <command>

Commands:
  build [OPTION]... CRATE_DIR
            Check a Rattle library crate's proofs, build it into lib<name>.so, and
            write Rust bindings for its exports into <name>.rs
  doctor    Check that this machine and its Rattle toolchain can be used
  help      Print this text

Options of build:
  --out-dir DIR   Where to write the shared object and the steps' files (default: target/rattle)
  --name NAME     The crate's name (default: the folder's name)
  --unproved      Check no proofs. Rattle makes no guarantees for such a build
  --cargo         Print the `cargo::` lines that link the library, for a build script
  -v, --verbose   Print each command
";

fn main() -> ExitCode {
    // Cargo runs `cargo-rattle rattle ARGS..`; run directly, there is no `rattle` word.
    let mut args: Vec<String> = env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("rattle") {
        args.remove(0);
    }
    match args.first().map(String::as_str) {
        Some("doctor") => doctor(),
        Some("build") => match build(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("error: {error}");
                ExitCode::FAILURE
            }
        },
        None | Some("help" | "--help" | "-h") => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("error: unknown command `{other}`\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn build(args: &[String]) -> Result<(), String> {
    let mut request = steps::Request {
        crate_dir: PathBuf::new(),
        name: None,
        out_dir: PathBuf::from("target/rattle"),
        proved: true,
        verbose: false,
    };
    let mut crate_dir = None;
    let mut for_cargo = false;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let mut value = || rest.next().cloned().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--out-dir" => request.out_dir = PathBuf::from(value()?),
            "--name" => request.name = Some(value()?),
            "--unproved" => request.proved = false,
            "--cargo" => for_cargo = true,
            "-v" | "--verbose" => request.verbose = true,
            option if option.starts_with('-') => return Err(format!("unknown option `{option}`")),
            _ if crate_dir.is_some() => return Err("build takes one crate folder".to_owned()),
            folder => crate_dir = Some(PathBuf::from(folder)),
        }
    }
    request.crate_dir = crate_dir.ok_or("build needs a crate folder")?;

    let built = steps::build(&Toolchain::find()?, &request)?;
    let folder = built.library.parent().unwrap_or(&built.library).display();
    if for_cargo {
        println!("cargo::rustc-link-search=native={folder}");
        println!("cargo::rustc-link-lib=dylib={}", built.name);
        println!("cargo::rustc-link-arg=-Wl,-rpath,{folder}");
        println!("cargo::rerun-if-changed={}", request.crate_dir.display());
    }
    // A build script's standard output is Cargo's, so the result goes to standard error.
    if built.proved {
        eprintln!(
            "result: PROOFS CHECKED for `{}`. No theorem covers the code that calls it.",
            built.name
        );
    } else {
        eprintln!(
            "result: BUILT WITHOUT PROOFS. `{}` has no guarantees.",
            built.name
        );
    }
    for skipped in &built.skipped {
        eprintln!(
            "warning: no binding for `{}`: {}",
            skipped.name, skipped.reason
        );
    }
    eprintln!(
        "wrote {} and {}",
        built.library.display(),
        built.bindings.display()
    );
    Ok(())
}

/// One line of the doctor's report.
struct Check {
    name: &'static str,
    ok: bool,
    detail: String,
}

fn doctor() -> ExitCode {
    let checks = run_checks();
    for check in &checks {
        let mark = if check.ok { "ok  " } else { "FAIL" };
        println!("{mark}  {:<10} {}", check.name, check.detail);
    }
    if checks.iter().all(|check| check.ok) {
        println!("\nThis machine can use cargo-rattle.");
        ExitCode::SUCCESS
    } else {
        println!("\nNot ready. Rattle supports only x86-64 Linux with AVX2, and needs its toolchain installed.");
        ExitCode::FAILURE
    }
}

fn run_checks() -> Vec<Check> {
    let mut checks = vec![
        Check {
            name: "target",
            ok: cfg!(all(target_arch = "x86_64", target_os = "linux")),
            detail: format!("{}-{}", env::consts::ARCH, env::consts::OS),
        },
        Check {
            name: "avx2",
            ok: has_avx2(),
            detail: "required by the Rattle compiler".into(),
        },
    ];
    checks.push(match Toolchain::find() {
        Ok(toolchain) => Check {
            name: "rattle",
            ok: true,
            detail: toolchain.rattle.display().to_string(),
        },
        Err(error) => Check {
            name: "rattle",
            ok: false,
            detail: format!("{error} (set RATTLE_HOME, or install into ~/.rattle)"),
        },
    });
    for name in ["cc", "rustc"] {
        checks.push(match toolchain::find_on_path(name) {
            Some(path) => Check {
                name,
                ok: true,
                detail: path.display().to_string(),
            },
            None => Check {
                name,
                ok: false,
                detail: "not found on PATH".into(),
            },
        });
    }
    checks
}

fn has_avx2() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("avx2")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}
