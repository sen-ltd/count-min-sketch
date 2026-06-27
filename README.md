# count-min-sketch (`cms`)

A **Count-Min sketch** on the command line — Rust, estimate how often each item
appears in a stream using a fixed-size table of counters, sized `(w, d)` from a
target error and confidence, **d counters per item from just two hashes** via
double hashing, **one-sided error** (it never underestimates), and **mergeable**
sketches. Single `clap` dependency, hand-rolled everything else.

```
$ cms new -e 0.0005 -d 0.01
created .cms  ε=0.0005  δ=0.01  w=5437  d=5  table=27185 counters (106 KiB)

$ cms add --from access.log
added 144000 occurrences  total N=144000  w=5437  d=5  error bound ε·N≈72

$ cms query / /login /api/search /favicon.ico /never-requested
/                 40002      (exact 40000)
/login            18002      (exact 18000)
/api/search       12005      (exact 12000)
/favicon.ico      9001       (exact  9000)
/never-requested  3          (exact     0)
```

## Run

No live demo — it's a CLI.

```sh
cargo test
cargo run -- new -e 0.0005 -d 0.01
cargo run -- add --from examples/access.log
cargo run -- query / /login /api/search
cargo run -- info
```

Or via Docker (static Alpine binary, non-root):

```sh
docker build -t cms .
docker run --rm -v "$PWD":/data cms add a a b
docker run --rm -v "$PWD":/data cms query a b
```

## What a Count-Min sketch is

Where a Bloom filter answers "is X in the set?", a Count-Min sketch answers
**"how many times have I seen X?"** — approximately, and always rounding *up*:

- the estimate is **never below** the true count. No underestimates, ever.
- it may **overestimate**, by a bounded amount, with a probability you choose.

In exchange you get a fixed-size table of counters, O(d) updates, and **no
stored keys**. That one-sided error — an honest *floor*, a hedged *ceiling* — is
the whole design. It's what you want for "top URLs", "heavy-hitter IPs", or
"trending queries" over a stream too big to keep exact counts for.

## The hinge 1: sizing from a target error and confidence

You don't pick the table width `w` and depth `d` by feel. Given an error factor
`ε` and a failure probability `δ`, they're determined:

```rust
pub fn optimal_params(epsilon: f64, delta: f64) -> (usize, usize) {
    let w = (std::f64::consts::E / epsilon).ceil();   // columns
    let d = (1.0 / delta).ln().ceil();                // rows
    (w as usize, d as usize)
}
```

The guarantee they buy: an estimate overshoots the true count by at most `ε·N`
(where `N` is the total of all counts) **with probability ≥ 1−δ**. A test pins
the exact dimensions so a refactor can't silently drift the math:

```rust
#[test]
fn optimal_params_match_formula() {
    // ε=0.001, δ=0.01 → w = ceil(e/0.001) = 2719, d = ceil(ln 100) = 5
    let (w, d) = CountMinSketch::optimal_params(0.001, 0.01);
    assert_eq!(w, 2719);
    assert_eq!(d, 5);
}
```

## The hinge 2: d counters from two hashes (Kirsch–Mitzenmacher)

Each item needs one column per row, i.e. `d` independent hashes. Computing five
independent hashes per item would be wasteful — and unnecessary. Two base hashes
are enough:

```rust
fn columns(&self, item: &str) -> Vec<usize> {
    let h1 = fnv1a_64(item.as_bytes());
    let h2 = djb2_64(item.as_bytes()) | 1; // force odd so it never collapses
    (0..self.d)
        .map(|i| (h1.wrapping_add((i as u64).wrapping_mul(h2)) % self.w as u64) as usize)
        .collect()
}
```

Two cheap hashes (FNV-1a and DJB2), `d` columns. `h2` is forced odd so the step
never degenerates to stamping the same column in every row.

## The hinge 3: take the minimum — and why it can't underestimate

`add` bumps the item's counter in every row. Collisions from other items only
ever *add* to a counter, so the true count sits at or below every row's value.
`estimate` returns the **minimum** across rows — the tightest upper bound the
table can offer:

```rust
pub fn estimate(&self, item: &str) -> u32 {
    self.columns(item).into_iter().enumerate()
        .map(|(row, col)| self.counters[row * self.w + col])
        .min().unwrap_or(0)
}
```

This is a property, not a hope, and it's tested directly: insert 5000 items with
known true counts and assert `estimate ≥ true` for every one
(`never_underestimates`). A second test (`overestimate_within_bound`) confirms a
heavy hitter among 100k items is estimated within the `ε·N` envelope.

## The signature property: merge

Count-Min sketches are linear — two sketches of identical dimensions union by
summing counters element-wise:

```rust
pub fn merge(&mut self, other: &CountMinSketch) -> Result<(), CmsError> { /* a[i] += b[i] */ }
```

The result is *exactly* the sketch you'd have built from both streams combined,
so per-shard or per-day counts merge with no loss. `merge_equals_combined_stream`
pins this: merging two sketches reproduces the combined sketch's estimates.

## Persistence

State is a compact binary blob — `"CMS1" | w | d | total | counters` — written
hand-rolled, no serde:

```
src/cms.rs  — sketch: sizing, double hashing, estimate, merge, (de)serialize (12 tests)
src/main.rs — clap CLI: new / add / query / merge / info, file or stdin
```

## License

MIT

<!-- sen-publish:links -->
## Links

- 📝 記事: https://qiita.com/sen-ltd/items/5bd615f8a27c2104a991
- 📝 dev.to: https://dev.to/sendotltd/building-a-count-min-sketch-cli-in-rust-sizing-from-a-target-error-d-counters-from-two-hashes-39ol
<!-- /sen-publish:links -->
