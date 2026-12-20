//! Writing Rust bindings for the functions that a Rattle crate exports to C.
//!
//! This reads the crate's source as text. It finds each `pub extern "C" fn` that has
//! `#[unsafe(no_mangle)]` or `#[unsafe(export_name = "..")]`, and writes a Rust function for it.
//!
//! - An export with no `requires` clause and no raw pointer gets a safe wrapper. It can take numbers,
//!   `bool`s, `char`s, `#[repr(C)]` structs of those, references to any of them, and slices of numbers.
//!   A slice crosses as C's two: its address and its length.
//! - An export with a `requires` clause, or one that takes or returns a raw pointer, gets an `unsafe`
//!   wrapper, since nothing checks that a Rust caller meets the clause. The clause is in its docs.
//! - Where every `requires` clause is simple arithmetic over the parameters, there is also a safe
//!   `NAME_checked`, which tests the clauses first and returns `None` if one fails.
//! - Any other export is left out, and reported.

use crate::requires;
use std::fmt::Write;

const SCALARS: &[&str] = &[
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32", "f64", "bool",
    "char",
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

/// A `#[repr(C)]` struct with named fields, as the source has it.
#[derive(Debug, PartialEq)]
pub struct Struct {
    pub name: String,
    pub docs: Vec<String>,
    pub fields: Vec<(String, String)>,
    /// Why foreign code can't be given it, if it can't.
    pub problem: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct Skipped {
    pub name: String,
    pub reason: String,
}

/// What the source has, before its types are checked.
#[derive(Debug, Default, PartialEq)]
pub struct Found {
    pub exports: Vec<Export>,
    pub structs: Vec<Struct>,
    pub skipped: Vec<Skipped>,
}

/// The exports that get a wrapper, and the structs that those can name.
#[derive(Debug, Default, PartialEq)]
pub struct Bound {
    pub exports: Vec<Export>,
    pub structs: Vec<Struct>,
    pub skipped: Vec<Skipped>,
}

/// The exports and the `#[repr(C)]` structs in one source file.
pub fn scan(source: &str) -> Found {
    let mut found = Found::default();
    let marker = "extern \"C\" fn ";
    let mut from = 0;
    while let Some(at) = source[from..].find(marker).map(|it| it + from) {
        from = at + marker.len();
        let (docs, attributes) = lines_above(source, at);
        let Some(symbol_of) = exported_as(&attributes) else { continue };
        let rest = &source[from..];
        let name = word(rest);
        let symbol = symbol_of.unwrap_or_else(|| name.to_owned());
        match signature(&rest[name.len()..]) {
            Ok((params, result, requires, ensures)) => {
                found.exports.push(Export { symbol, docs, params, result, requires, ensures })
            }
            Err(reason) => found.skipped.push(Skipped { name: symbol, reason }),
        }
    }

    let marker = "struct ";
    let mut from = 0;
    while let Some(at) = source[from..].find(marker).map(|it| it + from) {
        from = at + marker.len();
        let (docs, attributes) = lines_above(source, at);
        let is_c = attributes.iter().any(|it| it.split_whitespace().collect::<String>() == "#[repr(C)]");
        let line_start = source[..at].rfind('\n').map_or(0, |it| it + 1);
        let before = source[line_start..at].trim();
        if !is_c || !(before.is_empty() || before == "pub") {
            continue;
        }
        let rest = &source[from..];
        let name = word(rest).to_owned();
        let after = rest[name.len()..].trim_start();
        let body = after.starts_with('{').then(|| matching(after, '{', '}')).flatten();
        let (fields, mut problem) = match body.map(|close| fields(&after[1..close])) {
            Some(Ok(fields)) => (fields, None),
            Some(Err(reason)) => (Vec::new(), Some(reason)),
            None => (Vec::new(), Some("it is generic, or has no named fields".to_owned())),
        };
        if before != "pub" {
            problem = Some("it isn't `pub`".to_owned());
        }
        found.structs.push(Struct { name, docs, fields, problem });
    }
    found
}

/// The leading identifier of a text.
fn word(text: &str) -> &str {
    let end = text.find(|it: char| !(it.is_alphanumeric() || it == '_')).unwrap_or(text.len());
    &text[..end]
}

/// A struct's fields, which all have to be `pub`: a private field may have an invariant that Rust can break.
fn fields(body: &str) -> Result<Vec<(String, String)>, String> {
    let is_code = |line: &&str| !line.trim_start().starts_with("//") && !line.trim_start().starts_with("#[");
    let plain = body.lines().filter(is_code).collect::<Vec<_>>().join("\n");
    let mut all = Vec::new();
    for field in split_top_level(&plain) {
        let (name, kind) = field.split_once(':').ok_or(format!("the field `{}` has no type", field.trim()))?;
        let name = name.trim();
        let name = name.strip_prefix("pub ").ok_or(format!("the field `{name}` isn't `pub`"))?.trim();
        all.push((name.to_owned(), spaced(kind)));
    }
    Ok(all)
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
        let named = inner.strip_prefix("#[unsafe(export_name=\"").and_then(|it| it.strip_suffix("\")]"));
        if let Some(name) = named {
            return Some(Some(name.to_owned()));
        }
    }
    None
}

type Signature = (Vec<(String, String)>, Option<String>, Vec<String>, Vec<String>);

/// Reads from just after a function's name to the start of its body. Types are not checked here.
fn signature(rest: &str) -> Result<Signature, String> {
    let rest = rest.trim_start();
    if !rest.starts_with('(') {
        return Err("it is generic".to_owned());
    }
    let close = matching(rest, '(', ')').ok_or("its parameter list doesn't end")?;
    let mut params = Vec::new();
    for param in split_top_level(&rest[1..close]) {
        let (name, kind) = param.split_once(':').ok_or(format!("the parameter `{}` has no type", param.trim()))?;
        let name = name.trim().trim_start_matches("mut ").trim();
        if name.is_empty() || !name.chars().all(|it| it.is_alphanumeric() || it == '_') {
            return Err(format!("the parameter `{}` is a pattern", param.trim()));
        }
        params.push((name.to_owned(), spaced(kind)));
    }

    let mut rest = rest[close + 1..].trim_start();
    let mut result = None;
    if let Some(after) = rest.strip_prefix("->") {
        let end = after.find(['{', '\n']).ok_or("its result type doesn't end")?;
        let kind = after[..end].trim();
        if kind.ends_with("requires") || kind.ends_with("ensures") {
            return Err("a clause is on the line of its result type".to_owned());
        }
        if kind != "()" {
            result = Some(spaced(kind));
        }
        rest = after[end..].trim_start();
    }

    let (mut requires, mut ensures) = (Vec::new(), Vec::new());
    loop {
        let is_keyword = |it: &char| it.is_alphanumeric() || *it == '_' || *it == '*';
        let keyword: String = rest.chars().take_while(is_keyword).collect();
        let clauses = match keyword.as_str() {
            "requires" => &mut requires,
            "ensures" => &mut ensures,
            "" => break,
            other => return Err(format!("it has a `{other}` clause")),
        };
        // A clause can have a name, as in `ensures decodes { .. }`.
        let after = rest[keyword.len()..].trim_start();
        let after = after[word(after).len()..].trim_start();
        let close = after.starts_with('{').then(|| matching(after, '{', '}')).flatten();
        let close = close.ok_or("a clause doesn't end")?;
        clauses.push(spaced(&after[1..close]));
        rest = after[close + 1..].trim_start();
    }
    Ok((params, result, requires, ensures))
}

fn spaced(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Checks each export's types, now that every file's structs are known.
pub fn check(found: Found) -> Bound {
    // A struct can be given to foreign code once each of its fields can. One may name another.
    let mut good: Vec<&str> = Vec::new();
    loop {
        let more: Vec<&str> = found
            .structs
            .iter()
            .filter(|it| it.problem.is_none() && !good.contains(&it.name.as_str()))
            .filter(|it| it.fields.iter().all(|(_, kind)| is_value(kind, &good, true)))
            .map(|it| it.name.as_str())
            .collect();
        if more.is_empty() {
            break;
        }
        good.extend(more);
    }

    let mut skipped = found.skipped;
    for export in &found.exports {
        let params = export.params.iter().try_for_each(|(_, kind)| check_param(kind, &good, &found.structs));
        let result = export.result.iter().try_for_each(|kind| check_result(kind, &good, &found.structs));
        if let Err(reason) = params.and(result) {
            skipped.push(Skipped { name: export.symbol.clone(), reason });
        }
    }
    let good: Vec<String> = good.into_iter().map(str::to_owned).collect();
    let is_skipped = |it: &Export| skipped.iter().any(|skipped| skipped.name == it.symbol);
    Bound {
        exports: found.exports.into_iter().filter(|it| !is_skipped(it)).collect(),
        structs: found.structs.into_iter().filter(|it| good.contains(&it.name)).collect(),
        skipped,
    }
}

/// Whether a type can cross by value: a number, a `bool`, a `char`, a struct of those, or in a field an array.
fn is_value(kind: &str, structs: &[&str], in_field: bool) -> bool {
    if SCALARS.contains(&kind) || structs.contains(&kind) {
        return true;
    }
    let array = kind.strip_prefix('[').and_then(|it| it.strip_suffix(']')).and_then(|it| it.rsplit_once(';'));
    match array {
        Some((element, count)) if in_field => {
            count.trim().parse::<usize>().is_ok() && is_value(element.trim(), structs, true)
        }
        _ => false,
    }
}

fn unsupported(kind: &str, all: &[Struct]) -> String {
    let named = kind.trim_start_matches(['&', '*']).trim_start_matches("mut ").trim_start_matches("const ");
    match all.iter().find(|it| it.name == named) {
        Some(Struct { problem: Some(problem), .. }) => format!("the struct `{named}` can't be bound: {problem}"),
        Some(_) => format!("the struct `{named}` has a field that isn't supported yet"),
        None => format!("the type `{kind}` isn't supported yet"),
    }
}

/// Whether a slice is `&mut`, and its element's type, for a type written `&[T]` or `&mut [T]`.
fn slice_of(kind: &str) -> Option<(bool, &str)> {
    let (mutable, rest) = reference_to(kind)?;
    let element = rest.strip_prefix('[')?.strip_suffix(']')?;
    (!element.contains(';')).then_some((mutable, element.trim()))
}

/// Whether a reference is `&mut`, and what it is to.
fn reference_to(kind: &str) -> Option<(bool, &str)> {
    match kind.strip_prefix("&mut ") {
        Some(rest) => Some((true, rest.trim())),
        None => Some((false, kind.strip_prefix('&')?.trim())),
    }
}

fn pointer_to(kind: &str) -> Option<&str> {
    kind.strip_prefix("*const ").or_else(|| kind.strip_prefix("*mut ")).map(str::trim)
}

fn check_param(kind: &str, structs: &[&str], all: &[Struct]) -> Result<(), String> {
    let ok = match (slice_of(kind), reference_to(kind)) {
        (Some((_, element)), _) => SCALARS.contains(&element),
        (None, Some((_, to))) => is_value(to, structs, false),
        (None, None) => is_value(pointer_to(kind).unwrap_or(kind), structs, false),
    };
    if ok {
        Ok(())
    } else {
        Err(unsupported(kind, all))
    }
}

fn check_result(kind: &str, structs: &[&str], all: &[Struct]) -> Result<(), String> {
    if is_value(pointer_to(kind).unwrap_or(kind), structs, false) {
        Ok(())
    } else {
        Err(unsupported(kind, all))
    }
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
    parts.into_iter().filter(|it| !it.trim().is_empty()).collect()
}

/// The Rust source of the bindings, for `include!`.
pub fn render(crate_name: &str, proved: bool, bound: &Bound) -> String {
    let mut out = String::new();
    let state = if proved { "Its proofs were checked" } else { "Its proofs were NOT checked" };
    writeln!(out, "// Written by cargo-rattle for the Rattle crate `{crate_name}`. {state} in this build.").unwrap();
    writeln!(out, "// No theorem covers the Rust code that calls these functions.").unwrap();

    for it in &bound.structs {
        writeln!(out).unwrap();
        for doc in &it.docs {
            writeln!(out, "///{}{doc}", if doc.is_empty() { "" } else { " " }).unwrap();
        }
        writeln!(out, "#[repr(C)]\n#[derive(Clone, Copy, Debug, PartialEq)]\npub struct {} {{", it.name).unwrap();
        for (name, kind) in &it.fields {
            writeln!(out, "    pub {name}: {kind},").unwrap();
        }
        writeln!(out, "}}").unwrap();
    }

    writeln!(out, "\nmod {crate_name}_raw {{").unwrap();
    writeln!(out, "    #[allow(unused_imports)]\n    use super::*;\n").unwrap();
    writeln!(out, "    unsafe extern \"C\" {{").unwrap();
    for export in &bound.exports {
        writeln!(out, "        pub fn {}({}){};", export.symbol, raw_params(export), result(export)).unwrap();
    }
    writeln!(out, "    }}\n}}").unwrap();

    for export in &bound.exports {
        let call = format!("unsafe {{ {crate_name}_raw::{}({}) }}", export.symbol, arguments(export));
        let kinds = export.params.iter().map(|(_, kind)| kind).chain(&export.result);
        let has_pointer = kinds.into_iter().any(|kind| kind.starts_with('*'));
        let is_unsafe = has_pointer || !export.requires.is_empty();

        writeln!(out).unwrap();
        for doc in &export.docs {
            writeln!(out, "///{}{doc}", if doc.is_empty() { "" } else { " " }).unwrap();
        }
        if !export.docs.is_empty() && (is_unsafe || !export.ensures.is_empty()) {
            writeln!(out, "///").unwrap();
        }
        if is_unsafe {
            writeln!(out, "/// # Safety\n///").unwrap();
            if export.requires.is_empty() {
                writeln!(out, "/// Each pointer has to be valid for what the Rattle function does with it.").unwrap();
            } else {
                let owes = "The caller has to meet the Rattle contract's `requires`, which nothing checks here:";
                writeln!(out, "/// {owes}").unwrap();
                clauses(&mut out, &export.requires);
            }
            if !export.ensures.is_empty() {
                writeln!(out, "///").unwrap();
            }
        }
        if !export.ensures.is_empty() {
            let state = if proved { ", which Rattle proved" } else { ", NOT proved in this build" };
            writeln!(out, "/// The Rattle contract's `ensures`{state}:").unwrap();
            clauses(&mut out, &export.ensures);
        }
        let keyword = if is_unsafe { "unsafe " } else { "" };
        let (name, params, result) = (&export.symbol, params(export), result(export));
        writeln!(out, "pub {keyword}fn {name}({params}){result} {{\n    {call}\n}}").unwrap();

        // With no pointer, the `requires` clauses are all that the caller owes, so testing them is enough.
        let tests: Option<Vec<String>> =
            export.requires.iter().map(|clause| requires::to_rust(clause, &export.params)).collect();
        if let (false, false, Some(tests)) = (has_pointer, export.requires.is_empty(), tests) {
            let kind = export.result.as_deref().unwrap_or("()");
            writeln!(out, "\n/// Calls [`{name}`] if its `requires` holds, and returns `None` if it doesn't:").unwrap();
            clauses(&mut out, &export.requires);
            writeln!(out, "///").unwrap();
            writeln!(out, "/// The test is done in 128 bits, and a clause that overflows them counts as failing.")
                .unwrap();
            writeln!(out, "pub fn {name}_checked({params}) -> Option<{kind}> {{").unwrap();
            writeln!(out, "    let holds = {};", tests.join("\n        && ")).unwrap();
            writeln!(out, "    holds.then(|| {call})\n}}").unwrap();
        }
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
    export.params.iter().map(|(name, kind)| format!("{name}: {kind}")).collect::<Vec<_>>().join(", ")
}

/// The parameters as C has them, where a slice is two.
fn raw_params(export: &Export) -> String {
    let each = export.params.iter().map(|(name, kind)| match slice_of(kind) {
        Some((true, element)) => format!("{name}_ptr: *mut {element}, {name}_len: usize"),
        Some((false, element)) => format!("{name}_ptr: *const {element}, {name}_len: usize"),
        None => format!("{name}: {kind}"),
    });
    each.collect::<Vec<_>>().join(", ")
}

fn arguments(export: &Export) -> String {
    let each = export.params.iter().map(|(name, kind)| match slice_of(kind) {
        Some((true, _)) => format!("{name}.as_mut_ptr(), {name}.len()"),
        Some((false, _)) => format!("{name}.as_ptr(), {name}.len()"),
        None => name.clone(),
    });
    each.collect::<Vec<_>>().join(", ")
}

fn result(export: &Export) -> String {
    export.result.as_ref().map(|kind| format!(" -> {kind}")).unwrap_or_default()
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
    ensures sums {
        result ≡ a + b
    }
{
    add(a, b)
}

#[unsafe(no_mangle)]
pub extern "C" fn fill(to: *mut u8, count: usize) { }

#[unsafe(no_mangle)]
pub extern "C" fn checksum(bytes: &[u8], out: &mut [u32]) -> u64 { 0 }

/// What a slice adds up to.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Stats {
    /// How many there were.
    pub count: u32,
    pub sum: u64,
    pub first: [u8; 4],
}

#[repr(C)]
pub struct Pair { pub low: Stats, pub high: Stats }

#[repr(C)]
pub struct Sealed { pub open: u32, hidden: u32 }

pub struct Loose { pub a: u32 }

#[unsafe(no_mangle)]
pub extern "C" fn stats(values: &[u32], scale: &u32) -> Stats { todo!() }

#[unsafe(no_mangle)]
pub extern "C" fn widen(pair: &mut Pair, by: Stats) { }

#[unsafe(no_mangle)]
pub extern "C" fn unseal(it: Sealed) -> u32 { 0 }

#[unsafe(no_mangle)]
pub extern "C" fn loosen(it: &Loose) -> u32 { 0 }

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

    fn bound() -> Bound {
        check(scan(SOURCE))
    }

    #[test]
    fn finds_exports_with_their_clauses() {
        let bound = bound();
        let symbols: Vec<_> = bound.exports.iter().map(|it| it.symbol.as_str()).collect();
        assert_eq!(symbols, ["adder_add", "adder_add_exact", "fill", "checksum", "stats", "widen"]);

        let plain = &bound.exports[0];
        assert_eq!(plain.docs, ["Adds, and saturates."]);
        assert_eq!(plain.params, [pair("a", "u32"), pair("b", "u32")]);
        assert_eq!(plain.result.as_deref(), Some("u32"));
        assert!(plain.requires.is_empty() && plain.ensures.is_empty());

        let exact = &bound.exports[1];
        assert_eq!(exact.requires, ["a + b < 2 ^ 32"]);
        assert_eq!(exact.ensures, ["result ≡ a + b"]);

        assert_eq!(bound.exports[2].params, [pair("to", "*mut u8"), pair("count", "usize")]);
        assert_eq!(bound.exports[2].result, None);
    }

    #[test]
    fn says_why_an_export_has_no_wrapper() {
        let reasons: Vec<_> = bound().skipped.into_iter().map(|it| (it.name, it.reason)).collect();
        let sealed = "the struct `Sealed` can't be bound: the field `hidden` isn't `pub`";
        assert_eq!(
            reasons,
            [
                ("unseal".to_owned(), sealed.to_owned()),
                ("loosen".to_owned(), "the type `&Loose` isn't supported yet".to_owned()),
                ("area".to_owned(), "the type `Size` isn't supported yet".to_owned()),
            ]
        );
    }

    #[test]
    fn a_wrapper_is_unsafe_exactly_when_the_caller_owes_something() {
        let text = render("adder", true, &bound());
        assert!(text.contains("pub fn adder_add(a: u32, b: u32) -> u32 {"));
        assert!(text.contains("pub unsafe fn adder_add_exact(a: u32, b: u32) -> u32 {"));
        assert!(text.contains("pub unsafe fn fill(to: *mut u8, count: usize) {"));
        assert!(text.contains("/// a + b < 2 ^ 32"));
        let raw = "pub fn checksum(bytes_ptr: *const u8, bytes_len: usize, out_ptr: *mut u32, out_len: usize) -> u64;";
        assert!(text.contains(raw));
        assert!(text.contains("pub fn checksum(bytes: &[u8], out: &mut [u32]) -> u64 {"));
        assert!(text.contains("adder_raw::checksum(bytes.as_ptr(), bytes.len(), out.as_mut_ptr(), out.len())"));
        assert!(text.contains("which Rattle proved"));
        assert!(render("adder", false, &bound()).contains("NOT proved in this build"));
    }

    #[test]
    fn a_simple_requires_also_gets_a_checked_wrapper() {
        let text = render("adder", true, &bound());
        assert!(text.contains("pub fn adder_add_exact_checked(a: u32, b: u32) -> Option<u32> {"));
        assert!(text.contains("holds.then(|| unsafe { adder_raw::adder_add_exact(a, b) })"));
        assert!(!text.contains("fill_checked"));
        assert!(!text.contains("adder_add_checked"));
    }

    #[test]
    fn writes_the_structs_that_can_cross() {
        let bound = bound();
        let names: Vec<_> = bound.structs.iter().map(|it| it.name.as_str()).collect();
        assert_eq!(names, ["Stats", "Pair"]);
        let text = render("adder", true, &bound);
        let stats = "/// What a slice adds up to.\n#[repr(C)]\n#[derive(Clone, Copy, Debug, PartialEq)]\n\
                     pub struct Stats {\n    pub count: u32,\n    pub sum: u64,\n    pub first: [u8; 4],\n}";
        assert!(text.contains(stats), "{text}");
        assert!(text.contains("pub fn stats(values: &[u32], scale: &u32) -> Stats {"));
        assert!(text.contains("pub fn stats(values_ptr: *const u32, values_len: usize, scale: &u32) -> Stats;"));
        assert!(text.contains("pub fn widen(pair: &mut Pair, by: Stats) {"));
    }

    #[test]
    fn a_slice_is_only_a_parameter() {
        let result = "#[unsafe(no_mangle)]\npub extern \"C\" fn tail(a: &[u8]) -> &[u8] { a }\n";
        assert_eq!(check(scan(result)).skipped[0].reason, "the type `&[u8]` isn't supported yet");
        let text = "#[unsafe(no_mangle)]\npub extern \"C\" fn length(a: &[Text]) -> usize { 0 }\n";
        assert_eq!(check(scan(text)).skipped[0].reason, "the type `&[Text]` isn't supported yet");
    }

    #[test]
    fn leaves_out_what_it_cannot_read() {
        let generic = "#[unsafe(no_mangle)]\npub extern \"C\" fn pick<'a>(a: &'a u32) -> u32 { 0 }\n";
        assert_eq!(scan(generic).skipped[0].reason, "it is generic");
        let pattern = "#[unsafe(no_mangle)]\npub extern \"C\" fn sum((a, b): Pair) -> u32 { 0 }\n";
        assert!(scan(pattern).skipped[0].reason.contains("pattern"));
    }
}
