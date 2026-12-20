//! `cargo rattle`: use Rattle libraries from Cargo projects.
//!
//! Only `doctor` exists so far. See the README for the plan.

use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
cargo-rattle: use Rattle libraries from Cargo projects (experimental)

Usage: cargo rattle <command>

Commands:
  doctor    Check that this machine and its Rattle toolchain can be used
  help      Print this text
";

fn main() -> ExitCode {
    // Cargo runs `cargo-rattle rattle ARGS..`; run directly, there is no `rattle` word.
    let mut args: Vec<String> = env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("rattle") {
        args.remove(0);
    }
    match args.first().map(String::as_str) {
        Some("doctor") => doctor(),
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
    let target_ok = cfg!(all(target_arch = "x86_64", target_os = "linux"));
    let mut checks = vec![
        Check {
            name: "target",
            ok: target_ok,
            detail: format!("{}-{}", env::consts::ARCH, env::consts::OS),
        },
        Check { name: "avx2", ok: has_avx2(), detail: "required by the Rattle compiler".into() },
    ];
    checks.push(match find_toolchain() {
        Some(path) => Check { name: "rattle", ok: true, detail: path.display().to_string() },
        None => Check {
            name: "rattle",
            ok: false,
            detail: "not found in $RATTLE_HOME/bin, ~/.rattle/bin or PATH".into(),
        },
    });
    for (name, tool) in [("cc", "cc"), ("rustc", "rustc")] {
        checks.push(match find_on_path(tool) {
            Some(path) => Check { name, ok: true, detail: path.display().to_string() },
            None => Check { name, ok: false, detail: "not found on PATH".into() },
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

/// The `rattle` compiler: `$RATTLE_HOME/bin`, then `~/.rattle/bin`, then PATH.
fn find_toolchain() -> Option<PathBuf> {
    let home = env::var_os("RATTLE_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| Path::new(&home).join(".rattle")));
    toolchain_in(home.as_deref()).or_else(|| find_on_path("rattle"))
}

fn toolchain_in(home: Option<&Path>) -> Option<PathBuf> {
    let candidate = home?.join("bin").join("rattle");
    is_executable(&candidate).then_some(candidate)
}

fn find_on_path(tool: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    env::split_paths(&path).map(|dir| dir.join(tool)).find(|candidate| is_executable(candidate))
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata().map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0).unwrap_or(false)
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn finds_a_toolchain_only_when_it_is_executable() {
        let home = env::temp_dir().join(format!("cargo-rattle-test-{}", std::process::id()));
        let bin = home.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let rattle = bin.join("rattle");
        fs::write(&rattle, "").unwrap();

        fs::set_permissions(&rattle, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(toolchain_in(Some(&home)), None);

        fs::set_permissions(&rattle, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(toolchain_in(Some(&home)), Some(rattle));

        assert_eq!(toolchain_in(None), None);
        fs::remove_dir_all(&home).unwrap();
    }
}
