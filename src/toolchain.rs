//! Finding an installed Rattle toolchain and reading its layout.
//!
//! The layout is the one that rattleup installs: `bin/rattle`, and `toolchain/root` with the standard
//! library's prebuilt files, and `toolchain/steps` with the argument list of each proving step.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

pub struct Toolchain {
    /// The compiler.
    pub rattle: PathBuf,
    /// The folder that every step runs in. The paths in the argument lists are relative to it.
    pub root: PathBuf,
    steps: PathBuf,
    /// Where the library's files are, below `root`.
    bin_dir: String,
    /// The standard library's crates, with each crate after those that it uses.
    pub library: Vec<String>,
}

impl Toolchain {
    /// The toolchain in `$RATTLE_HOME`, or else in `~/.rattle`.
    pub fn find() -> Result<Toolchain, String> {
        let home = home().ok_or("neither RATTLE_HOME nor HOME is set")?;
        Toolchain::at(&home)
    }

    pub fn at(home: &Path) -> Result<Toolchain, String> {
        let rattle = home.join("bin").join("rattle");
        if !is_executable(&rattle) {
            return Err(format!("no compiler at {}", rattle.display()));
        }
        let steps = home.join("toolchain").join("steps");
        let layout = steps.join("layout");
        let text = fs::read_to_string(&layout)
            .map_err(|error| format!("can't read {}: {error}", layout.display()))?;
        let value = |key: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
                .map(str::to_owned)
                .ok_or(format!("{} has no {key}", layout.display()))
        };
        Ok(Toolchain {
            rattle,
            root: home.join("toolchain").join("root"),
            steps,
            bin_dir: value("BIN")?,
            library: value("LIBRARY")?.split(',').map(str::to_owned).collect(),
        })
    }

    /// A file of a library crate, like `core.rtg`, relative to `root`.
    pub fn library_file(&self, name: &str, extension: &str) -> String {
        format!("{}/library/{name}/{name}.{extension}", self.bin_dir)
    }

    /// The words of a step's argument list, with the crate's own values filled in.
    pub fn step_words(
        &self,
        step: &str,
        name: &str,
        out: &str,
        root: &str,
        extra: &[String],
    ) -> Result<Vec<String>, String> {
        let file = self.steps.join(format!("{step}.args"));
        let text = fs::read_to_string(&file)
            .map_err(|error| format!("can't read {}: {error}", file.display()))?;
        Ok(fill(&text, name, out, root, extra))
    }
}

fn fill(template: &str, name: &str, out: &str, root: &str, extra: &[String]) -> Vec<String> {
    let mut words = Vec::new();
    for line in template.lines() {
        if line == "@EXTRA@" {
            words.extend(extra.iter().cloned());
        } else {
            words.push(
                line.replace("@NAME@", name)
                    .replace("@OUT@", out)
                    .replace("@ROOT@", root),
            );
        }
    }
    words
}

/// Where a toolchain is installed, if the environment says.
pub fn home() -> Option<PathBuf> {
    env::var_os("RATTLE_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| Path::new(&home).join(".rattle")))
}

pub fn find_on_path(tool: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .map(|dir| dir.join(tool))
        .find(|candidate| is_executable(candidate))
}

pub fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn scratch(name: &str) -> PathBuf {
        let folder = env::temp_dir().join(format!("cargo-rattle-{name}-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn fills_a_template_and_puts_the_extra_words_in_place() {
        let extra = [
            "--antt".to_owned(),
            "Lib.antt=/c/proofs/Lib.antt".to_owned(),
        ];
        let words = fill(
            "theorem\n--crate-name\n@NAME@\n--output\n@OUT@.theorem\n@EXTRA@\n@ROOT@\n",
            "adder",
            "/o/adder",
            "/c/src/lib.rt",
            &extra,
        );
        assert_eq!(
            words,
            [
                "theorem",
                "--crate-name",
                "adder",
                "--output",
                "/o/adder.theorem",
                "--antt",
                "Lib.antt=/c/proofs/Lib.antt",
                "/c/src/lib.rt"
            ]
        );
    }

    #[test]
    fn reads_a_toolchain_only_when_the_compiler_is_executable() {
        let home = scratch("toolchain");
        fs::create_dir_all(home.join("bin")).unwrap();
        fs::create_dir_all(home.join("toolchain/steps")).unwrap();
        fs::write(
            home.join("toolchain/steps/layout"),
            "BIN=out/bin\nLIBRARY=core,os,std\nDEPS=core,std\n",
        )
        .unwrap();
        let rattle = home.join("bin/rattle");
        fs::write(&rattle, "").unwrap();

        fs::set_permissions(&rattle, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(Toolchain::at(&home).is_err());

        fs::set_permissions(&rattle, fs::Permissions::from_mode(0o755)).unwrap();
        let toolchain = Toolchain::at(&home).unwrap();
        assert_eq!(toolchain.library, ["core", "os", "std"]);
        assert_eq!(
            toolchain.library_file("core", "rtg"),
            "out/bin/library/core/core.rtg"
        );
        fs::remove_dir_all(&home).unwrap();
    }
}
