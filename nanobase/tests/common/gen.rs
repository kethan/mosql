//! Generating app documents, so that the many combinations of engine, auth,
//! rules, tables, storage and secrets are covered without enumerating all
//! of them.
//!
//! The full cross-product of the factors below is astronomically large:
//! ten factors with five values each is ten million documents, and every
//! one of them would have to be written by hand for the enumeration to be
//! worth anything. What is worth having is **coverage** — every pair of
//! factor values appearing together at least once — because a bug that
//! needs three particular values to meet is far rarer than one that needs
//! two.
//!
//! So this is a **pairwise covering array**. It is built greedily: start
//! with one row per level of the first factor, then keep adding rows, each
//! time choosing the factor pair that is least covered and picking the
//! values that cover the most of what is left. For ten factors with five
//! values that is a few dozen rows rather than ten million, and it catches
//! every single-factor and every two-factor interaction.
//!
//! The generator is deliberately small and dependency-free — the crate
//! ships one binary and no test framework — so it is about a hundred and
//! fifty lines of plain Rust.

use std::collections::BTreeSet;

/// One factor: a name, and the values it may take.
#[derive(Debug, Clone)]
pub struct Factor {
    pub name: String,
    pub values: Vec<String>,
}

impl Factor {
    pub fn new(name: &str, values: &[&str]) -> Self {
        Factor {
            name: name.to_string(),
            values: values.iter().map(|v| v.to_string()).collect(),
        }
    }
}

/// A row of the covering array: one value per factor, in factor order.
pub type Row = Vec<String>;

/// The pair of factors a covered value-pair belongs to.
type PairKey = (usize, usize);

/// Build a covering array over `factors`.
///
/// The array is pairwise-covering: for every two factors, every pair of
/// their values appears together in at least one row. It is not
/// exhaustive — with ten factors of five values there are ten million
/// combinations and about thirty rows — but every two-factor interaction
/// is covered, and so is every single-factor one.
///
/// `limit` caps the number of rows. A covering array that is not complete
/// is still useful, and a small limit keeps a test run quick; the test
/// that checks the array is itself covering runs without a limit.
pub fn cover(factors: &[Factor], limit: usize) -> Vec<Row> {
    if factors.is_empty() {
        return Vec::new();
    }

    let mut covered: BTreeSet<(PairKey, String, String)> = BTreeSet::new();
    let mut rows: Vec<Row> = Vec::new();

    // One row per level of the first factor, so every value of the first
    // factor appears and every other factor is seen once.
    let levels = factors[0].values.len();
    for level in 0..levels {
        let mut row: Row = Vec::with_capacity(factors.len());
        row.push(factors[0].values[level].clone());
        for factor in &factors[1..] {
            row.push(factor.values[level % factor.values.len()].clone());
        }
        record(&mut covered, factors, &row);
        rows.push(row);
    }

    while rows.len() < limit {
        // The pair that is least covered is the one worth attacking.
        let Some((i, j)) = least_covered(factors, &covered) else {
            break; // every pair is covered
        };

        // The values of those two factors that are not yet paired.
        let Some((vi, vj)) = missing_pair(factors, &covered, i, j) else {
            break;
        };

        // Build the row around those two values. The other factors are
        // filled in one at a time, each choosing the value that makes the
        // most new pairs with the values already in the row. This is the
        // greedy step, and it is what keeps the array small.
        let mut row: Vec<Option<String>> = vec![None; factors.len()];
        row[i] = Some(vi);
        row[j] = Some(vj);
        for k in 0..factors.len() {
            if row[k].is_some() {
                continue;
            }
            let chosen = best_value(factors, &covered, k, &row);
            row[k] = Some(chosen);
        }
        let row: Row = row.into_iter().map(|v| v.unwrap_or_default()).collect();
        // A row that is already there covers nothing new, and the
        // space it takes is a space another row could use.
        if rows.contains(&row) {
            continue;
        }
        record(&mut covered, factors, &row);
        rows.push(row);
    }

    rows
}

/// Remember which pairs of values this row covers.
fn record(covered: &mut BTreeSet<(PairKey, String, String)>, factors: &[Factor], row: &[String]) {
    for i in 0..factors.len() {
        for j in (i + 1)..factors.len() {
            covered.insert(((i, j), row[i].clone(), row[j].clone()));
        }
    }
}

/// A covering array for one seed.
///
/// The seed shuffles the values of every factor before the array is
/// built, so that two seeds explore two different sets of combinations.
/// Each array is still pairwise covering on its own — the seed does not
/// weaken the coverage, it only changes which combinations appear, so
/// that twenty seeds are twenty looks at the same space rather than one
/// look repeated twenty times.
///
/// The factors' own order is their order of simplicity: the first value
/// of a factor is the simplest one, which is what the shrinker reaches
/// for.
pub fn seeded_cover(factors: &[Factor], seed: u64, limit: usize) -> Vec<Row> {
    let mut rng = Rng::new(seed);
    let mut shuffled: Vec<Factor> = Vec::with_capacity(factors.len());
    for factor in factors {
        let mut values = factor.values.clone();
        // A Fisher-Yates shuffle, so the order is a function of the seed
        // alone and the same on every machine.
        for i in (1..values.len()).rev() {
            let j = rng.below(i + 1);
            values.swap(i, j);
        }
        shuffled.push(Factor {
            name: factor.name.clone(),
            values,
        });
    }
    cover(&shuffled, limit)
}

/// The factor order, from simplest to most complex.
///
/// A factor's values are written simplest first, so the shrinker can
/// walk towards the beginning of the list.
pub fn simplicity(factor: &Factor) -> Vec<String> {
    factor.values.clone()
}

/// Shrink a failing case to the smallest one that still fails.
///
/// The result is a row that still breaks the property, with as few
/// factors at their complicated end as possible. It is not the smallest
/// possible row — that would need a search — but it is small enough to
/// read, and it is found the same way every time, so a failure always
/// shrinks to the same case.
///
/// `fails` is the property: given a row, does it break?
pub fn shrink<F>(factors: &[Factor], row: &[String], mut fails: F) -> Vec<String>
where
    F: FnMut(&[String]) -> bool,
{
    let mut current = row.to_vec();

    // One pass over the factors, each trying its simpler values. A
    // factor that is already at its simplest is left alone.
    for i in 0..factors.len() {
        let Some(position) = factors[i].values.iter().position(|v| *v == current[i]) else {
            continue;
        };
        for candidate in factors[i].values.iter().take(position) {
            let mut attempt = current.clone();
            attempt[i] = candidate.clone();
            if fails(&attempt) {
                current = attempt;
                break;
            }
        }
    }

    // A second pass, because a factor that could not be simplified
    // before another one was may be simplifiable now.
    for i in 0..factors.len() {
        let Some(position) = factors[i].values.iter().position(|v| *v == current[i]) else {
            continue;
        };
        for candidate in factors[i].values.iter().take(position) {
            let mut attempt = current.clone();
            attempt[i] = candidate.clone();
            if fails(&attempt) {
                current = attempt;
                break;
            }
        }
    }

    current
}

/// The factor pair with the most value-pairs still uncovered.
fn least_covered(
    factors: &[Factor],
    covered: &BTreeSet<(PairKey, String, String)>,
) -> Option<(usize, usize)> {
    let mut worst: Option<(usize, usize, usize)> = None;
    for i in 0..factors.len() {
        for j in (i + 1)..factors.len() {
            let total = factors[i].values.len() * factors[j].values.len();
            let have = covered
                .iter()
                .filter(|((p, q), _, _)| *p == i && *q == j)
                .count();
            let score = total.saturating_sub(have);
            if worst.is_none() || score > worst.unwrap().2 {
                worst = Some((i, j, score));
            }
        }
    }
    worst.and_then(|(i, j, score)| if score == 0 { None } else { Some((i, j)) })
}

/// A pair of values of factors `i` and `j` that no row covers yet.
fn missing_pair(
    factors: &[Factor],
    covered: &BTreeSet<(PairKey, String, String)>,
    i: usize,
    j: usize,
) -> Option<(String, String)> {
    for a in &factors[i].values {
        for b in &factors[j].values {
            let seen = covered
                .iter()
                .any(|((p, q), x, y)| *p == i && *q == j && x == a && y == b);
            if !seen {
                return Some((a.clone(), b.clone()));
            }
        }
    }
    None
}

/// The value of factor `k` that makes the most new pairs with the values
/// the row already has.
///
/// `row` holds the values chosen so far; `None` is a factor not yet
/// filled in.
fn best_value(
    factors: &[Factor],
    covered: &BTreeSet<(PairKey, String, String)>,
    k: usize,
    row: &[Option<String>],
) -> String {
    let mut best = factors[k].values[0].clone();
    let mut best_score = -1i64;

    for candidate in &factors[k].values {
        // How many pairs this value would add, against every factor
        // already filled in.
        let mut score = 0i64;
        for (m, other) in row.iter().enumerate() {
            if m == k {
                continue;
            }
            let Some(other) = other.as_ref() else {
                continue;
            };
            if !pair_is_covered(covered, k, m, candidate, other) {
                score += 1;
            }
        }
        if score > best_score {
            best_score = score;
            best = candidate.clone();
        }
    }
    best
}

/// Is the pair of values of factors `i` and `j` already covered?
fn pair_is_covered(
    covered: &BTreeSet<(PairKey, String, String)>,
    i: usize,
    j: usize,
    a: &str,
    b: &str,
) -> bool {
    let key = if i < j { (i, j) } else { (j, i) };
    let (x, y) = if i < j {
        (a.to_string(), b.to_string())
    } else {
        (b.to_string(), a.to_string())
    };
    covered.contains(&(key, x, y))
}

/// Every pair of values of two factors appears together at least once.
///
/// This is the property the array is supposed to have, and it is checked
/// against the array rather than assumed.
pub fn is_pairwise_covering(factors: &[Factor], rows: &[Row]) -> bool {
    let mut covered: BTreeSet<(PairKey, String, String)> = BTreeSet::new();
    for row in rows {
        if row.len() != factors.len() {
            return false;
        }
        for i in 0..factors.len() {
            for j in (i + 1)..factors.len() {
                covered.insert(((i, j), row[i].clone(), row[j].clone()));
            }
        }
    }
    for i in 0..factors.len() {
        for j in (i + 1)..factors.len() {
            for a in &factors[i].values {
                for b in &factors[j].values {
                    if !covered.contains(&((i, j), a.clone(), b.clone())) {
                        return false;
                    }
                }
            }
        }
    }
    true
}

/// How many pairs the array covers, out of how many there are.
pub fn coverage(factors: &[Factor], rows: &[Row]) -> (usize, usize) {
    let mut covered: BTreeSet<(PairKey, String, String)> = BTreeSet::new();
    for row in rows {
        if row.len() != factors.len() {
            continue;
        }
        for i in 0..factors.len() {
            for j in (i + 1)..factors.len() {
                covered.insert(((i, j), row[i].clone(), row[j].clone()));
            }
        }
    }
    let mut total = 0usize;
    for i in 0..factors.len() {
        for j in (i + 1)..factors.len() {
            total += factors[i].values.len() * factors[j].values.len();
        }
    }
    (covered.len(), total)
}

/// A tiny deterministic PRNG, so a failing seed reproduces exactly.
///
/// This is the xorshift64* — no dependency, no platform dependence, and
/// the same sequence on every machine.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        // A zero seed would stay zero, so it is mixed.
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A number in `0..n`.
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            return 0;
        }
        (self.next_u64() % n as u64) as usize
    }

    /// True with probability `percent`/100.
    pub fn chance(&mut self, percent: u64) -> bool {
        self.next_u64() % 100 < percent
    }

    /// Pick one of `choices`.
    pub fn pick<'a, T>(&mut self, choices: &'a [T]) -> &'a T {
        &choices[self.below(choices.len())]
    }
}

/// A stable hash of a string, for naming a generated case.
pub fn digest(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x1000_0000_01b3);
    }
    hash
}

/// The name of a case, from its factors — short, stable, readable.
pub fn case_name(factors: &[Factor], row: &[String]) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(factors.len());
    for (factor, value) in factors.iter().zip(row.iter()) {
        parts.push(format!("{}-{}", factor.name, value));
    }
    parts.join("_")
}

/// Every combination of the factors, for the small cases where the full
/// cross-product is affordable.
///
/// Six factors of four is four thousand, which is fine, and this is what
/// the exhaustive test uses.
pub fn full_product(factors: &[Factor]) -> Vec<Row> {
    let mut rows: Vec<Row> = vec![Vec::with_capacity(factors.len())];
    for factor in factors {
        let mut next = Vec::with_capacity(rows.len() * factor.values.len());
        for row in &rows {
            for value in &factor.values {
                let mut extended = row.clone();
                extended.push(value.clone());
                next.push(extended);
            }
        }
        rows = next;
    }
    rows
}

/// A map of factor name to the value this row chose.
pub fn as_map(factors: &[Factor], row: &[String]) -> std::collections::BTreeMap<String, String> {
    factors
        .iter()
        .zip(row.iter())
        .map(|(f, v)| (f.name.clone(), v.clone()))
        .collect()
}
