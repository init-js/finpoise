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

#[test]
fn allocations_reconcile_even_when_fx_is_missing() {
    let mut data = demo().unwrap();
    for missing_fx in [false, true] {
        if missing_fx {
            data.market.rates.clear();
        }
        let v = value_portfolio(
            &data.portfolio,
            &data.holdings,
            &data.market,
            data.valuation_on,
        )
        .unwrap();
        let b = &v.breakdowns;
        for groups in [
            &b.account,
            &b.class,
            &b.instrument,
            &b.provider,
            &b.currency,
        ] {
            assert_eq!(
                groups.iter().map(|g| g.priced_total).sum::<Decimal>(),
                v.priced_total
            );
            assert_eq!(
                groups.iter().map(|g| g.unpriced).sum::<usize>(),
                if missing_fx { 2 } else { 0 }
            );
        }
        let usd = b.currency.iter().find(|g| g.id == "USD").unwrap();
        let account = b.account.iter().find(|g| g.id == "a2").unwrap();
        assert_eq!(
            usd.priced_total,
            if missing_fx {
                Decimal::ZERO
            } else {
                Decimal::from(3500)
            }
        );
        assert_eq!(account.priced_total, usd.priced_total);
        assert_eq!(account.unpriced, if missing_fx { 2 } else { 0 });
    }
}

proptest::proptest! {
    #[test]
    fn moving_shares_between_brokers_preserves_valuation(hundredths in 1i64..1000) {
        let mut data = demo().unwrap();
        let positions = &mut data.holdings.positions;
        let original = positions.iter_mut().find(|p| p.ticker == "DEMO-US").unwrap();
        let mut moved = original.clone();
        moved.account_id = "a1".into();
        moved.quantity = Decimal::new(hundredths, 2);
        original.quantity -= moved.quantity;
        positions.push(moved);

        let v = value_portfolio(&data.portfolio, &data.holdings, &data.market, data.valuation_on).unwrap();
        assert!(v.complete);
        assert_eq!(v.priced_total, Decimal::from(10_000));
        let shares: Vec<_> = v.positions.iter().filter(|p| p.instrument.ticker == "DEMO-US").collect();
        assert_eq!(shares.len(), 2);
        assert_ne!(shares[0].account.provider, shares[1].account.provider);
        let cash = v.positions.iter().find(|p| p.instrument.ticker == "USD").unwrap();
        assert_eq!(cash.fx.as_ref().unwrap().id, "fx");
        for holding in shares {
            assert_eq!(holding.price.as_ref().unwrap().id, "us");
            assert_eq!(holding.fx, cash.fx);
            assert_eq!(holding.value, Some(holding.position.quantity * Decimal::from(280)));
        }
    }
}
