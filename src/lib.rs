//! Carnet d'ordres (limit order book) avec appariement prix/temps.
//!
//! - Les prix sont des entiers en *ticks* (par ex. des centimes) pour éviter
//!   les erreurs d'arrondi des flottants.
//! - Chaque côté du carnet est une `BTreeMap<Price, VecDeque<Order>>` :
//!   la map trie les niveaux de prix, la file conserve l'ordre d'arrivée
//!   (priorité temporelle) à l'intérieur d'un niveau.
//! - Un index `OrderId -> (Side, Price)` permet de retrouver un ordre
//!   pour l'annuler sans parcourir tout le carnet.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt;

pub type OrderId = u64;
pub type Price = u64;
pub type Qty = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Buy,
    Sell,
}

impl Side {
    pub fn opposite(self) -> Side {
        match self {
            Side::Buy => Side::Sell,
            Side::Sell => Side::Buy,
        }
    }
}

/// Un ordre au repos dans le carnet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub id: OrderId,
    pub side: Side,
    pub price: Price,
    /// Quantité restante (non exécutée).
    pub qty: Qty,
}

/// Une transaction issue de la rencontre d'un ordre entrant (taker)
/// et d'un ordre au repos (maker). Elle s'exécute au prix du maker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trade {
    pub maker_id: OrderId,
    pub taker_id: OrderId,
    pub taker_side: Side,
    pub price: Price,
    pub qty: Qty,
}

/// Résultat de la soumission d'un ordre.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmitResult {
    pub order_id: OrderId,
    pub trades: Vec<Trade>,
    pub filled_qty: Qty,
    /// Quantité placée dans le carnet (toujours 0 pour un ordre au marché).
    pub resting_qty: Qty,
    /// Quantité abandonnée faute de liquidité (ordre au marché uniquement).
    pub cancelled_qty: Qty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrderError {
    ZeroQuantity,
    ZeroPrice,
    UnknownOrder(OrderId),
}

impl fmt::Display for OrderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OrderError::ZeroQuantity => write!(f, "la quantité doit être > 0"),
            OrderError::ZeroPrice => write!(f, "le prix doit être > 0"),
            OrderError::UnknownOrder(id) => write!(f, "ordre #{id} introuvable dans le carnet"),
        }
    }
}

impl std::error::Error for OrderError {}

#[derive(Debug, Default)]
pub struct OrderBook {
    bids: BTreeMap<Price, VecDeque<Order>>,
    asks: BTreeMap<Price, VecDeque<Order>>,
    index: HashMap<OrderId, (Side, Price)>,
    next_id: OrderId,
}

impl OrderBook {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            ..Default::default()
        }
    }

    /// Ordre à cours limité : s'exécute contre le carnet tant que le prix
    /// le permet, puis le reliquat est placé dans le carnet.
    pub fn submit_limit(
        &mut self,
        side: Side,
        price: Price,
        qty: Qty,
    ) -> Result<SubmitResult, OrderError> {
        if qty == 0 {
            return Err(OrderError::ZeroQuantity);
        }
        if price == 0 {
            return Err(OrderError::ZeroPrice);
        }
        let id = self.alloc_id();
        let (trades, remaining) = self.match_order(id, side, qty, Some(price));

        if remaining > 0 {
            self.side_mut(side)
                .entry(price)
                .or_default()
                .push_back(Order { id, side, price, qty: remaining });
            self.index.insert(id, (side, price));
        }

        Ok(SubmitResult {
            order_id: id,
            filled_qty: qty - remaining,
            trades,
            resting_qty: remaining,
            cancelled_qty: 0,
        })
    }

    /// Ordre au marché : s'exécute au meilleur prix disponible ;
    /// le reliquat non exécutable est abandonné (jamais placé dans le carnet).
    pub fn submit_market(&mut self, side: Side, qty: Qty) -> Result<SubmitResult, OrderError> {
        if qty == 0 {
            return Err(OrderError::ZeroQuantity);
        }
        let id = self.alloc_id();
        let (trades, remaining) = self.match_order(id, side, qty, None);
        Ok(SubmitResult {
            order_id: id,
            filled_qty: qty - remaining,
            trades,
            resting_qty: 0,
            cancelled_qty: remaining,
        })
    }

    /// Annule un ordre au repos et le renvoie.
    pub fn cancel(&mut self, id: OrderId) -> Result<Order, OrderError> {
        let (side, price) = self.index.remove(&id).ok_or(OrderError::UnknownOrder(id))?;
        let book = self.side_mut(side);
        let level = book.get_mut(&price).expect("index désynchronisé : niveau absent");
        let pos = level
            .iter()
            .position(|o| o.id == id)
            .expect("index désynchronisé : ordre absent du niveau");
        let order = level.remove(pos).expect("position valide");
        if level.is_empty() {
            book.remove(&price);
        }
        Ok(order)
    }

    pub fn best_bid(&self) -> Option<Price> {
        self.bids.keys().next_back().copied()
    }

    pub fn best_ask(&self) -> Option<Price> {
        self.asks.keys().next().copied()
    }

    pub fn spread(&self) -> Option<Price> {
        Some(self.best_ask()? - self.best_bid()?)
    }

    /// Quantité totale au repos à un prix donné.
    pub fn volume_at(&self, side: Side, price: Price) -> Qty {
        self.side(side)
            .get(&price)
            .map_or(0, |level| level.iter().map(|o| o.qty).sum())
    }

    /// Les `levels` meilleurs niveaux d'un côté, du meilleur au moins bon,
    /// sous forme (prix, quantité agrégée).
    pub fn depth(&self, side: Side, levels: usize) -> Vec<(Price, Qty)> {
        let aggregate = |(&p, level): (&Price, &VecDeque<Order>)| {
            (p, level.iter().map(|o| o.qty).sum())
        };
        match side {
            Side::Buy => self.bids.iter().rev().take(levels).map(aggregate).collect(),
            Side::Sell => self.asks.iter().take(levels).map(aggregate).collect(),
        }
    }

    pub fn get(&self, id: OrderId) -> Option<&Order> {
        let &(side, price) = self.index.get(&id)?;
        self.side(side).get(&price)?.iter().find(|o| o.id == id)
    }

    /// Nombre d'ordres au repos.
    pub fn len(&self) -> usize {
        self.index.len()
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    // --- interne -----------------------------------------------------------

    fn alloc_id(&mut self) -> OrderId {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn side(&self, side: Side) -> &BTreeMap<Price, VecDeque<Order>> {
        match side {
            Side::Buy => &self.bids,
            Side::Sell => &self.asks,
        }
    }

    fn side_mut(&mut self, side: Side) -> &mut BTreeMap<Price, VecDeque<Order>> {
        match side {
            Side::Buy => &mut self.bids,
            Side::Sell => &mut self.asks,
        }
    }

    /// Exécute un ordre entrant contre le côté opposé.
    /// `limit = None` signifie ordre au marché (aucune limite de prix).
    /// Renvoie les transactions et la quantité restante.
    fn match_order(
        &mut self,
        taker_id: OrderId,
        side: Side,
        mut remaining: Qty,
        limit: Option<Price>,
    ) -> (Vec<Trade>, Qty) {
        let mut trades = Vec::new();
        let (book, index) = match side.opposite() {
            Side::Buy => (&mut self.bids, &mut self.index),
            Side::Sell => (&mut self.asks, &mut self.index),
        };

        while remaining > 0 {
            // Meilleur prix du côté opposé : plus haut bid ou plus bas ask.
            let best = match side {
                Side::Buy => book.keys().next().copied(),
                Side::Sell => book.keys().next_back().copied(),
            };
            let Some(best) = best else { break };

            let crosses = match (side, limit) {
                (_, None) => true,
                (Side::Buy, Some(l)) => best <= l,
                (Side::Sell, Some(l)) => best >= l,
            };
            if !crosses {
                break;
            }

            let level = book.get_mut(&best).expect("niveau existant");
            while remaining > 0 {
                let Some(maker) = level.front_mut() else { break };
                let fill = remaining.min(maker.qty);
                maker.qty -= fill;
                remaining -= fill;
                trades.push(Trade {
                    maker_id: maker.id,
                    taker_id,
                    taker_side: side,
                    price: best,
                    qty: fill,
                });
                if maker.qty == 0 {
                    let done = level.pop_front().expect("front existant");
                    index.remove(&done.id);
                }
            }
            if level.is_empty() {
                book.remove(&best);
            }
        }

        (trades, remaining)
    }
}

impl fmt::Display for OrderBook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{:>10} | {:>8}", "PRIX", "QTÉ")?;
        writeln!(f, "-----------+---------")?;
        for (price, qty) in self.depth(Side::Sell, usize::MAX).into_iter().rev() {
            writeln!(f, "{:>10} | {:>8}  ask", price, qty)?;
        }
        writeln!(f, "-----------+---------")?;
        for (price, qty) in self.depth(Side::Buy, usize::MAX) {
            writeln!(f, "{:>10} | {:>8}  bid", price, qty)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_order_rests_when_no_cross() {
        let mut ob = OrderBook::new();
        let r = ob.submit_limit(Side::Buy, 100, 10).unwrap();
        assert!(r.trades.is_empty());
        assert_eq!(r.resting_qty, 10);
        assert_eq!(ob.best_bid(), Some(100));
        assert_eq!(ob.best_ask(), None);
        assert_eq!(ob.len(), 1);
    }

    #[test]
    fn full_match_empties_book() {
        let mut ob = OrderBook::new();
        let s = ob.submit_limit(Side::Sell, 100, 10).unwrap();
        let b = ob.submit_limit(Side::Buy, 100, 10).unwrap();
        assert_eq!(
            b.trades,
            vec![Trade { maker_id: s.order_id, taker_id: b.order_id, taker_side: Side::Buy, price: 100, qty: 10 }]
        );
        assert_eq!(b.resting_qty, 0);
        assert!(ob.is_empty());
        assert_eq!(ob.best_ask(), None);
    }

    #[test]
    fn partial_fill_rests_remainder() {
        let mut ob = OrderBook::new();
        ob.submit_limit(Side::Sell, 100, 4).unwrap();
        let b = ob.submit_limit(Side::Buy, 101, 10).unwrap();
        assert_eq!(b.filled_qty, 4);
        assert_eq!(b.resting_qty, 6);
        assert_eq!(ob.best_bid(), Some(101));
        assert_eq!(ob.volume_at(Side::Buy, 101), 6);
    }

    #[test]
    fn trades_execute_at_maker_price() {
        let mut ob = OrderBook::new();
        ob.submit_limit(Side::Sell, 100, 5).unwrap();
        let b = ob.submit_limit(Side::Buy, 105, 5).unwrap();
        assert_eq!(b.trades[0].price, 100);
    }

    #[test]
    fn time_priority_within_level() {
        let mut ob = OrderBook::new();
        let first = ob.submit_limit(Side::Sell, 100, 5).unwrap().order_id;
        let second = ob.submit_limit(Side::Sell, 100, 5).unwrap().order_id;
        let b = ob.submit_limit(Side::Buy, 100, 7).unwrap();
        assert_eq!(b.trades.len(), 2);
        assert_eq!((b.trades[0].maker_id, b.trades[0].qty), (first, 5));
        assert_eq!((b.trades[1].maker_id, b.trades[1].qty), (second, 2));
        assert_eq!(ob.get(second).unwrap().qty, 3);
        assert!(ob.get(first).is_none());
    }

    #[test]
    fn price_priority_sweeps_levels_in_order() {
        let mut ob = OrderBook::new();
        ob.submit_limit(Side::Buy, 98, 5).unwrap();
        ob.submit_limit(Side::Buy, 100, 5).unwrap();
        ob.submit_limit(Side::Buy, 99, 5).unwrap();
        let s = ob.submit_limit(Side::Sell, 99, 12).unwrap();
        let prices: Vec<_> = s.trades.iter().map(|t| (t.price, t.qty)).collect();
        assert_eq!(prices, vec![(100, 5), (99, 5)]);
        assert_eq!(s.resting_qty, 2);
        assert_eq!(ob.best_ask(), Some(99));
        assert_eq!(ob.best_bid(), Some(98));
    }

    #[test]
    fn market_order_drops_unfilled_remainder() {
        let mut ob = OrderBook::new();
        ob.submit_limit(Side::Sell, 100, 3).unwrap();
        ob.submit_limit(Side::Sell, 102, 3).unwrap();
        let m = ob.submit_market(Side::Buy, 10).unwrap();
        assert_eq!(m.filled_qty, 6);
        assert_eq!(m.cancelled_qty, 4);
        assert_eq!(m.resting_qty, 0);
        assert!(ob.is_empty());
    }

    #[test]
    fn market_order_on_empty_book() {
        let mut ob = OrderBook::new();
        let m = ob.submit_market(Side::Sell, 5).unwrap();
        assert!(m.trades.is_empty());
        assert_eq!(m.cancelled_qty, 5);
    }

    #[test]
    fn cancel_removes_order_and_empty_level() {
        let mut ob = OrderBook::new();
        let id = ob.submit_limit(Side::Buy, 100, 10).unwrap().order_id;
        let o = ob.cancel(id).unwrap();
        assert_eq!(o.qty, 10);
        assert!(ob.is_empty());
        assert_eq!(ob.best_bid(), None);
        assert_eq!(ob.cancel(id), Err(OrderError::UnknownOrder(id)));
    }

    #[test]
    fn cancel_keeps_other_orders_in_level() {
        let mut ob = OrderBook::new();
        let a = ob.submit_limit(Side::Sell, 100, 1).unwrap().order_id;
        let b = ob.submit_limit(Side::Sell, 100, 2).unwrap().order_id;
        let c = ob.submit_limit(Side::Sell, 100, 3).unwrap().order_id;
        ob.cancel(b).unwrap();
        assert_eq!(ob.volume_at(Side::Sell, 100), 4);
        let t = ob.submit_market(Side::Buy, 4).unwrap().trades;
        assert_eq!(t.iter().map(|t| t.maker_id).collect::<Vec<_>>(), vec![a, c]);
    }

    #[test]
    fn cannot_cancel_filled_order() {
        let mut ob = OrderBook::new();
        let id = ob.submit_limit(Side::Sell, 100, 5).unwrap().order_id;
        ob.submit_market(Side::Buy, 5).unwrap();
        assert_eq!(ob.cancel(id), Err(OrderError::UnknownOrder(id)));
    }

    #[test]
    fn depth_and_spread() {
        let mut ob = OrderBook::new();
        ob.submit_limit(Side::Buy, 99, 5).unwrap();
        ob.submit_limit(Side::Buy, 99, 5).unwrap();
        ob.submit_limit(Side::Buy, 97, 1).unwrap();
        ob.submit_limit(Side::Sell, 101, 2).unwrap();
        ob.submit_limit(Side::Sell, 103, 4).unwrap();
        assert_eq!(ob.depth(Side::Buy, 5), vec![(99, 10), (97, 1)]);
        assert_eq!(ob.depth(Side::Sell, 1), vec![(101, 2)]);
        assert_eq!(ob.spread(), Some(2));
    }

    #[test]
    fn rejects_invalid_orders() {
        let mut ob = OrderBook::new();
        assert_eq!(ob.submit_limit(Side::Buy, 100, 0), Err(OrderError::ZeroQuantity));
        assert_eq!(ob.submit_limit(Side::Buy, 0, 10), Err(OrderError::ZeroPrice));
        assert_eq!(ob.submit_market(Side::Buy, 0), Err(OrderError::ZeroQuantity));
    }
}
