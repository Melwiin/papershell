//! Calculator: arithmetic and unit conversion, answered as you type.
//!
//!   12*8 + 3        2^10        sqrt(2)        20% of 150      7 mod 3
//!   5 km in mi      100 f to c  2.5 gib in mb   90 min to h     1,5 * 2

/// The answer for `query`, or None if it isn't a calculation.
/// Returns (result text, description of what was computed).
pub fn evaluate(query: &str) -> Option<(String, String)> {
    let q = query.trim();
    if q.is_empty() {
        return None;
    }
    if let Some(r) = convert(q) {
        return Some(r);
    }
    // A lone number isn't a calculation worth showing.
    let has_op = q.chars().any(|c| "+-*/^%×÷!(".contains(c))
        || q.contains(" of ")
        || q.contains(" mod ")
        || q.chars().any(|c| c.is_ascii_alphabetic());
    if !has_op {
        return None;
    }
    let v = Parser::new(q)?.parse()?;
    if !v.is_finite() {
        return None;
    }
    Some((format_num(v), format!("{q} =")))
}

// ───────────────────────────── Arithmetic ─────────────────────────────

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Op(char),
    LParen,
    RParen,
}

fn tokenize(s: &str) -> Option<Vec<Tok>> {
    let mut out = Vec::new();
    let cs: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || c == '.' || (c == ',' && i + 1 < cs.len() && cs[i + 1].is_ascii_digit()) {
            let start = i;
            while i < cs.len() && (cs[i].is_ascii_digit() || cs[i] == '.' || cs[i] == ',' || cs[i] == '_') {
                i += 1;
            }
            // Scientific notation: 1e3, 2.5e-4
            if i < cs.len() && (cs[i] == 'e' || cs[i] == 'E') {
                let mut j = i + 1;
                if j < cs.len() && (cs[j] == '-' || cs[j] == '+') {
                    j += 1;
                }
                if j < cs.len() && cs[j].is_ascii_digit() {
                    i = j;
                    while i < cs.len() && cs[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            // "1,5" (German decimal comma) → 1.5
            let text: String = cs[start..i].iter().filter(|c| **c != '_').collect::<String>().replace(',', ".");
            out.push(Tok::Num(text.parse().ok()?));
        } else if c.is_alphabetic() || c == 'π' {
            let start = i;
            while i < cs.len() && (cs[i].is_alphanumeric() || cs[i] == 'π') {
                i += 1;
            }
            out.push(Tok::Ident(cs[start..i].iter().collect::<String>().to_lowercase()));
        } else {
            let t = match c {
                '(' => Tok::LParen,
                ')' => Tok::RParen,
                '×' => Tok::Op('*'),
                '÷' => Tok::Op('/'),
                '+' | '-' | '*' | '/' | '^' | '%' | '!' => Tok::Op(c),
                _ => return None,
            };
            out.push(t);
            i += 1;
        }
    }
    Some(out)
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn new(s: &str) -> Option<Self> {
        Some(Parser { toks: tokenize(s)?, pos: 0 })
    }

    fn parse(mut self) -> Option<f64> {
        let v = self.expr()?;
        (self.pos == self.toks.len()).then_some(v)
    }

    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn eat_op(&mut self, op: char) -> bool {
        if self.peek() == Some(&Tok::Op(op)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn eat_word(&mut self, w: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Ident(s)) if s == w) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    // expr := term (('+' | '-') term)*
    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        loop {
            if self.eat_op('+') {
                v += self.term()?;
            } else if self.eat_op('-') {
                v -= self.term()?;
            } else {
                return Some(v);
            }
        }
    }

    // term := power (('*' | '/' | 'mod' | 'of') power)*
    fn term(&mut self) -> Option<f64> {
        let mut v = self.power()?;
        loop {
            if self.eat_op('*') || self.eat_word("of") {
                v *= self.power()?;
            } else if self.eat_op('/') {
                v /= self.power()?;
            } else if self.eat_word("mod") {
                v = v.rem_euclid(self.power()?);
            } else {
                return Some(v);
            }
        }
    }

    // power := unary ('^' power)?     (right-associative)
    fn power(&mut self) -> Option<f64> {
        let base = self.unary()?;
        if self.eat_op('^') {
            return Some(base.powf(self.power()?));
        }
        Some(base)
    }

    // unary := '-' unary | '+' unary | postfix
    fn unary(&mut self) -> Option<f64> {
        if self.eat_op('-') {
            return Some(-self.unary()?);
        }
        if self.eat_op('+') {
            return self.unary();
        }
        self.postfix()
    }

    // postfix := primary ('%' | '!')*
    fn postfix(&mut self) -> Option<f64> {
        let mut v = self.primary()?;
        loop {
            if self.eat_op('%') {
                v /= 100.0;
            } else if self.eat_op('!') {
                if v < 0.0 || v.fract() != 0.0 || v > 170.0 {
                    return None;
                }
                v = (1..=v as u64).map(|n| n as f64).product();
            } else {
                return Some(v);
            }
        }
    }

    fn primary(&mut self) -> Option<f64> {
        match self.peek()?.clone() {
            Tok::Num(n) => {
                self.pos += 1;
                Some(n)
            }
            Tok::LParen => {
                self.pos += 1;
                let v = self.expr()?;
                (self.peek() == Some(&Tok::RParen)).then(|| self.pos += 1)?;
                Some(v)
            }
            Tok::Ident(name) => {
                self.pos += 1;
                match name.as_str() {
                    "pi" | "π" => return Some(std::f64::consts::PI),
                    "e" => return Some(std::f64::consts::E),
                    "tau" => return Some(std::f64::consts::TAU),
                    _ => {}
                }
                let f: fn(f64) -> f64 = match name.as_str() {
                    "sqrt" => f64::sqrt,
                    "cbrt" => f64::cbrt,
                    "abs" => f64::abs,
                    "round" => f64::round,
                    "floor" => f64::floor,
                    "ceil" => f64::ceil,
                    "ln" => f64::ln,
                    "log" => f64::log10,
                    "log2" => f64::log2,
                    "exp" => f64::exp,
                    "sin" => f64::sin,
                    "cos" => f64::cos,
                    "tan" => f64::tan,
                    "asin" => f64::asin,
                    "acos" => f64::acos,
                    "atan" => f64::atan,
                    _ => return None,
                };
                // Functions need an argument: sqrt(2) or sqrt 2
                let arg = self.postfix()?;
                Some(f(arg))
            }
            _ => None,
        }
    }
}

// ───────────────────────────── Units ─────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dim {
    Length,
    Mass,
    Temp,
    Volume,
    Data,
    Time,
    Speed,
}

/// (names, dimension, factor to the base unit, display name)
const UNITS: &[(&[&str], Dim, f64, &str)] = &[
    (&["mm", "millimeter", "millimeters"], Dim::Length, 0.001, "mm"),
    (&["cm", "centimeter", "centimeters"], Dim::Length, 0.01, "cm"),
    (&["m", "meter", "meters", "metre", "metres"], Dim::Length, 1.0, "m"),
    (&["km", "kilometer", "kilometers"], Dim::Length, 1000.0, "km"),
    (&["in", "inch", "inches"], Dim::Length, 0.0254, "in"),
    (&["ft", "foot", "feet"], Dim::Length, 0.3048, "ft"),
    (&["yd", "yard", "yards"], Dim::Length, 0.9144, "yd"),
    (&["mi", "mile", "miles"], Dim::Length, 1609.344, "mi"),
    (&["mg", "milligram", "milligrams"], Dim::Mass, 0.001, "mg"),
    (&["g", "gram", "grams"], Dim::Mass, 1.0, "g"),
    (&["kg", "kilo", "kilos", "kilogram", "kilograms"], Dim::Mass, 1000.0, "kg"),
    (&["t", "ton", "tons", "tonne", "tonnes"], Dim::Mass, 1_000_000.0, "t"),
    (&["oz", "ounce", "ounces"], Dim::Mass, 28.349523125, "oz"),
    (&["lb", "lbs", "pound", "pounds"], Dim::Mass, 453.59237, "lb"),
    (&["c", "°c", "celsius"], Dim::Temp, 0.0, "°C"),
    (&["f", "°f", "fahrenheit"], Dim::Temp, 0.0, "°F"),
    (&["k", "kelvin"], Dim::Temp, 0.0, "K"),
    (&["ml", "milliliter", "milliliters"], Dim::Volume, 0.001, "ml"),
    (&["l", "liter", "liters", "litre", "litres"], Dim::Volume, 1.0, "l"),
    (&["gal", "gallon", "gallons"], Dim::Volume, 3.785411784, "gal"),
    (&["cup", "cups"], Dim::Volume, 0.2365882365, "cup"),
    (&["b", "byte", "bytes"], Dim::Data, 1.0, "B"),
    (&["kb"], Dim::Data, 1e3, "KB"),
    (&["mb"], Dim::Data, 1e6, "MB"),
    (&["gb"], Dim::Data, 1e9, "GB"),
    (&["tb"], Dim::Data, 1e12, "TB"),
    (&["kib"], Dim::Data, 1024.0, "KiB"),
    (&["mib"], Dim::Data, 1048576.0, "MiB"),
    (&["gib"], Dim::Data, 1073741824.0, "GiB"),
    (&["tib"], Dim::Data, 1099511627776.0, "TiB"),
    (&["ms", "millisecond", "milliseconds"], Dim::Time, 0.001, "ms"),
    (&["s", "sec", "secs", "second", "seconds"], Dim::Time, 1.0, "s"),
    (&["min", "mins", "minute", "minutes"], Dim::Time, 60.0, "min"),
    (&["h", "hr", "hrs", "hour", "hours"], Dim::Time, 3600.0, "h"),
    (&["d", "day", "days"], Dim::Time, 86400.0, "d"),
    (&["wk", "week", "weeks"], Dim::Time, 604800.0, "wk"),
    (&["kmh", "km/h", "kph"], Dim::Speed, 1.0 / 3.6, "km/h"),
    (&["mph"], Dim::Speed, 0.44704, "mph"),
    (&["m/s", "mps"], Dim::Speed, 1.0, "m/s"),
    (&["kn", "knot", "knots"], Dim::Speed, 0.514444, "kn"),
];

fn unit(name: &str) -> Option<(Dim, f64, &'static str)> {
    let n = name.trim().to_lowercase();
    UNITS.iter().find(|(names, ..)| names.contains(&n.as_str())).map(|(_, d, f, disp)| (*d, *f, *disp))
}

fn to_kelvin(v: f64, u: &str) -> f64 {
    match u {
        "°C" => v + 273.15,
        "°F" => (v - 32.0) * 5.0 / 9.0 + 273.15,
        _ => v,
    }
}

fn from_kelvin(k: f64, u: &str) -> f64 {
    match u {
        "°C" => k - 273.15,
        "°F" => (k - 273.15) * 9.0 / 5.0 + 32.0,
        _ => k,
    }
}

/// "5 km in mi", "100f to c", "2.5 gib → mb"
fn convert(q: &str) -> Option<(String, String)> {
    let lower = q.to_lowercase();
    let (left, right) = [" in ", " to ", " as ", " → ", " -> "]
        .iter()
        .find_map(|sep| lower.rsplit_once(sep))?;
    let (to_dim, to_f, to_name) = unit(right)?;
    // Split "<expression><unit>" at the trailing unit.
    let left = left.trim();
    let split = left
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_ascii_digit() || *c == ')' || c.is_whitespace())
        .map(|(i, c)| i + c.len_utf8())?;
    let (num_part, unit_part) = left.split_at(split);
    let (from_dim, from_f, from_name) = unit(unit_part)?;
    if from_dim != to_dim {
        return None;
    }
    let v = Parser::new(num_part.trim())?.parse()?;
    let out = if from_dim == Dim::Temp {
        from_kelvin(to_kelvin(v, from_name), to_name)
    } else {
        v * from_f / to_f
    };
    out.is_finite().then(|| {
        (
            format!("{} {to_name}", format_num(out)),
            format!("{} {from_name} =", format_num(v)),
        )
    })
}

/// Up to 10 significant digits, no trailing zeros; scientific for extremes.
pub fn format_num(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    let a = v.abs();
    if !(1e-6..1e15).contains(&a) {
        return format!("{v:e}");
    }
    let digits = (10 - a.log10().floor() as i32 - 1).clamp(0, 12) as usize;
    let s = format!("{v:.digits$}");
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_owned() } else { s };
    if s == "-0" { "0".into() } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(q: &str) -> String {
        evaluate(q).map(|x| x.0).unwrap_or_else(|| "none".into())
    }

    #[test]
    fn arithmetic() {
        assert_eq!(r("12*8+3"), "99");
        assert_eq!(r("2^10"), "1024");
        assert_eq!(r("2^3^2"), "512");
        assert_eq!(r("-(3+4)*2"), "-14");
        assert_eq!(r("1/3"), "0.3333333333");
        assert_eq!(r("1,5 * 2"), "3");
        assert_eq!(r("20% of 150"), "30");
        assert_eq!(r("7 mod 3"), "1");
        assert_eq!(r("5!"), "120");
        assert_eq!(r("sqrt(16) + sqrt 9"), "7");
        assert_eq!(r("2 pi"), "none"); // no implicit multiplication
        assert_eq!(r("pi*2"), "6.283185307");
        assert_eq!(r("10 × 3 ÷ 4"), "7.5");
    }

    #[test]
    fn not_calculations() {
        assert_eq!(r("42"), "none");
        assert_eq!(r("firefox"), "none");
        assert_eq!(r("(1+2"), "none");
        assert_eq!(r("1/0"), "none");
    }

    #[test]
    fn conversions() {
        assert_eq!(r("5 km in mi"), "3.106855961 mi");
        assert_eq!(r("100 f to c"), "37.77777778 °C");
        assert_eq!(r("0c to f"), "32 °F");
        assert_eq!(r("2.5 gib in mb"), "2684.35456 MB");
        assert_eq!(r("90 min to h"), "1.5 h");
        assert_eq!(r("3*2 kg in lb"), "13.22773573 lb");
        assert_eq!(r("5 km in kg"), "none");
    }
}
