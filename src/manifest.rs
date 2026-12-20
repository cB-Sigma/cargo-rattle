//! A crate's `Rattle.toml`, which names the Rattle crates below it.
//!
//! ```toml
//! name = "zlib_ffi"   # optional; the folder's name otherwise
//! deps = ["zip"]      # the crates that this one uses, apart from the standard library
//!
//! [crates.zip]        # each crate below, even indirectly
//! path = "${RATTLE_SRC}/rattle/examples/zlib/zip"
//! deps = ["format"]
//!
//! [crates.format]
//! path = "${RATTLE_SRC}/rattle/examples/zlib/format"
//! ```
//!
//! A path is relative to the manifest's folder, and `${NAME}` stands for an environment variable.
//! A crate with no manifest has no crates below it but the standard library.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq)]
pub struct Crate {
    pub name: String,
    pub dir: PathBuf,
    /// The crates that it uses directly, apart from the standard library.
    pub deps: Vec<String>,
}

/// The root crate and every crate below it, with each crate after those that it uses. The root is last.
pub fn graph(crate_dir: &Path, name: Option<&str>) -> Result<Vec<Crate>, String> {
    let file = crate_dir.join("Rattle.toml");
    let text = match fs::read_to_string(&file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(format!("can't read {}: {error}", file.display())),
    };
    let variable = |name: &str| std::env::var(name).ok();
    parse(&text, crate_dir, name, &variable).map_err(|error| format!("{}: {error}", file.display()))
}

fn parse(
    text: &str,
    crate_dir: &Path,
    name: Option<&str>,
    variable: &dyn Fn(&str) -> Option<String>,
) -> Result<Vec<Crate>, String> {
    let table: toml::Table = text.parse().map_err(|error: toml::de::Error| error.message().to_owned())?;
    for key in table.keys() {
        if !["name", "deps", "crates"].contains(&key.as_str()) {
            return Err(format!("unknown key `{key}`"));
        }
    }
    let root_name = match (name, table.get("name")) {
        (Some(name), _) => name.to_owned(),
        (None, Some(value)) => value.as_str().ok_or("`name` is not a string")?.to_owned(),
        (None, None) => {
            let folder = crate_dir
                .file_name()
                .and_then(|it| it.to_str())
                .ok_or("the crate's folder has no name; pass --name")?;
            folder.replace('-', "_")
        }
    };
    check_name(&root_name)?;

    let mut crates = BTreeMap::new();
    if let Some(below) = table.get("crates") {
        for (name, value) in below.as_table().ok_or("`crates` is not a table")? {
            check_name(name)?;
            let entry = value.as_table().ok_or(format!("`crates.{name}` is not a table"))?;
            for key in entry.keys() {
                if !["path", "deps"].contains(&key.as_str()) {
                    return Err(format!("unknown key `{key}` in `crates.{name}`"));
                }
            }
            let path = entry.get("path").and_then(|it| it.as_str()).ok_or(format!("`crates.{name}` needs a `path`"))?;
            let dir = crate_dir.join(expand(path, variable)?);
            crates.insert(
                name.clone(),
                Crate { name: name.clone(), dir, deps: names(entry.get("deps"), &format!("crates.{name}.deps"))? },
            );
        }
    }
    if crates.contains_key(&root_name) {
        return Err(format!("`crates.{root_name}` has the name of the crate itself"));
    }
    let root = Crate { name: root_name.clone(), dir: crate_dir.to_path_buf(), deps: names(table.get("deps"), "deps")? };
    crates.insert(root_name.clone(), root);

    let mut ordered = Vec::new();
    visit(&root_name, &mut crates, &mut Vec::new(), &mut ordered)?;
    if let Some(unused) = crates.keys().next() {
        return Err(format!("nothing uses `crates.{unused}`"));
    }
    Ok(ordered)
}

/// Moves a crate into `ordered` after the crates that it uses.
fn visit(
    name: &str,
    crates: &mut BTreeMap<String, Crate>,
    above: &mut Vec<String>,
    ordered: &mut Vec<Crate>,
) -> Result<(), String> {
    if ordered.iter().any(|it| it.name == name) {
        return Ok(());
    }
    if above.iter().any(|it| it == name) {
        return Err(format!("`{name}` depends on itself, through {}", above.join(", ")));
    }
    let deps = match crates.get(name) {
        Some(it) => it.deps.clone(),
        None => {
            return Err(format!(
                "no `crates.{name}`, which `{}` uses",
                above.last().map_or("the crate", |it| it.as_str())
            ))
        }
    };
    above.push(name.to_owned());
    for dep in &deps {
        visit(dep, crates, above, ordered)?;
    }
    above.pop();
    ordered.extend(crates.remove(name));
    Ok(())
}

fn names(value: Option<&toml::Value>, key: &str) -> Result<Vec<String>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let all = value.as_array().ok_or(format!("`{key}` is not a list"))?;
    all.iter()
        .map(|it| it.as_str().map(str::to_owned).ok_or(format!("`{key}` has an entry that is not a string")))
        .collect()
}

pub fn check_name(name: &str) -> Result<(), String> {
    let valid = !name.is_empty()
        && !name.starts_with(|first: char| first.is_ascii_digit())
        && name.chars().all(|it| it.is_ascii_alphanumeric() || it == '_');
    if valid {
        Ok(())
    } else {
        Err(format!("`{name}` is not a crate name"))
    }
}

/// Replaces each `${NAME}` with that variable's value.
fn expand(path: &str, variable: &dyn Fn(&str) -> Option<String>) -> Result<PathBuf, String> {
    let mut out = String::new();
    let mut rest = path;
    while let Some(start) = rest.find("${") {
        let end = rest[start..].find('}').ok_or(format!("`{path}` has a `${{` that doesn't end"))? + start;
        let name = &rest[start + 2..end];
        out.push_str(&rest[..start]);
        out.push_str(&variable(name).ok_or(format!("the path `{path}` needs the environment variable {name}"))?);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Ok(PathBuf::from(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &str) -> Option<String> {
        None
    }

    fn order(text: &str) -> Result<Vec<String>, String> {
        Ok(parse(text, Path::new("/x/my-ffi"), None, &none)?.into_iter().map(|it| it.name).collect())
    }

    #[test]
    fn a_crate_with_no_manifest_stands_alone() {
        let all = parse("", Path::new("/x/my-parser"), None, &none).unwrap();
        assert_eq!(all, [Crate { name: "my_parser".to_owned(), dir: PathBuf::from("/x/my-parser"), deps: vec![] }]);
        assert_eq!(parse("", Path::new("/x/y"), Some("adder"), &none).unwrap()[0].name, "adder");
        assert!(parse("", Path::new("/x/9lives"), None, &none).is_err());
    }

    #[test]
    fn orders_each_crate_after_those_it_uses() {
        let text = r#"
            deps = ["zip"]
            [crates.zip]
            path = "z/zip"
            deps = ["codec", "format"]
            [crates.codec]
            path = "z/codec"
            deps = ["format"]
            [crates.format]
            path = "z/format"
        "#;
        assert_eq!(order(text).unwrap(), ["format", "codec", "zip", "my_ffi"]);
        let all = parse(text, Path::new("/x/my-ffi"), None, &none).unwrap();
        assert_eq!(all[0].dir, PathBuf::from("/x/my-ffi/z/format"));
        assert_eq!(all[2].deps, ["codec", "format"]);
    }

    #[test]
    fn refuses_a_graph_that_does_not_hold_together() {
        let missing = "deps = [\"zip\"]\n";
        assert_eq!(order(missing).unwrap_err(), "no `crates.zip`, which `my_ffi` uses");
        let cycle =
            "deps = [\"a\"]\n[crates.a]\npath = \"a\"\ndeps = [\"b\"]\n[crates.b]\npath = \"b\"\ndeps = [\"a\"]\n";
        assert!(order(cycle).unwrap_err().contains("depends on itself"));
        let unused = "[crates.a]\npath = \"a\"\n";
        assert_eq!(order(unused).unwrap_err(), "nothing uses `crates.a`");
        assert!(order("depz = []\n").unwrap_err().contains("unknown key"));
        assert!(order("deps = [\"a\"]\n[crates.a]\n").unwrap_err().contains("needs a `path`"));
    }

    #[test]
    fn a_path_can_name_an_environment_variable() {
        let source = |name: &str| (name == "RATTLE_SRC").then(|| "/src/rattle".to_owned());
        assert_eq!(expand("${RATTLE_SRC}/examples/zlib", &source).unwrap(), PathBuf::from("/src/rattle/examples/zlib"));
        assert!(expand("${OTHER}/x", &source).unwrap_err().contains("needs the environment variable OTHER"));
        assert!(expand("${OTHER", &source).is_err());
    }
}
