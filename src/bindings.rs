//! Writing Rust bindings for the functions that a Rattle crate exports to C.
//!
//! This reads the crate's source as text. It finds each `pub extern "C" fn` that has
//! `#[unsafe(no_mangle)]` or `#[unsafe(export_name = "..")]`, and writes a Rust function for it.
//!
//! - An export with no `requires` clause, which takes numbers, `bool`s and slices of them and returns a
//!   number, a `bool` or nothing, gets a safe wrapper. A slice crosses as C's two: its address and its length.
//! - An export with a `requires` clause, or one that takes or returns a raw pointer, gets an `unsafe`
//!   wrapper, since nothing checks that a Rust caller meets the clause. The clause is in its docs.
//! - Any other export is left out, and reported.

use std::fmt::Write;

const SCALARS: &[&str] = &[
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32",
    "f64", "bool",
];

#[derive(Debug, PartialEq)]
pub struct Export {
    /// The name that the linker sees, which is also the wrapper's name.
    pub symbol: String,
    pub docs: Vec<String>,
    pub params: Vec<(String, String)>,
    pub result: Option<String>,
    pub requires: Vec<String>,
    pub ensures: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub struct Skipped {
    pub name: String,
    pub reason: String,
}

#[derive(Debug, Default, PartialEq)]
pub struct Found {
    pub exports: Vec<Export>,
    pub skipped: Vec<Skipped>,
}

/// The exports in one source file.
pub fn scan(source: &str) -> Found {
    let mut found = Found::default();
    let marker = "extern \"C\" fn ";
    let mut from = 0;
    while let Some(at) = source[from..].find(marker).map(|it| it + from) {
        from = at + marker.len();
        let (docs, attributes) = lines_above(source, at);
        let Some(symbol_of) = exported_as(&attributes) else {
            continue;
        };
        let rest = &source[from..];
        let name: String = rest
            .chars()
            .take_while(|it| it.is_alphanumeric() || *it == '_')
            .collect();
        let symbol = symbol_of.unwrap_or_else(|| name.clone());
        match signature(&rest[name.len()..]) {
            Ok((params, result, requires, ensures)) => found.exports.push(Export {
                symbol,
                docs,
                params,
                result,
                requires,
                ensures,
            }),
            Err(reason) => found.skipped.push(Skipped {
                name: symbol,
                reason,
            }),
        }
    }
    found
}

/// The doc comments and the attributes on the lines just above an item, each in source order.
fn lines_above(source: &str, at: usize) -> (Vec<String>, Vec<String>) {
    let line_start = source[..at].rfind('\n').map_or(0, |it| it + 1);
    let (mut docs, mut attributes) = (Vec::new(), Vec::new());
    for line in source[..line_start].lines().rev() {
        let line = line.trim();
        if let Some(doc) = line.strip_prefix("///") {
            docs.push(doc.strip_prefix(' ').unwrap_or(doc).to_owned());
        } else if line.starts_with("#[") {
            attributes.push(line.to_owned());
        } else {
            break;
        }
    }
    docs.reverse();
    attributes.reverse();
    (docs, attributes)
}

/// `None` if no attribute exports the item. `Some(None)` if it keeps its own name.
fn exported_as(attributes: &[String]) -> Option<Option<String>> {
    for attribute in attributes {
        let inner: String = attribute.chars().filter(|it| !it.is_whitespace()).collect();
        if inner == "#[unsafe(no_mangle)]" {
            return Some(None);
        }
        if let Some(name) = inner
            .strip_prefix("#[unsafe(export_name=\"")
            .and_then(|it| it.strip_suffix("\")]"))
        {
            return Some(Some(name.to_owned()));
        }
    }
    None
}

type Signature = (
    Vec<(String, String)>,
    Option<String>,
    Vec<String>,
    Vec<String>,
);

/// Reads from just after a function's name to the start of its body.
fn signature(rest: &str) -> Result<Signature, String> {
    let rest = rest.trim_start();
    if !rest.starts_with('(') {
        return Err("it is generic".to_owned());
    }
    let close = matching(rest, '(', ')').ok_or("its parameter list doesn't end")?;
    let mut params = Vec::new();
    for param in split_top_level(&rest[1..close]) {
        let (name, kind) = param
            .split_once(':')
            .ok_or(format!("the parameter `{param}` has no type"))?;
        let name = name.trim().trim_start_matches("mut ").trim();
        if name.is_empty() || !name.chars().all(|it| it.is_alphanumeric() || it == '_') {
            return Err(format!("the parameter `{}` is a pattern", param.trim()));
        }
        params.push((name.to_owned(), supported_param(kind)?));
    }

    let mut rest = rest[close + 1..].trim_start();
    let mut result = None;
    if let Some(after) = rest.strip_prefix("->") {
        let end = after
            .find(['{', '\n'])
            .ok_or("its result type doesn't end")?;
        let kind = after[..end]
            .trim()
            .trim_end_matches("requires")
            .trim_end_matches("ensures")
            .trim();
        if kind != "()" {
            result = Some(supported(kind)?);
        }
        rest = after[end..].trim_start();
        // A clause can follow the type on the same line.
        if after[..end].trim_end().ends_with("requires")
            || after[..end].trim_end().ends_with("ensures")
        {
            return Err("a clause is on the line of its result type".to_owned());
        }
    }

    let (mut requires, mut ensures) = (Vec::new(), Vec::new());
    loop {
        let word: String = rest
            .chars()
            .take_while(|it| it.is_alphanumeric() || *it == '_' || *it == '*')
            .collect();
        let clauses = match word.as_str() {
            "requires" => &mut requires,
            "ensures" => &mut ensures,
            "" => break,
            other => return Err(format!("it has a `{other}` clause")),
        };
        let after = rest[word.len()..].trim_start();
        let close = after
            .starts_with('{')
            .then(|| matching(after, '{', '}'))
            .flatten()
            .ok_or("a clause doesn't end")?;
        clauses.push(
            after[1..close]
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
        );
        rest = after[close + 1..].trim_start();
    }
    Ok((params, result, requires, ensures))
}

/// A type that a wrapper can pass as it is: a number, a `bool`, or a raw pointer to one.
fn supported(kind: &str) -> Result<String, String> {
    let kind = kind.split_whitespace().collect::<Vec<_>>().join(" ");
    let pointee = kind
        .strip_prefix("*const ")
        .or_else(|| kind.strip_prefix("*mut "))
        .unwrap_or(&kind);
    if SCALARS.contains(&pointee) {
        Ok(kind)
    } else {
        Err(format!("the type `{kind}` isn't supported yet"))
    }
}

/// A parameter can also be a slice of numbers or `bool`s.
fn supported_param(kind: &str) -> Result<String, String> {
    let spaced = kind.split_whitespace().collect::<Vec<_>>().join(" ");
    match slice_of(&spaced) {
        Some((_, element)) if SCALARS.contains(&element) => Ok(spaced),
        _ => supported(kind),
    }
}

/// Whether a slice is `&mut`, and its element's type, for a type written `&[T]` or `&mut [T]`.
fn slice_of(kind: &str) -> Option<(bool, &str)> {
    let (mutable, rest) = match kind.strip_prefix("&mut ") {
        Some(rest) => (true, rest),
        None => (false, kind.strip_prefix('&')?),
    };
    let element = rest.trim().strip_prefix('[')?.strip_suffix(']')?;
    Some((mutable, element.trim()))
}

/// The index of the bracket that closes the one at the start of `text`.
fn matching(text: &str, open: char, close: char) -> Option<usize> {
    let mut depth = 0;
    for (index, it) in text.char_indices() {
        if it == open {
            depth += 1;
        } else if it == close {
            depth -= 1;
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}

fn split_top_level(list: &str) -> Vec<&str> {
    let (mut parts, mut depth, mut start) = (Vec::new(), 0, 0);
    for (index, it) in list.char_indices() {
        match it {
            '(' | '[' | '<' => depth += 1,
            ')' | ']' | '>' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&list[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&list[start..]);
    parts
        .into_iter()
        .filter(|it| !it.trim().is_empty())
        .collect()
}

/// The Rust source of the bindings, for `include!`.
pub fn render(crate_name: &str, proved: bool, exports: &[Export]) -> String {
    let mut out = String::new();
    let state = if proved {
        "Its proofs were checked"
    } else {
        "Its proofs were NOT checked"
    };
    writeln!(
        out,
        "// Written by cargo-rattle for the Rattle crate `{crate_name}`. {state} in this build."
    )
    .unwrap();
    writeln!(
        out,
        "// No theorem covers the Rust code that calls these functions.\n"
    )
    .unwrap();
    writeln!(out, "mod {crate_name}_raw {{").unwrap();
    writeln!(out, "    unsafe extern \"C\" {{").unwrap();
    for export in exports {
        writeln!(
            out,
            "        pub fn {}({}){};",
            export.symbol,
            raw_params(export),
            result(export)
        )
        .unwrap();
    }
    writeln!(out, "    }}\n}}").unwrap();

    for export in exports {
        writeln!(out).unwrap();
        for doc in &export.docs {
            writeln!(out, "///{}{doc}", if doc.is_empty() { "" } else { " " }).unwrap();
        }
        let has_pointer = export
            .params
            .iter()
            .map(|(_, kind)| kind)
            .chain(&export.result)
            .any(|kind| kind.starts_with('*'));
        let is_unsafe = has_pointer || !export.requires.is_empty();
        if !export.docs.is_empty() && (is_unsafe || !export.ensures.is_empty()) {
            writeln!(out, "///").unwrap();
        }
        if is_unsafe {
            writeln!(out, "/// # Safety\n///").unwrap();
            if export.requires.is_empty() {
                writeln!(
                    out,
                    "/// Each pointer has to be valid for what the Rattle function does with it."
                )
                .unwrap();
            } else {
                writeln!(out, "/// The caller has to meet the Rattle contract's `requires`, which nothing checks here:").unwrap();
                clauses(&mut out, &export.requires);
            }
            if !export.ensures.is_empty() {
                writeln!(out, "///").unwrap();
            }
        }
        if !export.ensures.is_empty() {
            writeln!(
                out,
                "/// The Rattle contract's `ensures`{}:",
                if proved {
                    ", which Rattle proved"
                } else {
                    ", NOT proved in this build"
                }
            )
            .unwrap();
            clauses(&mut out, &export.ensures);
        }
        let keyword = if is_unsafe { "unsafe " } else { "" };
        writeln!(
            out,
            "pub {keyword}fn {}({}){} {{",
            export.symbol,
            params(export),
            result(export)
        )
        .unwrap();
        writeln!(
            out,
            "    unsafe {{ {crate_name}_raw::{}({}) }}\n}}",
            export.symbol,
            arguments(export)
        )
        .unwrap();
    }
    out
}

fn clauses(out: &mut String, all: &[String]) {
    writeln!(out, "///\n/// ```text").unwrap();
    for clause in all {
        writeln!(out, "/// {clause}").unwrap();
    }
    writeln!(out, "/// ```").unwrap();
}

fn params(export: &Export) -> String {
    export
        .params
        .iter()
        .map(|(name, kind)| format!("{name}: {kind}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The parameters as C has them, where a slice is two.
fn raw_params(export: &Export) -> String {
    let each = export
        .params
        .iter()
        .map(|(name, kind)| match slice_of(kind) {
            Some((true, element)) => format!("{name}_ptr: *mut {element}, {name}_len: usize"),
            Some((false, element)) => format!("{name}_ptr: *const {element}, {name}_len: usize"),
            None => format!("{name}: {kind}"),
        });
    each.collect::<Vec<_>>().join(", ")
}

fn arguments(export: &Export) -> String {
    let each = export
        .params
        .iter()
        .map(|(name, kind)| match slice_of(kind) {
            Some((true, _)) => format!("{name}.as_mut_ptr(), {name}.len()"),
            Some((false, _)) => format!("{name}.as_ptr(), {name}.len()"),
            None => name.clone(),
        });
    each.collect::<Vec<_>>().join(", ")
}

fn result(export: &Export) -> String {
    export
        .result
        .as_ref()
        .map(|kind| format!(" -> {kind}"))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = r#"
pub fn add(a: u32, b: u32) -> u32
    requires { a + b < 2 ^ 32 }
{ a + b }

/// Adds, and saturates.
#[unsafe(no_mangle)]
pub extern "C" fn adder_add(a: u32, mut b: u32) -> u32 {
    if a > u32::MAX - b { u32::MAX } else { add(a, b) }
}

/// Adds two numbers whose sum fits.
#[unsafe(export_name = "adder_add_exact")]
pub extern "C" fn exact(a: u32, b: u32) -> u32
    requires { a + b < 2 ^ 32 }
    ensures {
        result ≡ a + b
    }
{
    add(a, b)
}

#[unsafe(no_mangle)]
pub extern "C" fn fill(to: *mut u8, count: usize) { }

#[unsafe(no_mangle)]
pub extern "C" fn checksum(bytes: &[u8], out: &mut [u32]) -> u64 { 0 }

// Not exported, so not bound.
pub extern "C" fn callback(a: u32) -> u32 { a }

#[unsafe(no_mangle)]
pub extern "C" fn area(size: Size) -> f64 { 0.0 }

unsafe extern "C" {
    safe fn imported(index: usize) -> usize;
}
"#;

    fn pair(name: &str, kind: &str) -> (String, String) {
        (name.to_owned(), kind.to_owned())
    }

    #[test]
    fn finds_exports_with_their_clauses() {
        let found = scan(SOURCE);
        let symbols: Vec<_> = found.exports.iter().map(|it| it.symbol.as_str()).collect();
        assert_eq!(
            symbols,
            ["adder_add", "adder_add_exact", "fill", "checksum"]
        );

        let plain = &found.exports[0];
        assert_eq!(plain.docs, ["Adds, and saturates."]);
        assert_eq!(plain.params, [pair("a", "u32"), pair("b", "u32")]);
        assert_eq!(plain.result.as_deref(), Some("u32"));
        assert!(plain.requires.is_empty() && plain.ensures.is_empty());

        let exact = &found.exports[1];
        assert_eq!(exact.requires, ["a + b < 2 ^ 32"]);
        assert_eq!(exact.ensures, ["result ≡ a + b"]);

        assert_eq!(
            found.exports[2].params,
            [pair("to", "*mut u8"), pair("count", "usize")]
        );
        assert_eq!(found.exports[2].result, None);

        assert_eq!(
            found.skipped,
            [Skipped {
                name: "area".to_owned(),
                reason: "the type `Size` isn't supported yet".to_owned()
            }]
        );
    }

    #[test]
    fn a_wrapper_is_unsafe_exactly_when_the_caller_owes_something() {
        let text = render("adder", true, &scan(SOURCE).exports);
        assert!(text.contains("pub fn adder_add(a: u32, b: u32) -> u32 {"));
        assert!(text.contains("pub unsafe fn adder_add_exact(a: u32, b: u32) -> u32 {"));
        assert!(text.contains("pub unsafe fn fill(to: *mut u8, count: usize) {"));
        assert!(text.contains("/// a + b < 2 ^ 32"));
        assert!(text.contains("pub fn checksum(bytes_ptr: *const u8, bytes_len: usize, out_ptr: *mut u32, out_len: usize) -> u64;"));
        assert!(text.contains("pub fn checksum(bytes: &[u8], out: &mut [u32]) -> u64 {"));
        assert!(text.contains(
            "adder_raw::checksum(bytes.as_ptr(), bytes.len(), out.as_mut_ptr(), out.len())"
        ));
        assert!(text.contains("which Rattle proved"));
        assert!(render("adder", false, &scan(SOURCE).exports).contains("NOT proved in this build"));
    }

    #[test]
    fn a_slice_is_only_a_parameter() {
        let result = "#[unsafe(no_mangle)]\npub extern \"C\" fn tail(a: &[u8]) -> &[u8] { a }\n";
        assert_eq!(
            scan(result).skipped[0].reason,
            "the type `&[u8]` isn't supported yet"
        );
        let text = "#[unsafe(no_mangle)]\npub extern \"C\" fn length(a: &[Text]) -> usize { 0 }\n";
        assert_eq!(
            scan(text).skipped[0].reason,
            "the type `&[Text]` isn't supported yet"
        );
    }

    #[test]
    fn leaves_out_what_it_cannot_read() {
        let generic =
            "#[unsafe(no_mangle)]\npub extern \"C\" fn pick<'a>(a: &'a u32) -> u32 { 0 }\n";
        assert_eq!(scan(generic).skipped[0].reason, "it is generic");
        let pattern = "#[unsafe(no_mangle)]\npub extern \"C\" fn sum((a, b): Pair) -> u32 { 0 }\n";
        assert!(
            scan(pattern).skipped[0].reason.contains("has no type")
                || scan(pattern).skipped[0].reason.contains("pattern")
        );
    }
}
