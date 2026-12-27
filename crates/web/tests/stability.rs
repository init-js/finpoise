use finpoise_finance::value_portfolio;
use finpoise_web::demo;
use rust_decimal::Decimal;

#[test]
fn synthetic_valuation_is_stable_and_uses_friday_quotes() {
    let data = demo().unwrap();
    let v = value_portfolio(
        &data.portfolio,
        &data.holdings,
        &data.market,
        data.valuation_on,
    )
    .unwrap();
    assert!(v.complete);
    assert_eq!(v.priced_total, Decimal::new(10000, 0));
    let us = v
        .positions
        .iter()
        .find(|p| p.instrument.ticker == "DEMO-US")
        .unwrap();
    assert_eq!(us.price.as_ref().unwrap().id, "us");
    assert_eq!(us.fx.as_ref().unwrap().id, "fx");
    assert_eq!(us.value, Some(Decimal::new(2800, 0)));
    let json = serde_json::to_string(&v).unwrap();
    let decoded = serde_json::from_str(&json).unwrap();
    assert_eq!(v, decoded);
}

#[test]
fn missing_quotes_are_explicit() {
    let mut data = demo().unwrap();
    data.market.prices.clear();
    let v = value_portfolio(
        &data.portfolio,
        &data.holdings,
        &data.market,
        data.valuation_on,
    )
    .unwrap();
    assert!(!v.complete);
    assert_eq!(v.priced_total, Decimal::new(4200, 0));
    assert_eq!(
        v.positions.iter().filter(|p| p.warning.is_some()).count(),
        2
    );
}

#[test]
fn provider_order_does_not_affect_result() {
    let mut data = demo().unwrap();
    let v = value_portfolio(
        &data.portfolio,
        &data.holdings,
        &data.market,
        data.valuation_on,
    )
    .unwrap();
    data.market.prices.reverse();
    data.market.rates.reverse();
    data.holdings.positions.reverse();
    assert_eq!(
        v,
        value_portfolio(
            &data.portfolio,
            &data.holdings,
            &data.market,
            data.valuation_on
        )
        .unwrap()
    );
}
