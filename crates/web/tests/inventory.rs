use finpoise_web::{
    demo,
    inventory::{Action, Edit, Inventory},
};
use proptest::prelude::*;
use rust_decimal::Decimal;

fn set(account: &str, ticker: &str, amount: &str) -> Action {
    Action::Set {
        account_id: account.into(),
        ticker: ticker.into(),
        quantity: amount.into(),
    }
}

#[test]
fn copy_from_latest_includes_empty_accounts_and_mixed_holdings() {
    let data = demo().unwrap();
    let date = data.valuation_on.succ_opt().unwrap();
    let mut book = Inventory::new(data);
    let mut change = |revision, index, action| {
        book.edit(Edit {
            revision,
            index,
            action,
        })
        .unwrap()
    };
    let copied = change(0, 0, Action::Copy { date });
    assert_eq!(copied.valuation.priced_total, Decimal::from(10000));
    let added = change(
        1,
        1,
        Action::AddAccount {
            name: "Synthetic account".into(),
            provider: "Example Brokerage A".into(),
        },
    );
    let id = added.portfolio.accounts.last().unwrap().id.clone();
    let empty_copy = change(2, 0, Action::Copy { date });
    assert_eq!(empty_copy.portfolio, added.portfolio);
    change(3, 2, set(&id, "DEMO-LOAN", "125.25"));
    change(4, 2, set(&id, "DEMO-CA", "1.5"));
    let mixed = change(5, 2, set(&id, "USD", "10"));
    assert_eq!(mixed.valuation.priced_total, Decimal::new(1018425, 2));
    let latest = change(6, 0, Action::Copy { date });
    assert_eq!(latest.valuation.positions, mixed.valuation.positions);
    change(
        7,
        2,
        Action::Remove {
            account_id: id,
            ticker: "USD".into(),
        },
    );
    assert_eq!(book.view(None).unwrap().valuation, latest.valuation);
    assert_eq!(book.view(Some(0)).unwrap().portfolio.accounts.len(), 3);
}

#[test]
fn rejected_edits_leave_state_intact() {
    let data = demo().unwrap();
    let date = data.valuation_on.pred_opt().unwrap();
    let mut book = Inventory::new(data);
    let before = book.view(None).unwrap();
    for action in [
        Action::Copy { date },
        set("a1", "CAD", "invalid"),
        set("unknown", "CAD", "1"),
        set("a1", "missing", "1"),
        set("a1", "DEMO-CA", "79228162514264337593543950335"),
    ] {
        assert!(book
            .edit(Edit {
                revision: 0,
                index: 0,
                action
            })
            .is_err());
    }
    assert!(book
        .edit(Edit {
            revision: 1,
            index: 0,
            action: set("a1", "CAD", "1")
        })
        .is_err());
    let after = book.view(None).unwrap();
    assert_eq!(after.revision, 0);
    assert_eq!(before.valuation, after.valuation);
}

proptest! {
    #[test]
    fn older_edits_never_change_a_copy(cents in 0i64..100000000) {
        let data=demo().unwrap();
        let date=data.valuation_on;
        let mut book=Inventory::new(data);
        let copy=book.edit(Edit{revision:0,index:0,action:Action::Copy{date}}).unwrap();
        let amount=Decimal::new(cents,2);
        let older=book.edit(Edit{revision:1,index:0,action:set("a1","CAD",&amount.to_string())}).unwrap();
        prop_assert_eq!(older.valuation.priced_total,Decimal::from(9000)+amount);
        prop_assert_eq!(book.view(None).unwrap().valuation,copy.valuation);
    }
}
