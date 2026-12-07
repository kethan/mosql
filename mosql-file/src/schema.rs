//! `schema`: what is in this file?
//!
//! One streaming pass, memory proportional to the number of *fields* rather
//! than rows. For each top-level field it answers the four questions you have
//! when a file lands in front of you and you did not create it:
//!
//!   * what type is it   (and does that type change mid-file)
//!   * is it always there (and what fraction of rows have it)
//!   * what does it look like (min/max for numbers, distinct count and a
//!     sample for strings, so `"level": "warn"` is visible without a second
//!     command)
//!   * is it nested (arrays and objects are reported as such, not guessed at)
//!
//! It is deliberately a *description of the file*, not a schema you can
//! enforce: there is nothing to declare, and it never fails because a row
//! disagrees with a row before it. The type column reports `mixed` when that
//! happens, which is the useful answer for real exports.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::codec::{self, Format, ReadOpts};
use crate::json::{FmtBuf, Obj, Val};

/// Rows sampled for the "does the type change" question. A file can be
/// enormous; the point of `schema` is to be fast on a file you have never
/// seen, and a type that only appears in row 900 001 is not worth a full scan.
pub const DEFAULT_SAMPLE: usize = 20_000;

/// How many distinct values to remember per string field before giving up
/// and reporting `>25 distinct`. Keeps memory bounded on a high-cardinality
/// column like a timestamp or a UUID.
const MAX_DISTINCT: usize = 25;

/// One field's accumulating summary.
#[derive(Clone, Debug)]
struct Field {
    /// Rows where the field appears (a null value still counts: the key is
    /// there, which is what presence means for a file you did not write).
    seen: u64,
    /// Rows where the field appears and is not null.
    present: u64,
    /// Count per JSON type name, so `mixed` can name what it is mixed of.
    types: BTreeMap<&'static str, u64>,
    /// Distinct string values, capped at `MAX_DISTINCT`. Once the cap is hit
    /// the list is dropped and `distinct_overflow` takes over, so a non-empty
    /// list is always *complete* -- never a prefix.
    distinct: Vec<String>,
    distinct_overflow: bool,
    /// Numeric range.
    min: Option<f64>,
    max: Option<f64>,
    /// First value seen, as a printable sample.
    sample: Option<String>,
}

impl Field {
    fn new() -> Field {
        Field {
            seen: 0,
            present: 0,
            types: BTreeMap::new(),
            distinct: Vec::new(),
            distinct_overflow: false,
            min: None,
            max: None,
            sample: None,
        }
    }

    fn observe(&mut self, v: &Val) {
        self.seen += 1;
        if v.is_null() {
            return;
        }
        self.present += 1;
        *self.types.entry(v.type_name()).or_insert(0) += 1;
        if self.sample.is_none() {
            self.sample = Some(short(v));
        }
        match v {
            Val::Num(n) => {
                let n = *n;
                self.min = Some(match self.min {
                    Some(m) if m < n => m,
                    _ => n,
                });
                self.max = Some(match self.max {
                    Some(m) if m > n => m,
                    _ => n,
                });
            }
            Val::Str(s) => {
                if !self.distinct_overflow {
                    if !self.distinct.iter().any(|d| d == s) {
                        self.distinct.push(s.clone());
                        if self.distinct.len() > MAX_DISTINCT {
                            self.distinct_overflow = true;
                            self.distinct.clear();
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// The reported type: one name, or `mixed` when the file disagrees with
    /// itself. When it is mixed, the breakdown is the interesting part.
    fn type_label(&self) -> String {
        if self.types.len() == 1 {
            let (name, _) = self.types.iter().next().unwrap();
            return String::from(*name);
        }
        if self.types.is_empty() {
            return String::from("null");
        }
        let mut parts: Vec<String> = Vec::new();
        for (name, n) in self.types.iter() {
            parts.push(format!("{}:{}", name, n));
        }
        format!("mixed({})", parts.join(","))
    }
}

fn short(v: &Val) -> String {
    match v {
        Val::Str(s) => {
            let cut = s.chars().take(28).collect::<String>();
            if cut.len() < s.len() {
                format!("\"{}…\"", cut)
            } else {
                format!("\"{}\"", cut)
            }
        }
        Val::Num(n) => format_num(*n),
        Val::Bool(b) => String::from(if *b { "true" } else { "false" }),
        Val::Null => String::from("null"),
        Val::Arr(a) => format!("[{} items]", a.len()),
        Val::Obj(o) => format!("{{{} fields}}", o.len()),
    }
}

/// Integers print without a trailing `.0`; everything else keeps up to two
/// decimals, which is enough to tell 0.4 from 9812.7 without inventing
/// precision. `FmtBuf` rather than `format!("{:.2}")`: json.rs already pays
/// for hand-rolled float rendering, and format!'s float path is ~15 KB this
/// binary refuses to carry. The 1e15 guard sends extremes to scientific
/// notation, where a fixed-point rendering would be useless anyway.
fn format_num(n: f64) -> String {
    if n.abs() >= 1e15 {
        let mut b = FmtBuf::new();
        b.scientific(n);
        return String::from(b.as_str());
    }
    let mut b = FmtBuf::new();
    b.fixed(n, 2);
    String::from(b.as_str())
}

/// Summary of one file. `rows` is how many rows were sampled, not how many
/// the file has, and the output says so when they differ.
pub struct Schema {
    pub rows: u64,
    pub sampled: bool,
    fields: Vec<(String, Field)>,
}

/// Read `path` and summarise it. `sample` caps the rows visited.
pub fn of_file(path: &str, format: Format, opts: &ReadOpts, sample: usize) -> Result<Schema, String> {
    let mut fields: Vec<(String, Field)> = Vec::new();
    let mut index: BTreeMap<String, usize> = BTreeMap::new();

    let (_, visited, exhausted) = codec::scan_file(
        path,
        format,
        opts,
        Some(sample),
        &mut |doc| {
            if let Val::Obj(obj) = doc {
                for (k, v) in obj.iter() {
                    let slot = match index.get(k) {
                        Some(i) => *i,
                        None => {
                            let i = fields.len();
                            fields.push((k.clone(), Field::new()));
                            index.insert(k.clone(), i);
                            i
                        }
                    };
                    fields[slot].1.observe(v);
                }
            }
            Ok(codec::Flow::Continue)
        },
    )?;

    // `visited` is what the scanner saw; `exhausted` says it reached EOF
    // rather than stopping at the sample cap.
    Ok(Schema {
        rows: visited as u64,
        sampled: !exhausted,
        fields,
    })
}

impl Schema {
    /// Sort fields by how often they appear (so the core fields come first),
    /// keeping the first-seen order for ties. Deterministic for tests.
    fn ordered(&self) -> Vec<(&String, &Field)> {
        let mut out: Vec<(&String, &Field)> = self.fields.iter().map(|(k, v)| (k, v)).collect();
        out.sort_by(|a, b| b.1.present.cmp(&a.1.present));
        out
    }

    /// Machine-readable form: one entry per field.
    pub fn to_val(&self) -> Val {
        let mut list: Vec<Val> = Vec::new();
        for (name, f) in self.ordered() {
            let mut o = Obj::new();
            o.insert(String::from("field"), Val::str(name));
            o.insert(String::from("type"), Val::str(&f.type_label()));
            o.insert(
                String::from("percent"),
                Val::Num(if self.rows == 0 {
                    0.0
                } else {
                    (f.seen as f64) * 100.0 / (self.rows as f64)
                }),
            );
            if let (Some(lo), Some(hi)) = (f.min, f.max) {
                o.insert(String::from("min"), Val::Num(lo));
                o.insert(String::from("max"), Val::Num(hi));
            }
            if !f.distinct.is_empty() {
                let mut vals: Vec<Val> = f.distinct.iter().map(|s| Val::str(s.as_str())).collect();
                vals.sort_by(|a, b| a.as_str().unwrap_or("").cmp(b.as_str().unwrap_or("")));
                o.insert(String::from("distinct"), Val::Arr(vals));
            } else if f.distinct_overflow {
                o.insert(String::from("distinct"), Val::str(&format!(">{MAX_DISTINCT}")));
            }
            if let Some(s) = &f.sample {
                o.insert(String::from("sample"), Val::str(s));
            }
            list.push(Val::Obj(o));
        }
        let mut top = Obj::new();
        top.insert(String::from("rows"), Val::Num(self.rows as f64));
        top.insert(String::from("sampled"), Val::Bool(self.sampled));
        top.insert(String::from("fields"), Val::Arr(list));
        Val::Obj(top)
    }

    /// Human form: aligned columns, one line per field. This is what a person
    /// gets by default, because a wall of JSON is not an answer to "what is in
    /// this file".
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        let rows = self.rows;
        out.push_str(&format!(
            "{} row{}{}\n",
            rows,
            if rows == 1 { "" } else { "s" },
            if self.sampled { " (sampled)" } else { "" }
        ));
        if self.fields.is_empty() {
            out.push_str("  (no object fields)\n");
            return out;
        }
        let ordered = self.ordered();
        let width = ordered
            .iter()
            .map(|(n, _)| n.chars().count())
            .max()
            .unwrap_or(0)
            .clamp(3, 19);

        for (name, f) in &ordered {
            let pct = if rows == 0 {
                0.0
            } else {
                (f.seen as f64) * 100.0 / (rows as f64)
            };
            // "always" reads better than "100%" and is the common case.
            let presence = if pct >= 99.95 {
                String::from("always")
            } else if pct < 0.05 && f.seen > 0 {
                String::from("<0.1%")
            } else {
                let mut b = FmtBuf::new();
                b.fixed(pct, 0);
                let mut text = String::from(b.as_str());
                text.push('%');
                text
            };
            // Hand-padded columns: `{:<width$}` is the only width formatting
            // in the crate, and core's str-padding code exists for nothing
            // else. Two spaces separate the columns, so a name wider than
            // `width` only shifts its own row.
            out.push_str("  ");
            push_padded(&mut out, name, width);
            out.push_str("  ");
            push_padded(&mut out, &f.type_label(), 20);
            out.push_str("  ");
            push_padded(&mut out, &presence, 7);
            out.push_str("  ");
            out.push_str(&describe(f));
            out.push('\n');
        }
        out
    }
}

/// Pad `s` to `width` characters with spaces (what `{:<width$}` would do).
fn push_padded(out: &mut String, s: &str, width: usize) {
    out.push_str(s);
    for _ in s.chars().count()..width {
        out.push(' ');
    }
}

/// The trailing "what does it look like" column.
fn describe(f: &Field) -> String {
    if f.present == 0 {
        return String::from("all null");
    }
    if let (Some(lo), Some(hi)) = (f.min, f.max) {
        let mut range = format_num(lo);
        range.push_str(" … ");
        range.push_str(&format_num(hi));
        return range;
    }
    if f.distinct_overflow {
        return format!(">{} distinct", MAX_DISTINCT);
    }
    if !f.distinct.is_empty() {
        let mut vals = f.distinct.clone();
        vals.sort();
        let joined = vals
            .iter()
            .map(|s| {
                if s.chars().count() > 20 {
                    format!("\"{}…\"", s.chars().take(20).collect::<String>())
                } else {
                    format!("\"{}\"", s)
                }
            })
            .collect::<Vec<String>>()
            .join(" | ");
        // A non-empty list holds every distinct value (see `distinct`), so
        // there is nothing to elide: the ellipsis belongs to the overflow
        // branch above.
        return joined;
    }
    match &f.sample {
        Some(s) => s.clone(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `alloc` is not `#[macro_use]`, so `format!` is not in scope in child
    // modules by default.
    use alloc::format;

    fn field_of(vals: &[Val]) -> Field {
        let mut f = Field::new();
        for v in vals {
            f.observe(v);
        }
        f
    }

    #[test]
    fn type_is_mixed_when_a_field_changes_type() {
        let f = field_of(&[Val::int(1), Val::str("x")]);
        assert_eq!(f.type_label(), "mixed(number:1,string:1)");
    }

    #[test]
    fn nulls_count_as_seen_but_not_present() {
        let f = field_of(&[Val::Null, Val::int(3)]);
        assert_eq!(f.seen, 2);
        assert_eq!(f.present, 1);
        assert_eq!(f.min, Some(3.0));
        assert_eq!(f.max, Some(3.0));
    }

    #[test]
    fn distinct_is_capped() {
        let vals: Vec<Val> = (0..MAX_DISTINCT + 5).map(|i| Val::str(&format!("v{i}"))).collect();
        let f = field_of(&vals);
        assert!(f.distinct_overflow);
    }

    #[test]
    fn numbers_do_not_print_spurious_decimals() {
        assert_eq!(format_num(3.0), "3");
        assert_eq!(format_num(99.9), "99.9");
        assert_eq!(format_num(0.25), "0.25");
    }
}
