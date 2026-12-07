# Order Book

A limit order book in Rust with price-time priority matching, written with no external dependencies.

## Features

- **Limit orders**: they match against the opposite side while the price allows, and any remainder rests in the book.
- **Market orders**: they match at the best available prices, and any unfilled remainder is dropped.
- **Price-time priority**: the best price matches first, then the earliest order at the same price. Every trade executes at the resting (maker) order's price.
- **Cancellation** by order id.
- **Queries**: best bid and ask, spread, aggregated depth per price level, and volume at a given price.
- **Validation**: zero quantities, zero prices and unknown order ids are rejected with an `OrderError`.

### Design

| Component | Structure | Why |
|---|---|---|
| Each side of the book | `BTreeMap<Price, VecDeque<Order>>` | The map keeps price levels sorted. Each queue keeps the arrival order within its level. |
| Order lookup | `HashMap<OrderId, (Side, Price)>` | Finds an order's level for cancellation without scanning the whole book. |
| Prices | `u64` ticks (e.g. cents) | Integer prices avoid floating-point rounding errors. |

## Usage

Run the demo:

```bash
cargo run
```

Run the tests:

```bash
cargo test
```

## Benchmark

The latency benchmark lives in [`benches/latency.rs`](benches/latency.rs) and uses only the standard library. Run it with:

```bash
cargo bench
```

### Methodology

- **Initial book**: 1,000 price levels per side, with 5 orders of 10 units on each level (10,000 resting orders in total).
- **Measurement**: each operation is timed on its own with `std::time::Instant`, over 100,000 iterations. A warm-up phase runs first and its results are discarded.
- **Steady state**: after each measured operation, the book is restored outside the timed section, so every sample runs against a book of the same size.
  - A passive limit order is cancelled right after insertion.
  - The liquidity consumed by an aggressive order is added back at its original price.
- **Inputs**: sides, prices and quantities come from a seeded xorshift generator, so every run uses the same inputs.
- **Statistics**: mean, p50, p95, p99 and max latency, in nanoseconds.

| Operation | What is measured |
|---|---|
| Passive limit (insert) | A limit order at a random price that does not cross the spread. |
| Cancel | Cancelling the order that was just inserted. |
| Aggressive limit (match) | A limit order at the best opposite price, quantity 1–30 (up to 3 resting orders consumed). |
| Market order | A market order, quantity 1–30. |
| Best bid/ask + spread | `best_bid()`, `best_ask()` and `spread()`. |
| Depth (10 levels) | `depth(side, 10)` on a random side. |

### Results

Apple M5, rustc 1.100.1, `cargo bench` (release profile). All values are in nanoseconds.

| Operation | Mean | p50 | p95 | p99 | Max |
|---|---:|---:|---:|---:|---:|
| Passive limit (insert) | 46 | 42 | 83 | 84 | 96,000 |
| Cancel | 46 | 42 | 84 | 84 | 13,291 |
| Aggressive limit (match) | 294 | 292 | 542 | 625 | 16,834 |
| Market order | 295 | 292 | 542 | 625 | 10,834 |
| Best bid/ask + spread | 15 | 0 | 42 | 42 | 417 |
| Depth (10 levels) | 32 | 42 | 42 | 42 | 6,166 |

### Reading the results

- **Timer resolution**: on Apple Silicon the clock advances in steps of about 42 ns, which is why values such as 0, 42 and 84 appear. Figures for the fastest operations (queries, inserts and cancels) are close to that resolution and should be read as approximate.
- **Matching is the most expensive path**: an aggressive order allocates its list of trades and can consume several resting orders across one or more levels.
- **Max values are outliers**: spikes up to tens of microseconds come from the operating system (memory allocation, interrupts, scheduling), not from the book's algorithms. The p99 is the better indicator of worst-case behaviour.
- **Cancellation cost grows with level size**: cancelling scans the order's price level to remove it, so the cost increases with the number of orders that share a price. With 5 orders per level, this cost stays negligible.

Results vary between machines and runs. Run `cargo bench` to get figures for your own hardware.
