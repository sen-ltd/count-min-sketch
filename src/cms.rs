//! A Count-Min sketch: estimate how often each item appears in a stream using
//! a tiny, fixed amount of memory. No deps.
//!
//! Where a Bloom filter answers "is X in the set?", a Count-Min sketch answers
//! "how many times have I seen X?" — approximately, and always rounding UP:
//!
//!   * the estimate is NEVER below the true count (no underestimates, ever)
//!   * it may overestimate, by a bounded amount, with a probability you choose
//!
//! That one-sided error is the whole point: you trade a tunable overcount for a
//! fixed-size table of counters and O(d) updates, with NO stored keys.
//!
//! Two numbers govern its size:
//!
//!   ε  — the error factor: an estimate is off by at most ε·N (N = total count)
//!   δ  — the failure probability: the ε·N bound holds with probability ≥ 1-δ
//!
//! From those, the table dimensions are determined:
//!
//!   w = ceil(e / ε)        columns (counters per row)
//!   d = ceil(ln(1 / δ))    rows (one hash function each)
//!
//! Each item maps to one counter per row; `add` bumps all d of them, and
//! `estimate` returns the MINIMUM across rows. Collisions only ever add counts,
//! so the true value sits at or below every row's counter — the min is the
//! tightest upper bound the table can give.
//!
//! The other hinge is hashing: we need d independent hashes but compute only
//! TWO. By the Kirsch–Mitzenmacher result, g_i(x) = h1(x) + i·h2(x) behaves as
//! well as d independent hashes here. See `columns`.

use std::convert::TryInto;

#[derive(Debug, PartialEq)]
pub enum CmsError {
    BadFormat(String),
}

impl std::fmt::Display for CmsError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            CmsError::BadFormat(s) => write!(f, "not a count-min sketch file: {}", s),
        }
    }
}

pub struct CountMinSketch {
    pub w: usize,          // columns per row
    pub d: usize,          // rows (hash functions)
    pub total: u64,        // N: sum of all increments
    counters: Vec<u32>,    // d*w counters, row-major; saturating
}

impl CountMinSketch {
    /// Table dimensions (w, d) for a target error factor `epsilon` and failure
    /// probability `delta`: w = ceil(e/ε), d = ceil(ln(1/δ)).
    pub fn optimal_params(epsilon: f64, delta: f64) -> (usize, usize) {
        let eps = epsilon.clamp(f64::MIN_POSITIVE, 1.0);
        let del = delta.clamp(f64::MIN_POSITIVE, 1.0);
        let w = (std::f64::consts::E / eps).ceil().max(1.0) as usize;
        let d = (1.0 / del).ln().ceil().max(1.0) as usize;
        (w, d)
    }

    /// An empty sketch with exactly `w` columns and `d` rows.
    pub fn new(w: usize, d: usize) -> CountMinSketch {
        let w = w.max(1);
        let d = d.max(1);
        CountMinSketch { w, d, total: 0, counters: vec![0u32; w * d] }
    }

    /// An empty sketch sized for error factor `epsilon` at confidence `1-delta`.
    pub fn with_error(epsilon: f64, delta: f64) -> CountMinSketch {
        let (w, d) = Self::optimal_params(epsilon, delta);
        Self::new(w, d)
    }

    /// The column an item maps to in each of the d rows, via double hashing:
    /// g_i = h1 + i·h2  (mod w). h2 is forced odd so it never collapses to 0.
    fn columns(&self, item: &str) -> Vec<usize> {
        let b = item.as_bytes();
        let h1 = fnv1a_64(b);
        let h2 = djb2_64(b) | 1;
        let w = self.w as u64;
        (0..self.d)
            .map(|i| (h1.wrapping_add((i as u64).wrapping_mul(h2)) % w) as usize)
            .collect()
    }

    /// Add `count` occurrences of an item: bump its counter in every row
    /// (saturating at u32::MAX) and advance the running total N.
    pub fn add(&mut self, item: &str, count: u32) {
        for (row, col) in self.columns(item).into_iter().enumerate() {
            let c = &mut self.counters[row * self.w + col];
            *c = c.saturating_add(count);
        }
        self.total = self.total.saturating_add(count as u64);
    }

    /// Estimate an item's frequency: the minimum of its d row counters. This is
    /// never below the true count, and overshoots by at most ε·N w.h.p.
    pub fn estimate(&self, item: &str) -> u32 {
        self.columns(item)
            .into_iter()
            .enumerate()
            .map(|(row, col)| self.counters[row * self.w + col])
            .min()
            .unwrap_or(0)
    }

    /// The current additive error bound, ε·N, derived back from the width:
    /// ε = e/w, so the bound is (e/w)·total.
    pub fn error_bound(&self) -> f64 {
        (std::f64::consts::E / self.w as f64) * self.total as f64
    }

    /// Memory used by the counter table, in bytes (4 per counter).
    pub fn memory_bytes(&self) -> usize {
        self.counters.len() * std::mem::size_of::<u32>()
    }

    /// Merge another sketch of identical dimensions by summing counters
    /// element-wise (saturating). The result equals the sketch you'd have built
    /// from both streams combined — Count-Min sketches are linear.
    pub fn merge(&mut self, other: &CountMinSketch) -> Result<(), CmsError> {
        if self.w != other.w || self.d != other.d {
            return Err(CmsError::BadFormat(format!(
                "dimension mismatch: {}x{} vs {}x{}",
                self.d, self.w, other.d, other.w
            )));
        }
        for (a, b) in self.counters.iter_mut().zip(&other.counters) {
            *a = a.saturating_add(*b);
        }
        self.total = self.total.saturating_add(other.total);
        Ok(())
    }

    /// Serialize to a compact binary blob:
    /// "CMS1" | w:u64le | d:u64le | total:u64le | counters (u32le each).
    pub fn serialize(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(28 + self.counters.len() * 4);
        out.extend_from_slice(b"CMS1");
        out.extend_from_slice(&(self.w as u64).to_le_bytes());
        out.extend_from_slice(&(self.d as u64).to_le_bytes());
        out.extend_from_slice(&self.total.to_le_bytes());
        for c in &self.counters {
            out.extend_from_slice(&c.to_le_bytes());
        }
        out
    }

    /// Inverse of `serialize`.
    pub fn deserialize(data: &[u8]) -> Result<CountMinSketch, CmsError> {
        if data.len() < 28 || &data[0..4] != b"CMS1" {
            return Err(CmsError::BadFormat("bad magic or too short".into()));
        }
        let w = u64::from_le_bytes(data[4..12].try_into().unwrap()) as usize;
        let d = u64::from_le_bytes(data[12..20].try_into().unwrap()) as usize;
        let total = u64::from_le_bytes(data[20..28].try_into().unwrap());
        let body = &data[28..];
        if body.len() != w * d * 4 {
            return Err(CmsError::BadFormat("counter table length mismatch".into()));
        }
        let counters = body
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        Ok(CountMinSketch { w, d, total, counters })
    }
}

/// FNV-1a, 64-bit.
fn fnv1a_64(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in data {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// DJB2, widened to 64-bit. A second, independent-enough hash.
fn djb2_64(data: &[u8]) -> u64 {
    let mut h: u64 = 5381;
    for &b in data {
        h = (h << 5).wrapping_add(h).wrapping_add(b as u64); // h*33 + b
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optimal_params_match_formula() {
        // ε=0.001, δ=0.01 → w = ceil(e/0.001) = 2719, d = ceil(ln 100) = 5
        let (w, d) = CountMinSketch::optimal_params(0.001, 0.01);
        assert_eq!(w, 2719);
        assert_eq!(d, 5);
    }

    #[test]
    fn tighter_error_needs_more_columns() {
        let (w1, _) = CountMinSketch::optimal_params(0.01, 0.01);
        let (w2, _) = CountMinSketch::optimal_params(0.0001, 0.01);
        assert!(w2 > w1, "tighter ε must use more columns: {} vs {}", w2, w1);
    }

    #[test]
    fn higher_confidence_needs_more_rows() {
        let (_, d1) = CountMinSketch::optimal_params(0.001, 0.1);
        let (_, d2) = CountMinSketch::optimal_params(0.001, 0.0001);
        assert!(d2 > d1, "smaller δ must use more rows: {} vs {}", d2, d1);
    }

    #[test]
    fn d_columns_per_item() {
        let cms = CountMinSketch::new(1000, 5);
        let cols = cms.columns("hello");
        assert_eq!(cols.len(), 5);
        assert!(cols.iter().all(|&c| c < 1000));
    }

    #[test]
    fn counts_accumulate() {
        let mut cms = CountMinSketch::with_error(0.001, 0.01);
        for _ in 0..7 {
            cms.add("apple", 1);
        }
        cms.add("apple", 3);
        assert!(cms.estimate("apple") >= 10);
        assert_eq!(cms.total, 10);
    }

    #[test]
    fn never_underestimates() {
        // The defining guarantee: estimate >= true count for every item.
        let mut cms = CountMinSketch::with_error(0.01, 0.01);
        let mut truth = std::collections::HashMap::new();
        for i in 0..5000 {
            let key = format!("item-{}", i % 500); // 500 distinct, varied counts
            cms.add(&key, 1);
            *truth.entry(key).or_insert(0u32) += 1;
        }
        for (key, &true_count) in &truth {
            assert!(
                cms.estimate(key) >= true_count,
                "underestimate for {}: {} < {}",
                key,
                cms.estimate(key),
                true_count
            );
        }
    }

    #[test]
    fn overestimate_within_bound() {
        // Heavy hitters should be estimated very tightly; the total overshoot is
        // bounded by ε·N with probability ≥ 1-δ.
        let mut cms = CountMinSketch::with_error(0.001, 0.01);
        for _ in 0..10_000 {
            cms.add("hot", 1);
        }
        for i in 0..90_000 {
            cms.add(&format!("cold-{}", i), 1);
        }
        let est = cms.estimate("hot");
        let bound = cms.error_bound();
        assert!(est >= 10_000, "must not underestimate: {}", est);
        assert!(
            (est as f64) <= 10_000.0 + bound,
            "overestimate {} exceeds 10000 + ε·N ({:.0})",
            est,
            bound
        );
    }

    #[test]
    fn absent_item_estimates_low() {
        let mut cms = CountMinSketch::with_error(0.001, 0.01);
        for i in 0..1000 {
            cms.add(&format!("present-{}", i), 1);
        }
        // A never-added key may collide, but with this sizing should read ~0.
        assert!(cms.estimate("never-added-key") <= 2);
    }

    #[test]
    fn merge_equals_combined_stream() {
        let (w, d) = CountMinSketch::optimal_params(0.001, 0.01);
        let mut a = CountMinSketch::new(w, d);
        let mut b = CountMinSketch::new(w, d);
        let mut combined = CountMinSketch::new(w, d);
        for i in 0..3000 {
            let k = format!("a-{}", i % 100);
            a.add(&k, 1);
            combined.add(&k, 1);
        }
        for i in 0..3000 {
            let k = format!("b-{}", i % 100);
            b.add(&k, 1);
            combined.add(&k, 1);
        }
        a.merge(&b).unwrap();
        assert_eq!(a.total, combined.total);
        for i in 0..100 {
            assert_eq!(a.estimate(&format!("a-{}", i)), combined.estimate(&format!("a-{}", i)));
            assert_eq!(a.estimate(&format!("b-{}", i)), combined.estimate(&format!("b-{}", i)));
        }
    }

    #[test]
    fn merge_dimension_mismatch() {
        let mut a = CountMinSketch::new(100, 4);
        let b = CountMinSketch::new(200, 4);
        assert!(matches!(a.merge(&b), Err(CmsError::BadFormat(_))));
    }

    #[test]
    fn round_trip_serialization() {
        let mut cms = CountMinSketch::with_error(0.01, 0.05);
        for w in ["one", "two", "two", "three", "three", "three"] {
            cms.add(w, 1);
        }
        let blob = cms.serialize();
        let restored = CountMinSketch::deserialize(&blob).unwrap();
        assert_eq!(restored.w, cms.w);
        assert_eq!(restored.d, cms.d);
        assert_eq!(restored.total, cms.total);
        assert_eq!(restored.estimate("three"), cms.estimate("three"));
    }

    #[test]
    fn deserialize_rejects_garbage() {
        assert!(matches!(CountMinSketch::deserialize(b"nope"), Err(CmsError::BadFormat(_))));
        assert!(matches!(CountMinSketch::deserialize(b"CMS1short"), Err(CmsError::BadFormat(_))));
    }
}
