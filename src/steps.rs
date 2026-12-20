//! Building a Rattle library crate into a shared object that foreign code can link.
//!
//! The steps follow upstream's `rattle_exports` and `rattle_join` rules: compile the crate, write an object
//! that names its exported functions, have the system's linker make an *image* of that, and let the
//! compiler add the Rattle code to the image.

use crate::bindings;
use crate::toolchain::Toolchain;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Request {
    /// The crate's folder, with `src/lib.rt`.
    pub crate_dir: PathBuf,
    pub name: Option<String>,
    pub out_dir: PathBuf,
    /// Check the crate's proofs first, and stop if they fail.
    pub proved: bool,
    pub verbose: bool,
}

pub struct Built {
    pub name: String,
    pub library: PathBuf,
    /// Rust source with a wrapper for each export, for `include!`.
    pub bindings: PathBuf,
    /// The exports that have no wrapper, and why.
    pub skipped: Vec<bindings::Skipped>,
    pub proved: bool,
}

pub fn build(toolchain: &Toolchain, request: &Request) -> Result<Built, String> {
    let crate_dir = absolute(&request.crate_dir)?;
    let root = ["lib.rt", "lib.rs"]
        .iter()
        .map(|file| crate_dir.join("src").join(file))
        .find(|file| file.is_file())
        .ok_or(format!("{} has no src/lib.rt", crate_dir.display()))?;
    let name = crate_name(request.name.as_deref(), &crate_dir)?;
    if toolchain.library.contains(&name) {
        return Err(format!(
            "the crate can't be named `{name}`, which is a library crate; pass --name"
        ));
    }

    fs::create_dir_all(&request.out_dir)
        .map_err(|error| format!("can't create {}: {error}", request.out_dir.display()))?;
    let out_dir = absolute(&request.out_dir)?;
    let stem = text(&out_dir.join(&name))?;
    let root = text(&root)?;
    let step = |words: Vec<String>| {
        run(
            Command::new(&toolchain.rattle)
                .args(words)
                .current_dir(&toolchain.root),
            request.verbose,
        )
    };

    if request.proved {
        let theorem =
            toolchain.step_words("theorem", &name, &stem, &root, &proof_files(&crate_dir)?)?;
        // The typing step reads the same logic and the same contracts below as the theorem did.
        let shared: Vec<String> = [
            "--logic-hashes",
            "--logic",
            "--checked-logic",
            "--contracts",
        ]
        .iter()
        .flat_map(|option| pairs(&theorem, option))
        .collect();
        step(theorem)?;
        let mut typing = words(&[
            "typing",
            "--crate-name",
            &name,
            "--threads",
            "2",
            "--output",
            &format!("{stem}.typing"),
        ]);
        typing.extend(shared);
        typing.push(format!("{stem}.theorem"));
        step(typing)?;
    }

    step(toolchain.step_words("bodies", &name, &stem, &root, &[])?)?;

    let mut object = words(&[
        "object",
        "--crate-name",
        &name,
        "--threads",
        "1",
        "--output",
        &format!("{stem}.rts"),
        &format!("{stem}.rtb"),
    ]);
    object.extend(
        toolchain
            .library
            .iter()
            .map(|it| toolchain.library_file(it, "rtg")),
    );
    step(object)?;

    let mut objects: Vec<String> = toolchain
        .library
        .iter()
        .map(|it| toolchain.library_file(it, "rts"))
        .collect();
    objects.push(format!("{stem}.rts"));

    let imports = format!("{stem}.imports.o");
    let mut words_of_imports = words(&[
        "imports",
        "--crate-name",
        &name,
        "--threads",
        "1",
        "--output",
        &imports,
    ]);
    words_of_imports.extend(objects.iter().cloned());
    step(words_of_imports)?;

    // A thread runs Rattle's code as it ends, so the shared object has to stay loaded.
    let image = format!("{stem}.image.so");
    run(
        Command::new("cc").args([
            "-shared",
            "-o",
            &image,
            &imports,
            "-Wl,-z,nodelete",
            "-lc",
            "-lpthread",
        ]),
        request.verbose,
    )?;

    let library = out_dir.join(format!("lib{name}.so"));
    let mut link = words(&[
        "link",
        "--unproved",
        "--crate-name",
        &name,
        "--threads",
        "1",
        "--output",
        &text(&library)?,
        "--image",
        &image,
    ]);
    link.extend(objects);
    step(link)?;

    let mut found = bindings::Found::default();
    for file in source_files(&crate_dir.join("src"))? {
        let source = fs::read_to_string(&file)
            .map_err(|error| format!("can't read {}: {error}", file.display()))?;
        let more = bindings::scan(&source);
        found.exports.extend(more.exports);
        found.skipped.extend(more.skipped);
    }
    let bindings = out_dir.join(format!("{name}.rs"));
    fs::write(
        &bindings,
        bindings::render(&name, request.proved, &found.exports),
    )
    .map_err(|error| format!("can't write {}: {error}", bindings.display()))?;

    Ok(Built {
        name,
        library,
        bindings,
        skipped: found.skipped,
        proved: request.proved,
    })
}

/// The crate's AnTT files as the theorem step takes them, in the way of rattleup's `rattle-run`.
fn proof_files(crate_dir: &Path) -> Result<Vec<String>, String> {
    let mut extra = Vec::new();
    let proofs = crate_dir.join("proofs");
    add_files(&mut extra, "--antt", &proofs, "")?;
    add_files(&mut extra, "--spec", &crate_dir.join("specs"), "")?;
    add_files(&mut extra, "--spec", &crate_dir.join("lemmas"), "Lemmas/")?;
    let impls = proofs.join("Impls.antt");
    if impls.is_file() {
        extra.push("--spec".to_owned());
        extra.push(format!("../proofs/Impls.antt={}", text(&impls)?));
    }
    add_files(
        &mut extra,
        "--spec",
        &proofs.join("Impls"),
        "../proofs/Impls/",
    )?;
    Ok(extra)
}

fn add_files(
    extra: &mut Vec<String>,
    option: &str,
    folder: &Path,
    prefix: &str,
) -> Result<(), String> {
    for file in antt_files(folder)? {
        let below = file
            .strip_prefix(folder)
            .map_err(|error| error.to_string())?;
        extra.push(option.to_owned());
        extra.push(format!("{prefix}{}={}", text(below)?, text(&file)?));
    }
    Ok(())
}

fn antt_files(folder: &Path) -> Result<Vec<PathBuf>, String> {
    files_with(folder, &["antt"])
}

fn source_files(folder: &Path) -> Result<Vec<PathBuf>, String> {
    files_with(folder, &["rt", "rs"])
}

/// Every file below a folder with one of these extensions, sorted. A folder that doesn't exist has none.
fn files_with(folder: &Path, extensions: &[&str]) -> Result<Vec<PathBuf>, String> {
    let mut found = Vec::new();
    let mut pending = vec![folder.to_path_buf()];
    while let Some(next) = pending.pop() {
        let Ok(entries) = fs::read_dir(&next) else {
            continue;
        };
        for entry in entries {
            let path = entry.map_err(|error| error.to_string())?.path();
            if path.is_dir() {
                pending.push(path);
            } else if path
                .extension()
                .and_then(|it| it.to_str())
                .is_some_and(|it| extensions.contains(&it))
            {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

/// Each value that follows `option` in a list of words, with the option before it.
fn pairs(all: &[String], option: &str) -> Vec<String> {
    all.windows(2)
        .filter(|pair| pair[0] == option)
        .flat_map(|pair| pair.to_vec())
        .collect()
}

fn crate_name(given: Option<&str>, crate_dir: &Path) -> Result<String, String> {
    let name = match given {
        Some(name) => name.to_owned(),
        None => {
            let folder = crate_dir
                .file_name()
                .and_then(|it| it.to_str())
                .ok_or("the crate's folder has no name; pass --name")?;
            folder.replace('-', "_")
        }
    };
    let valid = !name.is_empty()
        && !name.starts_with(|first: char| first.is_ascii_digit())
        && name
            .chars()
            .all(|it| it.is_ascii_alphanumeric() || it == '_');
    if valid {
        Ok(name)
    } else {
        Err(format!("`{name}` is not a crate name; pass --name"))
    }
}

fn run(command: &mut Command, verbose: bool) -> Result<(), String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let step = command
        .get_args()
        .next()
        .map(|it| it.to_string_lossy().into_owned())
        .unwrap_or_default();
    if verbose {
        let line: Vec<_> = command.get_args().map(|it| it.to_string_lossy()).collect();
        eprintln!("+ {program} {}", line.join(" "));
    }
    let status = command
        .status()
        .map_err(|error| format!("can't run {program}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("`{program} {step}` failed"))
    }
}

fn words(all: &[&str]) -> Vec<String> {
    all.iter().map(|it| (*it).to_owned()).collect()
}

fn absolute(path: &Path) -> Result<PathBuf, String> {
    path.canonicalize()
        .map_err(|error| format!("{}: {error}", path.display()))
}

fn text(path: &Path) -> Result<String, String> {
    path.to_str()
        .map(str::to_owned)
        .ok_or(format!("{} is not UTF-8", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_a_crate_after_its_folder() {
        assert_eq!(
            crate_name(None, Path::new("/x/my-parser")).unwrap(),
            "my_parser"
        );
        assert_eq!(
            crate_name(Some("adder"), Path::new("/x/y")).unwrap(),
            "adder"
        );
        assert!(crate_name(None, Path::new("/x/9lives")).is_err());
        assert!(crate_name(Some("a b"), Path::new("/x/y")).is_err());
    }

    #[test]
    fn picks_out_the_values_of_an_option() {
        let all = words(&[
            "theorem",
            "--contracts",
            "a",
            "--interface",
            "b",
            "--contracts",
            "c",
            "root",
        ]);
        assert_eq!(
            pairs(&all, "--contracts"),
            ["--contracts", "a", "--contracts", "c"]
        );
    }

    #[test]
    fn lists_antt_files_sorted_and_with_their_names() {
        let folder =
            std::env::temp_dir().join(format!("cargo-rattle-proofs-{}", std::process::id()));
        fs::create_dir_all(folder.join("proofs/Deep")).unwrap();
        fs::create_dir_all(folder.join("lemmas")).unwrap();
        for file in [
            "proofs/Lib.antt",
            "proofs/Deep/More.antt",
            "proofs/notes.txt",
            "lemmas/Sums.antt",
        ] {
            fs::write(folder.join(file), "").unwrap();
        }
        let dir = folder.to_str().unwrap();
        assert_eq!(
            proof_files(&folder).unwrap(),
            [
                "--antt".to_owned(),
                format!("Deep/More.antt={dir}/proofs/Deep/More.antt"),
                "--antt".to_owned(),
                format!("Lib.antt={dir}/proofs/Lib.antt"),
                "--spec".to_owned(),
                format!("Lemmas/Sums.antt={dir}/lemmas/Sums.antt"),
            ]
        );
        fs::remove_dir_all(&folder).unwrap();
    }
}
