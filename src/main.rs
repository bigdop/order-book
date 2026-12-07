use order_book::{OrderBook, Side, SubmitResult};

fn report(label: &str, r: &SubmitResult) {
    println!("> {label} -> ordre #{}", r.order_id);
    for t in &r.trades {
        println!(
            "    trade : {} @ {} (maker #{}, taker #{})",
            t.qty, t.price, t.maker_id, t.taker_id
        );
    }
    println!(
        "    exécuté {}, au carnet {}, abandonné {}",
        r.filled_qty, r.resting_qty, r.cancelled_qty
    );
}

fn main() {
    let mut ob = OrderBook::new();

    // Construction du carnet
    for (side, price, qty) in [
        (Side::Buy, 99, 10),
        (Side::Buy, 98, 15),
        (Side::Buy, 97, 20),
        (Side::Sell, 101, 8),
        (Side::Sell, 102, 12),
        (Side::Sell, 103, 25),
    ] {
        ob.submit_limit(side, price, qty).expect("ordre valide");
    }
    println!("Carnet initial :\n{ob}");
    println!(
        "best bid = {:?}, best ask = {:?}, spread = {:?}\n",
        ob.best_bid(),
        ob.best_ask(),
        ob.spread()
    );

    // Achat limite qui traverse le spread et balaie deux niveaux
    let r = ob.submit_limit(Side::Buy, 102, 15).unwrap();
    report("BUY LIMIT 15 @ 102", &r);

    // Vente au marché
    let r = ob.submit_market(Side::Sell, 30).unwrap();
    report("SELL MARKET 30", &r);

    // Ordre puis annulation
    let r = ob.submit_limit(Side::Sell, 100, 5).unwrap();
    report("SELL LIMIT 5 @ 100", &r);
    let cancelled = ob.cancel(r.order_id).unwrap();
    println!("> CANCEL #{} ({} restants annulés)", cancelled.id, cancelled.qty);

    // Erreur
    if let Err(e) = ob.cancel(999) {
        println!("> CANCEL #999 -> erreur : {e}");
    }

    println!("\nCarnet final :\n{ob}");
}
