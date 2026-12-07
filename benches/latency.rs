//! Benchmark de latence de l'order book, sans dépendance externe.
//!
//! Lancer avec : `cargo bench`
//!
//! Le carnet est pré-rempli (1 000 niveaux de prix de chaque côté,
//! 5 ordres par niveau), puis chaque opération est chronométrée
//! individuellement sur `ITERATIONS` exécutions. On affiche la moyenne
//! et les percentiles p50 / p95 / p99 / max en nanosecondes.
//! Après chaque mesure, le carnet est remis dans un état comparable
//! (hors chronométrage) pour que toutes les mesures portent sur un carnet
//! de même taille.

use order_book::{OrderBook, Price, Side};
use std::hint::black_box;
use std::time::Instant;

const ITERATIONS: usize = 100_000;
const WARMUP: usize = 10_000;
const MID: Price = 10_000;
const LEVELS: Price = 1_000;
const ORDERS_PER_LEVEL: usize = 5;

/// Générateur pseudo-aléatoire minimal (xorshift64), reproductible.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.next() % (hi - lo)
    }
    fn side(&mut self) -> Side {
        if self.next() & 1 == 0 { Side::Buy } else { Side::Sell }
    }
}

/// Bids de MID-LEVELS à MID-1, asks de MID+1 à MID+LEVELS.
fn seeded_book() -> OrderBook {
    let mut ob = OrderBook::new();
    for i in 1..=LEVELS {
        for _ in 0..ORDERS_PER_LEVEL {
            ob.submit_limit(Side::Buy, MID - i, 10).unwrap();
            ob.submit_limit(Side::Sell, MID + i, 10).unwrap();
        }
    }
    ob
}

/// Prix aléatoire du côté `side`, qui ne croise pas le carnet.
fn passive_price(rng: &mut Rng, side: Side) -> Price {
    let offset = rng.range(1, LEVELS + 1);
    match side {
        Side::Buy => MID - offset,
        Side::Sell => MID + offset,
    }
}

struct Stats {
    name: &'static str,
    samples: Vec<u64>,
}

impl Stats {
    fn new(name: &'static str) -> Self {
        Self { name, samples: Vec::with_capacity(ITERATIONS) }
    }

    fn time<T>(&mut self, f: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        let out = black_box(f());
        self.samples.push(start.elapsed().as_nanos() as u64);
        out
    }

    fn report(&mut self) {
        self.samples.sort_unstable();
        let n = self.samples.len();
        let pct = |p: f64| self.samples[((n as f64 * p) as usize).min(n - 1)];
        let mean = self.samples.iter().sum::<u64>() as f64 / n as f64;
        println!(
            "{:<26} {:>9.0} {:>8} {:>8} {:>8} {:>10}",
            self.name,
            mean,
            pct(0.50),
            pct(0.95),
            pct(0.99),
            self.samples[n - 1]
        );
    }
}

fn bench_insert_and_cancel(rng: &mut Rng, insert: &mut Stats, cancel: &mut Stats, n: usize) {
    let mut ob = seeded_book();
    for _ in 0..n {
        let side = rng.side();
        let price = passive_price(rng, side);
        let id = insert.time(|| ob.submit_limit(side, price, 10).unwrap()).order_id;
        cancel.time(|| ob.cancel(id).unwrap());
    }
}

fn bench_crossing(rng: &mut Rng, limit: &mut Stats, market: &mut Stats, n: usize) {
    let mut ob = seeded_book();
    for i in 0..n {
        let side = rng.side();
        let qty = rng.range(1, 31); // jusqu'à 3 ordres consommés
        let result = if i % 2 == 0 {
            // Limite agressive : croise le meilleur prix opposé.
            let price = match side {
                Side::Buy => ob.best_ask().unwrap(),
                Side::Sell => ob.best_bid().unwrap(),
            };
            limit.time(|| ob.submit_limit(side, price, qty).unwrap())
        } else {
            market.time(|| ob.submit_market(side, qty).unwrap())
        };
        // Remise en état (non chronométrée) : on retire un éventuel reliquat
        // et on remet la liquidité consommée à son prix.
        if result.resting_qty > 0 {
            ob.cancel(result.order_id).unwrap();
        }
        for t in &result.trades {
            ob.submit_limit(side.opposite(), t.price, t.qty).unwrap();
        }
    }
}

fn bench_queries(rng: &mut Rng, top: &mut Stats, depth: &mut Stats, n: usize) {
    let ob = seeded_book();
    for _ in 0..n {
        top.time(|| (ob.best_bid(), ob.best_ask(), ob.spread()));
        let side = rng.side();
        depth.time(|| ob.depth(side, 10));
    }
}

fn main() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);

    // Échauffement (caches, allocateur, fréquence CPU), résultats ignorés.
    let s = || Stats::new("");
    bench_insert_and_cancel(&mut rng, &mut s(), &mut s(), WARMUP);
    bench_crossing(&mut rng, &mut s(), &mut s(), WARMUP);

    let mut insert = Stats::new("limit passif (insertion)");
    let mut cancel = Stats::new("annulation");
    let mut limit = Stats::new("limit agressif (match)");
    let mut market = Stats::new("ordre au marché");
    let mut top = Stats::new("best bid/ask + spread");
    let mut depth = Stats::new("profondeur 10 niveaux");

    bench_insert_and_cancel(&mut rng, &mut insert, &mut cancel, ITERATIONS);
    bench_crossing(&mut rng, &mut limit, &mut market, ITERATIONS * 2);
    bench_queries(&mut rng, &mut top, &mut depth, ITERATIONS);

    println!(
        "Carnet : {} niveaux x {} ordres par côté, {} itérations par opération\n",
        LEVELS, ORDERS_PER_LEVEL, ITERATIONS
    );
    println!(
        "{:<26} {:>9} {:>8} {:>8} {:>8} {:>10}",
        "opération (ns)", "moyenne", "p50", "p95", "p99", "max"
    );
    println!("{}", "-".repeat(74));
    for s in [&mut insert, &mut cancel, &mut limit, &mut market, &mut top, &mut depth] {
        s.report();
    }
}
