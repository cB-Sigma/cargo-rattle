//! Turning a simple `requires` clause into a Rust test of it.
//!
//! A clause is written in AnTT, over natural numbers that have no upper bound. Only a small part of that
//! language is read here: comparisons of sums, products and powers of unsigned integer parameters, slice
//! lengths and literals, joined by `×`. Anything else gives no test, and the wrapper stays `unsafe` only.
//!
//! The Rust test computes in `u128` with checked operations. If a step overflows, the comparison counts
//! as false, so a test can refuse a call that the clause allows, but never allows one that it refuses.
//! There is no subtraction or division, since AnTT's differ from Rust's at the edges.

const UNSIGNED: &[&str] = &["u8", "u16", "u32", "u64", "usize"];

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(u128),
    Name(String),
    Symbol(char),
}

/// A Rust expression of type `bool` that holds only if the clause does, or `None` if the clause isn't simple.
pub fn to_rust(clause: &str, params: &[(String, String)]) -> Option<String> {
    let tokens = tokens(clause)?;
    let mut parser = Parser { tokens: &tokens, at: 0, params };
    let test = parser.conjunction()?;
    (parser.at == tokens.len()).then_some(test)
}

fn tokens(clause: &str) -> Option<Vec<Token>> {
    let mut all = Vec::new();
    let mut rest = clause.trim_start();
    while let Some(first) = rest.chars().next() {
        let length = if first.is_ascii_digit() {
            let length = rest.find(|it: char| !(it.is_ascii_alphanumeric() || it == '_')).unwrap_or(rest.len());
            let digits = rest[..length].replace('_', "");
            let number = match digits.strip_prefix("0x") {
                Some(hex) => u128::from_str_radix(hex, 16).ok()?,
                None => digits.parse().ok()?,
            };
            all.push(Token::Number(number));
            length
        } else if first.is_alphabetic() || first == '_' {
            let length = rest.find(|it: char| !(it.is_alphanumeric() || it == '_')).unwrap_or(rest.len());
            all.push(Token::Name(rest[..length].to_owned()));
            length
        } else if "+*^<>≤≥≡≠×().".contains(first) {
            all.push(Token::Symbol(first));
            first.len_utf8()
        } else {
            return None;
        };
        rest = rest[length..].trim_start();
    }
    Some(all)
}

struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
    params: &'a [(String, String)],
}

impl Parser<'_> {
    fn symbol(&mut self, symbol: char) -> bool {
        let found = self.tokens.get(self.at) == Some(&Token::Symbol(symbol));
        self.at += usize::from(found);
        found
    }

    /// One comparison, or several in brackets joined by `×`.
    fn conjunction(&mut self) -> Option<String> {
        let start = self.at;
        if let Some(only) = self.comparison() {
            if self.tokens.get(self.at) != Some(&Token::Symbol('×')) {
                return Some(only);
            }
        }
        self.at = start;
        let mut all = vec![self.bracketed()?];
        while self.symbol('×') {
            all.push(self.bracketed()?);
        }
        Some(all.join(" && "))
    }

    fn bracketed(&mut self) -> Option<String> {
        if !self.symbol('(') {
            return None;
        }
        let inner = self.conjunction()?;
        self.symbol(')').then(|| format!("({inner})"))
    }

    fn comparison(&mut self) -> Option<String> {
        let left = self.sum()?;
        let operator = match self.tokens.get(self.at)? {
            Token::Symbol('<') => "<",
            Token::Symbol('>') => ">",
            Token::Symbol('≤') => "<=",
            Token::Symbol('≥') => ">=",
            Token::Symbol('≡') => "==",
            Token::Symbol('≠') => "!=",
            _ => return None,
        };
        self.at += 1;
        let right = self.sum()?;
        Some(format!("{left}.zip({right}).is_some_and(|(l, r)| l {operator} r)"))
    }

    fn sum(&mut self) -> Option<String> {
        let mut left = self.product()?;
        while self.symbol('+') {
            let right = self.product()?;
            left = format!("{left}.zip({right}).and_then(|(l, r)| l.checked_add(r))");
        }
        Some(left)
    }

    fn product(&mut self) -> Option<String> {
        let mut left = self.power()?;
        while self.symbol('*') {
            let right = self.power()?;
            left = format!("{left}.zip({right}).and_then(|(l, r)| l.checked_mul(r))");
        }
        Some(left)
    }

    fn power(&mut self) -> Option<String> {
        let base = self.atom()?;
        if !self.symbol('^') {
            return Some(base);
        }
        let exponent = self.atom()?;
        Some(format!("{base}.zip({exponent}).and_then(|(l, r)| l.checked_pow(u32::try_from(r).ok()?))"))
    }

    /// A Rust expression of type `Option<u128>`.
    fn atom(&mut self) -> Option<String> {
        let token = self.tokens.get(self.at)?.clone();
        self.at += 1;
        match token {
            Token::Number(number) => Some(format!("Some({number}u128)")),
            Token::Symbol('(') => {
                let inner = self.sum()?;
                self.symbol(')').then_some(inner)
            }
            Token::Name(name) if name == "usize_bits" => Some("Some(usize::BITS as u128)".to_owned()),
            Token::Name(name) if name == "length" => {
                // `length values.now`, for a slice parameter. A slice's length is the same `.old`.
                let Token::Name(slice) = self.tokens.get(self.at)?.clone() else { return None };
                let Token::Name(when) = self.tokens.get(self.at + 2)?.clone() else { return None };
                if self.tokens.get(self.at + 1) != Some(&Token::Symbol('.'))
                    || !["now", "old", "new"].contains(&when.as_str())
                {
                    return None;
                }
                self.at += 3;
                let kind = self.kind_of(&slice)?;
                let element = kind.strip_prefix("&mut ").or_else(|| kind.strip_prefix('&'))?.trim();
                (element.starts_with('[') && element.ends_with(']') && !element.contains(';'))
                    .then(|| format!("Some({slice}.len() as u128)"))
            }
            Token::Name(name) => UNSIGNED.contains(&self.kind_of(&name)?).then(|| format!("Some({name} as u128)")),
            Token::Symbol(_) => None,
        }
    }

    fn kind_of(&self, name: &str) -> Option<&str> {
        self.params.iter().find(|(param, _)| param == name).map(|(_, kind)| kind.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> Vec<(String, String)> {
        [
            ("a", "u32"),
            ("b", "u32"),
            ("len", "usize"),
            ("data", "&[u8]"),
            ("out", "&mut [u8]"),
            ("delta", "i32"),
            ("flag", "bool"),
        ]
        .iter()
        .map(|(name, kind)| ((*name).to_owned(), (*kind).to_owned()))
        .collect()
    }

    fn test(clause: &str) -> Option<String> {
        to_rust(clause, &params())
    }

    #[test]
    fn reads_comparisons_of_sums_products_and_powers() {
        assert_eq!(
            test("a + b < 2 ^ 32").unwrap(),
            "Some(a as u128).zip(Some(b as u128)).and_then(|(l, r)| l.checked_add(r))\
             .zip(Some(2u128).zip(Some(32u128)).and_then(|(l, r)| l.checked_pow(u32::try_from(r).ok()?)))\
             .is_some_and(|(l, r)| l < r)"
        );
        assert!(test("2 * len < 2 ^ usize_bits").unwrap().contains("Some(usize::BITS as u128)"));
        assert!(test("0x10 ≤ a").unwrap().ends_with("is_some_and(|(l, r)| l <= r)"));
        assert!(test("a ≡ b").unwrap().ends_with("l == r)"));
        assert!(test("a ≠ (b + 1) * 2").is_some());
    }

    #[test]
    fn reads_slice_lengths_and_conjunctions() {
        let both = test("(length data.now ≤ length out.old) × (0 < a)").unwrap();
        assert!(both.contains("Some(data.len() as u128)") && both.contains("Some(out.len() as u128)"));
        assert_eq!(both.matches(" && ").count(), 1);
        assert!(test("((a < b) × (b < len)) × (0 < a)").is_some());
    }

    #[test]
    fn gives_no_test_for_what_it_does_not_know() {
        for clause in [
            "a - b < 4",                                   // subtraction
            "a / b < 4",                                   // division
            "delta < 4",                                   // a signed parameter
            "flag ≡ true",                                 // not a number
            "twin.stored_size (length data.now) ≤ len",    // a function of the specs
            "a < b × b < len",                             // `×` without brackets
            "length a.now < 4",                            // not a slice
            "other < 4",                                   // not a parameter
            "a < 4 →  b < 4",                              // an implication
            "a + b",                                       // not a comparison
            "a < 340282366920938463463374607431768211456", // a literal past 128 bits
            "",
        ] {
            assert_eq!(test(clause), None, "{clause}");
        }
    }
}
