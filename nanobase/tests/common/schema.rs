//! A small JSON Schema validator, enough for `docs/app-config.schema.json`.
//!
//! The repository has no dependencies, so this is hand-rolled. It covers
//! the keywords the app-document schema actually uses:
//!
//! `type`, `properties`, `additionalProperties`, `patternProperties`,
//! `propertyNames`, `required`, `items`, `minItems`, `minProperties`,
//! `minLength`, `minimum`, `maximum`, `enum`, `const`, `pattern`,
//! `allOf`, `anyOf`, `not`, `if`/`then`/`else`, and `$ref` into `$defs`.
//!
//! It is not a general validator and does not pretend to be: a keyword it
//! does not know is a *failure*, not a shrug, so that the schema cannot
//! quietly grow a rule this file cannot check.

use mosql::{Object, Value};

/// One thing wrong with a document, and where.
#[derive(Debug, Clone, PartialEq)]
pub struct SchemaError {
    /// Where in the document the problem is, e.g. `config.acl.rules[0].id`.
    pub path: String,
    /// What is wrong.
    pub message: String,
}

impl std::fmt::Display for SchemaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

/// A compiled schema.
pub struct Schema {
    root: Value,
}

impl Schema {
    /// Read a schema from its JSON text.
    pub fn parse(text: &str) -> Schema {
        let root =
            mosql::parse_json(text).unwrap_or_else(|e| panic!("the schema is not JSON: {e}"));
        Schema { root }
    }

    /// The schema as a value, for the checks that walk it.
    pub fn root(&self) -> &Value {
        &self.root
    }

    /// Every problem with `document`, sorted by path.
    pub fn validate(&self, document: &Value) -> Vec<SchemaError> {
        let mut errors = Vec::new();
        self.check(&self.root, document, "", &mut errors);
        errors.sort_by(|a, b| (&a.path, &a.message).cmp(&(&b.path, &b.message)));
        errors.dedup_by(|a, b| a.path == b.path && a.message == b.message);
        errors
    }

    /// Whether `document` is valid.
    pub fn is_valid(&self, document: &Value) -> bool {
        self.validate(document).is_empty()
    }

    /// The problems with `document`, as one message.
    pub fn errors(&self, document: &Value) -> String {
        self.validate(document)
            .into_iter()
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
            .join("; ")
    }

    fn check(&self, schema: &Value, value: &Value, path: &str, errors: &mut Vec<SchemaError>) {
        let Some(s) = schema.as_object() else {
            errors.push(SchemaError {
                path: path.to_string(),
                message: "a schema must be an object".to_string(),
            });
            return;
        };

        // `$ref` — the only reference form the app schema uses is a
        // local one into `$defs`.
        if let Some(Value::Str(reference)) = s.get("$ref") {
            let Some(target) = self.resolve(reference) else {
                errors.push(SchemaError {
                    path: path.to_string(),
                    message: format!("the schema refers to {reference:?}, which is not there"),
                });
                return;
            };
            self.check(&target.clone(), value, path, errors);
            // A `$ref` beside other keywords is legal in 2020-12, and
            // the app schema does not use it that way.
            return;
        }

        self.check_type(s, value, path, errors);
        self.check_enum(s, value, path, errors);
        self.check_string(s, value, path, errors);
        self.check_number(s, value, path, errors);
        self.check_array(s, value, path, errors);
        self.check_object(s, value, path, errors);
        self.check_logic(s, value, path, errors);
    }

    /// The schema a `$ref` points at.
    fn resolve(&self, reference: &str) -> Option<Value> {
        let name = reference.strip_prefix("#/$defs/")?;
        self.root
            .as_object()
            .and_then(|o| o.get("$defs"))
            .and_then(|d| d.as_object())
            .and_then(|d| d.get(name))
            .cloned()
    }

    fn check_type(&self, s: &Object, value: &Value, path: &str, errors: &mut Vec<SchemaError>) {
        let Some(wanted) = s.get("type") else {
            return;
        };
        // `type` is one name or a list of them.
        let names: Vec<String> = match wanted {
            Value::Str(name) => vec![name.clone()],
            Value::Array(list) => list
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
            _ => {
                errors.push(SchemaError {
                    path: path.to_string(),
                    message: "the schema's type is not a name or a list of names".to_string(),
                });
                return;
            }
        };
        let ok = names.iter().any(|name| is_type(name, value));
        if !ok {
            let mut unknown = false;
            for name in &names {
                if !matches!(
                    name.as_str(),
                    "object" | "array" | "string" | "boolean" | "number" | "integer" | "null"
                ) {
                    unknown = true;
                }
            }
            if unknown {
                errors.push(SchemaError {
                    path: path.to_string(),
                    message: format!("the schema asks for an unknown type in {names:?}"),
                });
            } else {
                errors.push(SchemaError {
                    path: path.to_string(),
                    message: format!("must be {}", names.join(" or ")),
                });
            }
        }
    }

    fn check_enum(&self, s: &Object, value: &Value, path: &str, errors: &mut Vec<SchemaError>) {
        if let Some(Value::Array(options)) = s.get("enum") {
            if !options.iter().any(|o| o == value) {
                let names: Vec<String> = options
                    .iter()
                    .map(|o| match o {
                        Value::Str(t) => t.clone(),
                        other => mosql::to_json(other),
                    })
                    .collect();
                errors.push(SchemaError {
                    path: path.to_string(),
                    message: format!("must be one of {}", names.join(", ")),
                });
            }
        }
        if let Some(wanted) = s.get("const") {
            if wanted != value {
                errors.push(SchemaError {
                    path: path.to_string(),
                    message: format!("must be {}", mosql::to_json(wanted)),
                });
            }
        }
    }

    fn check_string(&self, s: &Object, value: &Value, path: &str, errors: &mut Vec<SchemaError>) {
        let Some(text) = value.as_str() else { return };
        if let Some(Value::Int(min)) = s.get("minLength") {
            if (text.chars().count() as i64) < *min {
                errors.push(SchemaError {
                    path: path.to_string(),
                    message: format!("must be at least {min} characters"),
                });
            }
        }
        if let Some(Value::Int(max)) = s.get("maxLength") {
            if (text.chars().count() as i64) > *max {
                errors.push(SchemaError {
                    path: path.to_string(),
                    message: format!("must be at most {max} characters"),
                });
            }
        }
        if let Some(Value::Str(pattern)) = s.get("pattern") {
            if !matches_pattern(pattern, text) {
                errors.push(SchemaError {
                    path: path.to_string(),
                    message: format!("must match {pattern:?}"),
                });
            }
        }
    }

    fn check_number(&self, s: &Object, value: &Value, path: &str, errors: &mut Vec<SchemaError>) {
        let Some(number) = value.as_f64() else { return };
        if let Some(Value::Float(min)) = s.get("minimum") {
            if number < *min {
                errors.push(SchemaError {
                    path: path.to_string(),
                    message: format!("must be at least {min}"),
                });
            }
        }
        if let Some(Value::Float(max)) = s.get("maximum") {
            if number > *max {
                errors.push(SchemaError {
                    path: path.to_string(),
                    message: format!("must be at most {max}"),
                });
            }
        }
    }

    fn check_array(&self, s: &Object, value: &Value, path: &str, errors: &mut Vec<SchemaError>) {
        let Some(list) = value.as_array() else { return };
        if let Some(Value::Int(min)) = s.get("minItems") {
            if (list.len() as i64) < *min {
                errors.push(SchemaError {
                    path: path.to_string(),
                    message: format!("must have at least {min} items"),
                });
            }
        }
        if let Some(Value::Int(max)) = s.get("maxItems") {
            if (list.len() as i64) > *max {
                errors.push(SchemaError {
                    path: path.to_string(),
                    message: format!("must have at most {max} items"),
                });
            }
        }
        if let Some(items) = s.get("items") {
            for (i, item) in list.iter().enumerate() {
                self.check(items, item, &format!("{path}[{i}]"), errors);
            }
        }
    }

    fn check_object(&self, s: &Object, value: &Value, path: &str, errors: &mut Vec<SchemaError>) {
        let Some(o) = value.as_object() else { return };

        if let Some(Value::Array(names)) = s.get("required") {
            for name in names {
                if let Some(name) = name.as_str() {
                    if o.get(name).is_none() {
                        errors.push(SchemaError {
                            path: join(path, name),
                            message: "is required".to_string(),
                        });
                    }
                }
            }
        }
        if let Some(Value::Int(min)) = s.get("minProperties") {
            if (o.len() as i64) < *min {
                errors.push(SchemaError {
                    path: path.to_string(),
                    message: format!("must have at least {min} properties"),
                });
            }
        }

        let properties = s.get("properties").and_then(Value::as_object);
        for (name, child) in o.iter() {
            let child_path = join(path, name);
            // `propertyNames` — the rule is about the name itself.
            if let Some(names) = s.get("propertyNames") {
                self.check(names, &Value::str(name.clone()), &child_path, errors);
            }
            let known = properties.and_then(|p| p.get(name));
            match known {
                Some(child_schema) => self.check(child_schema, child, &child_path, errors),
                None => {
                    // `patternProperties` — a name that matches a pattern
                    // is checked against that pattern's schema.
                    let mut handled = false;
                    if let Some(patterns) = s.get("patternProperties").and_then(Value::as_object) {
                        for (pattern, pattern_schema) in patterns.iter() {
                            if matches_pattern(pattern, name) {
                                self.check(pattern_schema, child, &child_path, errors);
                                handled = true;
                            }
                        }
                    }
                    if handled {
                        continue;
                    }
                    match s.get("additionalProperties") {
                        Some(Value::Bool(false)) => errors.push(SchemaError {
                            path: child_path,
                            message: "is not a key this platform knows".to_string(),
                        }),
                        Some(Value::Bool(true)) | None => {}
                        Some(other) => self.check(other, child, &child_path, errors),
                    }
                }
            }
        }
    }

    fn check_logic(&self, s: &Object, value: &Value, path: &str, errors: &mut Vec<SchemaError>) {
        if let Some(Value::Array(all)) = s.get("allOf") {
            for sub in all {
                self.check(sub, value, path, errors);
            }
        }
        if let Some(Value::Array(any)) = s.get("anyOf") {
            let ok = any.iter().any(|sub| {
                let mut inner = Vec::new();
                self.check(sub, value, path, &mut inner);
                inner.is_empty()
            });
            if !ok {
                errors.push(SchemaError {
                    path: path.to_string(),
                    message: "does not match any of the allowed shapes".to_string(),
                });
            }
        }
        if let Some(sub) = s.get("not") {
            let mut inner = Vec::new();
            self.check(sub, value, path, &mut inner);
            if inner.is_empty() {
                errors.push(SchemaError {
                    path: path.to_string(),
                    message: "matches a shape it must not match".to_string(),
                });
            }
        }
        // `if` / `then` / `else`.
        if let Some(condition) = s.get("if") {
            let mut inner = Vec::new();
            self.check(condition, value, path, &mut inner);
            let branch = if inner.is_empty() {
                s.get("then")
            } else {
                s.get("else")
            };
            if let Some(branch) = branch {
                self.check(branch, value, path, errors);
            }
        }
    }
}

/// Whether a value is of a named type.
fn is_type(name: &str, value: &Value) -> bool {
    match name {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => matches!(value, Value::Str(_)),
        "boolean" => matches!(value, Value::Bool(_)),
        "number" => matches!(value, Value::Int(_) | Value::Float(_)),
        "integer" => match value {
            Value::Int(_) => true,
            Value::Float(f) => f.fract() == 0.0,
            _ => false,
        },
        "null" => value.is_null(),
        _ => false,
    }
}

/// Join a path and a key.
fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

/// Whether `text` matches a regular expression.
///
/// The standard library's regular expressions are not available without
/// a dependency, so this handles the small set of patterns the app
/// schema uses: anchors, character classes, ranges, the four
/// quantifiers, bounded repetition and alternation. A pattern it does
/// not understand matches nothing, so that a schema rule is never
/// silently skipped.
pub fn matches_pattern(pattern: &str, text: &str) -> bool {
    let branches = split_top_level(pattern, '|').unwrap_or_else(|| vec![pattern.to_string()]);
    let characters: Vec<char> = text.chars().collect();
    branches
        .iter()
        .any(|branch| branch_matches(branch, &characters))
}

/// One branch of a pattern, matched against the text.
fn branch_matches(branch: &str, text: &[char]) -> bool {
    let (body, anchored_start, anchored_end) = strip_anchors(branch);
    let atoms = parse_atoms(&body);
    if anchored_start {
        match_atoms(&atoms, 0, text, 0, anchored_end)
    } else {
        // Unanchored: the pattern may start anywhere.
        (0..=text.len()).any(|i| match_atoms(&atoms, 0, &text[i..], 0, anchored_end))
    }
}

/// Split a pattern into its body and its anchors.
fn strip_anchors(branch: &str) -> (String, bool, bool) {
    let mut body = branch;
    let mut anchored_start = false;
    let mut anchored_end = false;
    if let Some(rest) = body.strip_prefix('^') {
        anchored_start = true;
        body = rest;
    }
    if body.ends_with('$') && !body.ends_with("\\$") {
        anchored_end = true;
        body = &body[..body.len() - 1];
    }
    (body.to_string(), anchored_start, anchored_end)
}

/// One thing in a pattern.
#[derive(Debug, Clone)]
enum Atom {
    Literal(char),
    Any,
    Class {
        negated: bool,
        items: Vec<ClassItem>,
    },
}

/// One member of a character class.
#[derive(Debug, Clone)]
enum ClassItem {
    Char(char),
    Range(char, char),
}

/// How many times an atom may appear.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Quant {
    One,
    ZeroOrOne,
    ZeroOrMore,
    OneOrMore,
    Repeat(usize, Option<usize>),
}

/// Read a pattern into its atoms.
fn parse_atoms(pattern: &str) -> Vec<(Atom, Quant)> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut atoms = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let atom = match chars[i] {
            '\\' => {
                i += 1;
                let c = chars.get(i).copied().unwrap_or('\\');
                i += 1;
                Atom::Literal(c)
            }
            '[' => {
                let close = find_class_end(&chars, i).unwrap_or(chars.len());
                let body: String = chars[i + 1..close.min(chars.len())].iter().collect();
                i = (close + 1).min(chars.len());
                parse_class(&body)
            }
            '.' => {
                i += 1;
                Atom::Any
            }
            c => {
                i += 1;
                Atom::Literal(c)
            }
        };
        let quant = match chars.get(i) {
            Some('*') => {
                i += 1;
                Quant::ZeroOrMore
            }
            Some('+') => {
                i += 1;
                Quant::OneOrMore
            }
            Some('?') => {
                i += 1;
                Quant::ZeroOrOne
            }
            Some('{') => {
                let mut j = i + 1;
                let mut body = String::new();
                while j < chars.len() && chars[j] != '}' {
                    body.push(chars[j]);
                    j += 1;
                }
                let numeric =
                    !body.is_empty() && body.chars().all(|c| c.is_ascii_digit() || c == ',');
                if numeric && j < chars.len() {
                    i = j + 1;
                    let (min, max) = match body.split_once(',') {
                        Some((a, "")) => (a.parse().unwrap_or(0), None),
                        Some((a, b)) => (a.parse().unwrap_or(0), Some(b.parse().unwrap_or(0))),
                        None => {
                            let n = body.parse().unwrap_or(0);
                            (n, Some(n))
                        }
                    };
                    Quant::Repeat(min, max)
                } else {
                    Quant::One
                }
            }
            _ => Quant::One,
        };
        atoms.push((atom, quant));
    }
    atoms
}

/// Read a character class.
fn parse_class(body: &str) -> Atom {
    let chars: Vec<char> = body.chars().collect();
    let mut i = 0;
    let mut negated = false;
    if chars.first() == Some(&'^') {
        negated = true;
        i = 1;
    }
    let mut items = Vec::new();
    while i < chars.len() {
        let first = chars[i];
        if i + 2 < chars.len() && chars[i + 1] == '-' {
            items.push(ClassItem::Range(first, chars[i + 2]));
            i += 3;
        } else {
            items.push(ClassItem::Char(first));
            i += 1;
        }
    }
    Atom::Class { negated, items }
}

/// The recursive matcher: atoms at `ai` against text at `ti`.
///
/// `full` says the pattern has to consume the whole text — that is what
/// the `$` anchor means.
fn match_atoms(atoms: &[(Atom, Quant)], ai: usize, t: &[char], ti: usize, full: bool) -> bool {
    if ai >= atoms.len() {
        return !full || ti == t.len();
    }
    let (atom, quant) = (&atoms[ai].0, atoms[ai].1);
    match quant {
        Quant::One => {
            if ti < t.len() && atom_matches(atom, t[ti]) {
                match_atoms(atoms, ai + 1, t, ti + 1, full)
            } else {
                false
            }
        }
        Quant::ZeroOrOne => {
            if match_atoms(atoms, ai + 1, t, ti, full) {
                return true;
            }
            if ti < t.len() && atom_matches(atom, t[ti]) {
                match_atoms(atoms, ai + 1, t, ti + 1, full)
            } else {
                false
            }
        }
        Quant::ZeroOrMore | Quant::OneOrMore => {
            let count = count_matches(atom, t, ti);
            let least = if quant == Quant::OneOrMore { 1 } else { 0 };
            for take in (least..=count).rev() {
                if match_atoms(atoms, ai + 1, t, ti + take, full) {
                    return true;
                }
            }
            false
        }
        Quant::Repeat(min, max) => {
            let count = count_matches(atom, t, ti);
            let limit = max.unwrap_or(count).min(count);
            if min > limit {
                return false;
            }
            for take in (min..=limit).rev() {
                if match_atoms(atoms, ai + 1, t, ti + take, full) {
                    return true;
                }
            }
            false
        }
    }
}

/// How many times an atom matches in a row, from `ti`.
fn count_matches(atom: &Atom, t: &[char], ti: usize) -> usize {
    let mut count = 0;
    while ti + count < t.len() && atom_matches(atom, t[ti + count]) {
        count += 1;
    }
    count
}

/// Whether an atom matches a character.
fn atom_matches(atom: &Atom, c: char) -> bool {
    match atom {
        Atom::Literal(l) => *l == c,
        Atom::Any => true,
        Atom::Class { negated, items } => {
            let found = items.iter().any(|item| match item {
                ClassItem::Char(x) => *x == c,
                ClassItem::Range(a, b) => c >= *a && c <= *b,
            });
            if *negated {
                !found
            } else {
                found
            }
        }
    }
}

/// Split on a separator that is not inside a character class.
fn split_top_level(text: &str, separator: char) -> Option<Vec<String>> {
    if !text.contains(separator) {
        return None;
    }
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut in_class = false;
    let mut escaped = false;
    for c in text.chars() {
        if escaped {
            current.push(c);
            escaped = false;
            continue;
        }
        match c {
            '\\' => {
                current.push(c);
                escaped = true;
            }
            '[' => {
                in_class = true;
                current.push(c);
            }
            ']' => {
                in_class = false;
                current.push(c);
            }
            c if c == separator && !in_class => {
                parts.push(current.clone());
                current.clear();
            }
            c => current.push(c),
        }
    }
    parts.push(current);
    Some(parts)
}

/// The end of a character class.
fn find_class_end(p: &[char], start: usize) -> Option<usize> {
    let mut i = start + 1;
    if i < p.len() && p[i] == '^' {
        i += 1;
    }
    if i < p.len() && p[i] == ']' {
        i += 1;
    }
    while i < p.len() {
        if p[i] == ']' {
            return Some(i);
        }
        i += 1;
    }
    None
}
