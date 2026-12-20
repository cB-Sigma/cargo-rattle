//! Building a Rattle library crate into a shared object that foreign code can link.
//!
//! The steps follow upstream's `rattle_exports` and `rattle_join` rules: compile the crate, write an object
//! that names its exported functions, have the system's linker make an *image* of that, and let the
//! compiler add the Rattle code to the image.

use crate::bindings;
use crate::manifest;
use crate::toolchain::Toolchain;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Request {
    /// The crate's folder, with `src/lib.rt`, and a `Rattle.toml` if it uses other crates.
    pub crate_dir: PathBuf,
    pub name: Option<String>,
    pub out_dir: PathBuf,
    /// Check each crate's proofs, and stop if they fail.
    pub proved: bool,
    /// Optimize each crate with -O3.
    pub release: bool,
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
    /// Every crate that the library is made of, apart from the standard library.
    pub crates: Vec<String>,
    /// The folders whose files the build read, for Cargo to watch.
    pub sources: Vec<PathBuf>,
}

/// What the steps of every crate take: the standard library's files and the logic.
struct Shared {
    interfaces: Vec<String>,
    codegen_interfaces: Vec<String>,
    contracts: Vec<String>,
    logic: Vec<String>,
    threads: String,
    release: bool,
}

/// A crate of the graph, with where its files are.
struct Unit {
    name: String,
    dir: PathBuf,
    root: String,
    stem: String,
    deps: Vec<String>,
    /// Every crate below it, even indirectly, with each after those that it uses.
    below: Vec<String>,
}

pub fn build(toolchain: &Toolchain, request: &Request) -> Result<Built, String> {
    let crate_dir = absolute(&request.crate_dir)?;
    let graph = manifest::graph(&crate_dir, request.name.as_deref())?;
    fs::create_dir_all(&request.out_dir)
        .map_err(|error| format!("can't create {}: {error}", request.out_dir.display()))?;
    let out_dir = absolute(&request.out_dir)?;

    let mut units: Vec<Unit> = Vec::new();
    for it in &graph {
        if toolchain.library.contains(&it.name) {
            return Err(format!("a crate can't be named `{}`, which is a library crate", it.name));
        }
        let dir = absolute(&it.dir)?;
        let root = ["lib.rt", "lib.rs"]
            .iter()
            .map(|file| dir.join("src").join(file))
            .find(|file| file.is_file())
            .ok_or(format!("{} has no src/lib.rt", dir.display()))?;
        let mut below: Vec<String> = Vec::new();
        for dep in &it.deps {
            let unit = units.iter().find(|unit| &unit.name == dep).ok_or(format!("`{dep}` is not built yet"))?;
            for name in unit.below.iter().chain([dep]) {
                if !below.contains(name) {
                    below.push(name.clone());
                }
            }
        }
        units.push(Unit {
            name: it.name.clone(),
            root: text(&root)?,
            stem: text(&out_dir.join(&it.name))?,
            dir,
            deps: it.deps.clone(),
            below,
        });
    }

    // The theorem step's list names the standard library's interfaces, its contracts and the logic.
    let theorem = toolchain.step_words("theorem", "", "", "", &[])?;
    let bodies = toolchain.step_words("bodies", "", "", "", &[])?;
    let shared = Shared {
        interfaces: pairs(&theorem, "--interface"),
        codegen_interfaces: pairs(&bodies, "--codegen-interface"),
        contracts: pairs(&theorem, "--contracts"),
        logic: ["--logic-hashes", "--logic", "--checked-logic"]
            .iter()
            .flat_map(|option| pairs(&theorem, option))
            .collect(),
        threads: std::thread::available_parallelism().map_or(1, |it| it.get()).to_string(),
        release: request.release,
    };

    let mut stamps: Vec<(String, u64)> = Vec::new();
    for unit in &units {
        let mode = format!("proved={} release={}", request.proved, request.release);
        let stamp = stamp_of(toolchain, unit, &stamps, &mode)?;
        let file = format!("{}.stamp", unit.stem);
        if fs::read_to_string(&file).is_ok_and(|it| it == stamp.to_string()) {
            eprintln!("       fresh `{}`", unit.name);
        } else {
            let _ = fs::remove_file(&file);
            if request.proved {
                eprintln!("     proving `{}`", unit.name);
                prove(toolchain, &shared, unit, &units, request.verbose)?;
            }
            eprintln!("   compiling `{}`", unit.name);
            compile(toolchain, &shared, unit, &units, request.verbose)?;
            fs::write(&file, stamp.to_string()).map_err(|error| format!("can't write {file}: {error}"))?;
        }
        stamps.push((unit.name.clone(), stamp));
    }

    let top = units.last().ok_or("there is no crate")?;
    let step = |words: Vec<String>| run_step(toolchain, words, request.verbose);
    let mut objects: Vec<String> = toolchain.library.iter().map(|it| toolchain.library_file(it, "rts")).collect();
    let extension = if request.release { "o3.rts" } else { "rts" };
    objects.extend(units.iter().map(|unit| format!("{}.{extension}", unit.stem)));

    let imports = format!("{}.imports.o", top.stem);
    let mut words_of_imports = words(&["imports", "--crate-name", &top.name, "--threads", "1", "--output", &imports]);
    words_of_imports.extend(objects.iter().cloned());
    step(words_of_imports)?;

    // A thread runs Rattle's code as it ends, so the shared object has to stay loaded.
    let image = format!("{}.image.so", top.stem);
    run(
        Command::new("cc").args(["-shared", "-o", &image, &imports, "-Wl,-z,nodelete", "-lc", "-lpthread"]),
        request.verbose,
    )?;

    let library = out_dir.join(format!("lib{}.so", top.name));
    let mut link = words(&[
        "link",
        "--unproved",
        "--crate-name",
        &top.name,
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
    for file in source_files(&top.dir.join("src"))? {
        let source = fs::read_to_string(&file).map_err(|error| format!("can't read {}: {error}", file.display()))?;
        let more = bindings::scan(&source);
        found.exports.extend(more.exports);
        found.structs.extend(more.structs);
        found.skipped.extend(more.skipped);
    }
    let bound = bindings::check(found);
    let bindings = out_dir.join(format!("{}.rs", top.name));
    fs::write(&bindings, bindings::render(&top.name, request.proved, &bound))
        .map_err(|error| format!("can't write {}: {error}", bindings.display()))?;

    Ok(Built {
        name: top.name.clone(),
        library,
        bindings,
        skipped: bound.skipped,
        proved: request.proved,
        crates: units.iter().map(|unit| unit.name.clone()).collect(),
        sources: units.iter().map(|unit| unit.dir.clone()).collect(),
    })
}

fn unit<'a>(units: &'a [Unit], name: &str) -> &'a Unit {
    units.iter().find(|unit| unit.name == name).expect("a crate below is in the graph")
}

/// The options that name the files of a crate's direct dependencies.
fn of_deps(it: &Unit, units: &[Unit], option: &str, extension: &str) -> Vec<String> {
    it.deps.iter().flat_map(|dep| [option.to_owned(), format!("{}.{extension}", unit(units, dep).stem)]).collect()
}

/// Checks a crate's contracts, its proofs and its types, as upstream's rules do for a crate that others use.
fn prove(toolchain: &Toolchain, shared: &Shared, it: &Unit, units: &[Unit], verbose: bool) -> Result<(), String> {
    let step = |words: Vec<String>| run_step(toolchain, words, verbose);
    let (name, stem) = (it.name.as_str(), it.stem.as_str());
    // The compiler trusts the cache beside a step's output, so each step starts without one.
    for kind in ["contracts", "theorem", "typing"] {
        let _ = fs::remove_dir_all(format!("{stem}.{kind}.cache"));
    }
    let (specs, proofs) = antt_words(&it.dir)?;
    let library = toolchain.library.join(",");

    let mut contracts = words(&["contracts", "--crate-name", name, "--library-crates", &library]);
    contracts.extend(words(&["--output", &format!("{stem}.contracts"), "--threads", &shared.threads]));
    contracts.extend(shared.logic.iter().cloned());
    contracts.extend(shared.interfaces.iter().cloned());
    contracts.extend(of_deps(it, units, "--interface", "rti"));
    contracts.extend(shared.contracts.iter().cloned());
    contracts.extend(of_deps(it, units, "--contracts", "contracts"));
    contracts.extend(specs);
    contracts.extend(words(&["--untracked", &it.root]));
    step(contracts)?;

    let mut theorem =
        words(&["theorem", "--crate-name", name, "--output", &format!("{stem}.theorem"), "--threads", &shared.threads]);
    theorem.extend(shared.logic.iter().cloned());
    theorem.extend(shared.interfaces.iter().cloned());
    theorem.extend(of_deps(it, units, "--interface", "rti"));
    theorem.extend(shared.contracts.iter().cloned());
    theorem.extend(of_deps(it, units, "--contracts", "contracts"));
    theorem.extend(words(&["--contracts", &format!("{stem}.contracts")]));
    theorem.extend(proofs);
    theorem.extend(words(&["--untracked", &it.root]));
    step(theorem)?;

    let mut typing = words(&["typing", "--crate-name", name, "--output", &format!("{stem}.typing"), "--threads", "2"]);
    typing.extend(shared.logic.iter().cloned());
    typing.extend(shared.contracts.iter().cloned());
    for below in &it.below {
        typing.extend(words(&["--contracts", &format!("{}.contracts", unit(units, below).stem)]));
    }
    typing.push(format!("{stem}.theorem"));
    step(typing)
}

/// Writes a crate's interface for the crates above it, and its machine code.
fn compile(toolchain: &Toolchain, shared: &Shared, it: &Unit, units: &[Unit], verbose: bool) -> Result<(), String> {
    let step = |words: Vec<String>| run_step(toolchain, words, verbose);
    let (name, stem) = (it.name.as_str(), it.stem.as_str());
    let mut read: Vec<String> = shared.interfaces.clone();
    read.extend(of_deps(it, units, "--interface", "rti"));
    read.extend(shared.codegen_interfaces.iter().cloned());
    read.extend(of_deps(it, units, "--codegen-interface", "rtc"));

    let mut interface =
        words(&["interface", "--crate-name", name, "--threads", "1", "--output", &format!("{stem}.rti")]);
    interface.extend(read.iter().cloned());
    interface.extend(words(&["--codegen-output", &format!("{stem}.rtc"), &it.root]));
    step(interface)?;

    let mut bodies = words(&["bodies", "--crate-name", name, "--threads", "1", "--output", &format!("{stem}.rtb")]);
    bodies.extend(read);
    bodies.extend(words(&["--export-output", &format!("{stem}.rtg"), &it.root]));
    step(bodies)?;

    let mut object = words(&[
        "object",
        "--crate-name",
        name,
        "--threads",
        "1",
        "--output",
        &format!("{stem}.rts"),
        &format!("{stem}.rtb"),
    ]);
    object.extend(toolchain.library.iter().map(|library| toolchain.library_file(library, "rtg")));
    object.extend(it.below.iter().map(|below| format!("{}.rtg", unit(units, below).stem)));
    step(object)?;
    if !shared.release {
        return Ok(());
    }

    // Upstream's rules give the O3 step the bodies of every crate below, the standard library's too.
    let mut optimized = words(&["object", "--crate-name", name, "--threads", &shared.threads]);
    optimized.extend(words(&["--output", &format!("{stem}.o3.rts"), &format!("{stem}.rtb")]));
    optimized.extend(toolchain.library.iter().map(|library| toolchain.library_file(library, "rtb")));
    optimized.extend(it.below.iter().map(|below| format!("{}.rtb", unit(units, below).stem)));
    optimized.push("-O3".to_owned());
    step(optimized)
}

fn run_step(toolchain: &Toolchain, words: Vec<String>, verbose: bool) -> Result<(), String> {
    run(Command::new(&toolchain.rattle).args(words).current_dir(&toolchain.root), verbose)
}

/// A number that changes when the compiler, a file of the crate, a crate below it or the kind of build does.
fn stamp_of(toolchain: &Toolchain, it: &Unit, below: &[(String, u64)], mode: &str) -> Result<u64, String> {
    let mut hash = Fnv::default();
    let compiler = toolchain.rattle.metadata().map_err(|error| format!("{}: {error}", toolchain.rattle.display()))?;
    hash.add(
        format!("{} {} {:?} {mode}", toolchain.rattle.display(), compiler.len(), compiler.modified().ok()).as_bytes(),
    );
    for dep in &it.deps {
        let (_, stamp) = below.iter().find(|(name, _)| name == dep).ok_or(format!("`{dep}` has no stamp"))?;
        hash.add(format!("{dep} {stamp}").as_bytes());
    }
    for folder in ["src", "specs", "lemmas", "proofs"] {
        for file in files_with(&it.dir.join(folder), &["rt", "rs", "antt"])? {
            hash.add(text(&file)?.as_bytes());
            hash.add(&fs::read(&file).map_err(|error| format!("can't read {}: {error}", file.display()))?);
        }
    }
    Ok(hash.0)
}

/// FNV-1a, which gives the same number in every build of this tool.
struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
}

impl Fnv {
    fn add(&mut self, bytes: &[u8]) {
        for byte in bytes.iter().chain(&[0xff]) {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

/// A crate's AnTT files, as upstream's rules name them: those that its contracts read, and its proofs.
///
/// The contracts read specs/, lemmas/ as `Lemmas/`, and the proofs that give its impls' members.
fn antt_words(crate_dir: &Path) -> Result<(Vec<String>, Vec<String>), String> {
    let proofs_dir = crate_dir.join("proofs");
    let mut specs = Vec::new();
    add_files(&mut specs, "--antt", &crate_dir.join("specs"), "")?;
    add_files(&mut specs, "--antt", &crate_dir.join("lemmas"), "Lemmas/")?;
    let impls = proofs_dir.join("Impls.antt");
    if impls.is_file() {
        specs.push("--antt".to_owned());
        specs.push(format!("../proofs/Impls.antt={}", text(&impls)?));
    }
    add_files(&mut specs, "--antt", &proofs_dir.join("Impls"), "../proofs/Impls/")?;
    let mut proofs = Vec::new();
    add_files(&mut proofs, "--antt", &proofs_dir, "")?;
    Ok((specs, proofs))
}

fn add_files(extra: &mut Vec<String>, option: &str, folder: &Path, prefix: &str) -> Result<(), String> {
    for file in antt_files(folder)? {
        let below = file.strip_prefix(folder).map_err(|error| error.to_string())?;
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
            } else if path.extension().and_then(|it| it.to_str()).is_some_and(|it| extensions.contains(&it)) {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

/// Each value that follows `option` in a list of words, with the option before it.
fn pairs(all: &[String], option: &str) -> Vec<String> {
    all.windows(2).filter(|pair| pair[0] == option).flat_map(|pair| pair.to_vec()).collect()
}

fn run(command: &mut Command, verbose: bool) -> Result<(), String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let step = command.get_args().next().map(|it| it.to_string_lossy().into_owned()).unwrap_or_default();
    if verbose {
        let line: Vec<_> = command.get_args().map(|it| it.to_string_lossy()).collect();
        eprintln!("+ {program} {}", line.join(" "));
    }
    let status = command.status().map_err(|error| format!("can't run {program}: {error}"))?;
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
    path.canonicalize().map_err(|error| format!("{}: {error}", path.display()))
}

fn text(path: &Path) -> Result<String, String> {
    path.to_str().map(str::to_owned).ok_or(format!("{} is not UTF-8", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stamp_hash_tells_its_parts_apart() {
        let hash = |parts: &[&str]| {
            let mut hash = Fnv::default();
            parts.iter().for_each(|part| hash.add(part.as_bytes()));
            hash.0
        };
        assert_eq!(hash(&["ab", "c"]), hash(&["ab", "c"]));
        assert_ne!(hash(&["ab", "c"]), hash(&["a", "bc"]));
    }

    #[test]
    fn picks_out_the_values_of_an_option() {
        let all = words(&["theorem", "--contracts", "a", "--interface", "b", "--contracts", "c", "root"]);
        assert_eq!(pairs(&all, "--contracts"), ["--contracts", "a", "--contracts", "c"]);
    }

    #[test]
    fn lists_antt_files_sorted_and_with_their_names() {
        let folder = std::env::temp_dir().join(format!("cargo-rattle-proofs-{}", std::process::id()));
        fs::create_dir_all(folder.join("proofs/Deep")).unwrap();
        fs::create_dir_all(folder.join("lemmas")).unwrap();
        for file in ["proofs/Lib.antt", "proofs/Deep/More.antt", "proofs/notes.txt", "lemmas/Sums.antt"] {
            fs::write(folder.join(file), "").unwrap();
        }
        let dir = folder.to_str().unwrap();
        let (specs, proofs) = antt_words(&folder).unwrap();
        assert_eq!(specs, ["--antt".to_owned(), format!("Lemmas/Sums.antt={dir}/lemmas/Sums.antt")]);
        assert_eq!(
            proofs,
            [
                "--antt".to_owned(),
                format!("Deep/More.antt={dir}/proofs/Deep/More.antt"),
                "--antt".to_owned(),
                format!("Lib.antt={dir}/proofs/Lib.antt"),
            ]
        );
        fs::remove_dir_all(&folder).unwrap();
    }
}
