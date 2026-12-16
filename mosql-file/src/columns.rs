//! Column projection for streamed CSV/TSV scans.
//!
//! A streaming `find`/`find-one` over a delimited file used to build a complete
//! `Val::Obj` for **every** row: one owned `String` key cloned out of the header
//! per cell, one coerced [`Val`] per cell, and the object dropped again as soon
//! as the row failed to match. The query almost always pins one or two columns,
//! so the remaining work is pure waste -- and it dominates the scan.
//!
//! This module resolves the field names the query mentions to column indices
//! **once**, after the header line, and keeps a small *scratch* object whose
//! keys are also created once. Each row then only writes the queried columns'
//! values into pre-made slots, and matching is still done by
//! [`engine::matches`] -- the same function the non-streaming path uses. That
//! is deliberate: this module never re-implements query semantics, so a
//! `$regex`, `$in`, `$exists` or any future operator behaves identically with
//! and without the projection.
//!
//! Anything that makes projection unsound (a dotted path, `$expr`, `$where`,
//! a non-object query) disables it and the scan builds whole rows as before.
//! Slow is recoverable; wrong is not.

use alloc::string::String;
use alloc::vec::Vec;

use crate::codec::coerce_cell_raw;
use crate::json::{Obj, Val};

/// Query fields resolved to column positions, with reusable storage.
pub struct Projection {
    /// Header index of each queried field, in `fields` order.
    indices: Vec<usize>,
    /// The delimiter as a byte, for the delimiter scan.
    delimiter_byte: u8,
    /// The queried field names, in the same order.
    fields: Vec<String>,
    /// Highest index in `indices` (rows shorter than this have gaps).
    max_index: usize,
}

impl Projection {
    /// Resolve the fields `query` reads against `header`.
    ///
    /// Returns `None` when the query cannot be projected, in which case the
    /// caller must build full rows. Note that a queried field missing from the
    /// header does **not** disable projection: it is simply absent from every
    /// scratch row, which is exactly what a real row would contain.
    pub fn compile(query: &Val, header: &[String], delimiter: char) -> Option<Projection> {
        let names = required_fields(query)?;
        if names.is_empty() {
            return None;
        }
        let mut indices = Vec::with_capacity(names.len());
        let mut fields = Vec::with_capacity(names.len());
        for name in names {
            // `rposition`, not `position`: a duplicated header name makes the
            // row builder insert twice, and `Obj::insert` keeps the *last*
            // value. Reading the first column instead would disagree with the
            // document the slow path builds.
            if let Some(i) = header.iter().rposition(|h| *h == name) {
                indices.push(i);
                fields.push(name);
            }
        }
        if indices.is_empty() {
            return None;
        }
        let max_index = indices.iter().copied().max().unwrap_or(0);
        let delimiter_byte = if delimiter.is_ascii() { delimiter as u8 } else { 0 };
        if delimiter_byte == 0 {
            // A multi-byte delimiter cannot be scanned byte-wise.
            return None;
        }
        Some(Projection {
            indices,
            fields,
            delimiter_byte,
            max_index,
        })
    }

    /// A scratch document holding every queried field, ready to be overwritten.
    pub fn scratch(&self) -> Val {
        let mut m = Obj::new();
        for f in &self.fields {
            m.insert(f.clone(), Val::Null);
        }
        Val::Obj(m)
    }

    /// Number of columns projected.
    pub fn width(&self) -> usize {
        self.indices.len()
    }

    /// Decide whether `line` can match **without splitting it into cells**.
    ///
    /// Splitting is the entire remaining cost of a projected scan: on a 55 MB
    /// CSV, `line.split(',')` for every row was ~4.6x slower than reading only
    /// the queried columns. This walks the delimiters up to the last column the
    /// filter needs, materialises that one cell, and hands it to
    /// [`matches_row`](Self::matches_row) in a scratch slice.
    ///
    /// Returns `None` when the line cannot be judged this way -- it contains a
    /// `"` (so the cell text is not the raw text), a lone CR, or it is too
    /// short to hold a projected column. The caller then splits normally.
    ///
    /// `cells` is the caller's scratch vector; it is cleared and refilled so no
    /// row allocates.
    pub fn try_line(
        &self,
        cells: &mut Vec<String>,
        scratch: &mut Val,
        query: &Val,
        line: &str,
        raw: bool,
    ) -> Option<Result<bool, String>> {
        let bytes = line.as_bytes();
        // A quote would change what every cell means; a lone CR ends the record
        // early. Neither is worth guessing at -- take the general path.
        if bytes.contains(&b'"') || crate::codec::has_lone_cr(bytes) {
            return None;
        }
        cells.clear();
        let mut field = 0usize;
        let mut start = 0usize;
        let mut i = 0usize;
        // `field` is the index of the cell currently being read, so it counts
        // *up to* the last one that began before the line ended.
        while i <= bytes.len() {
            if i == bytes.len() || bytes[i] == self.delimiter_byte {
                if self.indices.iter().any(|&c| c == field) {
                    while cells.len() <= field {
                        cells.push(String::new());
                    }
                    cells[field] = String::from(&line[start..i]);
                }
                if i == bytes.len() {
                    break;
                }
                field += 1;
                start = i + 1;
                if field > self.max_index {
                    break;
                }
            }
            i += 1;
        }
        // A row shorter than a projected column cannot be judged here, because
        // `matches_row` distinguishes an absent field from a null one.
        if field < self.max_index {
            return None;
        }
        Some(self.matches_row(scratch, query, cells, raw))
    }

    /// Write `row`'s projected values into `scratch`, then run the query.
    ///
    /// The scratch object is left holding this row, so the next call overwrites
    /// in place. Only a row short enough to be *missing* a projected column
    /// takes the rebuilding branch, which is rare in practice.
    pub fn matches_row(&self, scratch: &mut Val, query: &Val, row: &[String], raw: bool) -> Result<bool, String> {
        let m = match scratch {
            Val::Obj(m) => m,
            _ => return Err(String::from("internal: projection scratch is not an object")),
        };
        if row.len() > self.max_index {
            // Fast path: every projected column exists. Values are replaced in
            // place -- no key is cloned and the object never reallocates.
            // `scratch` always starts out shaped correctly (see `scratch()`),
            // and the short-row branch below is the only one that reshapes it,
            // so the slots line up. Assert rather than rebuild in the hot loop.
            if m.len() == self.indices.len() {
                for (k, &col) in self.indices.iter().enumerate() {
                    m.0[k].1 = coerce_cell_raw(&row[col], raw);
                }
            } else {
                m.clear();
                for (k, &col) in self.indices.iter().enumerate() {
                    m.insert(self.fields[k].clone(), coerce_cell_raw(&row[col], raw));
                }
            }
        } else {
            // A short row genuinely lacks some of these fields; rebuilding with
            // only the present ones reproduces what `get_path` would return.
            // This matters beyond null-vs-missing: `$type: "undefined"` tells an
            // absent field apart from a null one, so the slot must be *absent*,
            // not merely null.
            m.clear();
            for (k, &col) in self.indices.iter().enumerate() {
                if let Some(cell) = row.get(col) {
                    m.insert(self.fields[k].clone(), coerce_cell_raw(cell, raw));
                }
            }
        }
        crate::engine::matches(scratch, query)
    }
}

/// Every top-level field name the query reads, or `None` if the query reaches
/// into the document in a way a flat projection cannot represent.
fn required_fields(query: &Val) -> Option<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    collect(query, &mut out)?;
    Some(out)
}

/// `$1`, `$2`, … -- the column names the headerless reader invents.
fn is_positional(name: &str) -> bool {
    match name.strip_prefix('$') {
        Some(digits) => !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()),
        None => false,
    }
}

fn collect(query: &Val, out: &mut Vec<String>) -> Option<()> {
    let map = match query {
        Val::Null => return Some(()),
        Val::Obj(m) => m,
        // A non-object query is an error for `engine::matches`; do not project
        // it, so the error message surfaces from the usual place.
        _ => return None,
    };
    for (key, cond) in map {
        match key.as_str() {
            // These read the whole document: `$expr` evaluates an expression
            // over arbitrary fields, `$where` is opaque.
            "$expr" | "$where" | "$text" => return None,
            // Clauses are documents; recurse into each.
            "$and" | "$or" | "$nor" => {
                let clauses = cond.as_arr()?;
                for clause in clauses {
                    collect(clause, out)?;
                }
            }
            // `{"$not": {...}}` negates a condition on the document.
            "$not" => collect(cond, out)?,
            "$comment" => {}
            other => {
                // A dotted path needs a nested object, so it is not a column.
                // A key beginning with `$` is normally an operator, but the
                // headerless reader names its columns `$1`..`$n`, and those do
                // map one-to-one onto a column index -- `required_fields` has
                // already filtered out the logical operators, so anything
                // `$`-prefixed reaching here is positional.
                if other.is_empty() || other.contains('.') {
                    return None;
                }
                // Only `$<digits>` is a positional column. Any other
                // `$`-prefixed key is an operator the engine will reject when
                // it evaluates the query -- and it must get the chance to, so
                // that error is not swallowed by a projection that decided the
                // key was just a missing field.
                if other.starts_with('$') && !is_positional(other) {
                    return None;
                }
                if !out.iter().any(|f| f == other) {
                    out.push(String::from(other));
                }
            }
        }
    }
    Some(())
}
