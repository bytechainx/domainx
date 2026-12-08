#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    reason = "集成测试允许断言式 unwrap/expect/panic"
)]
//! 强类型 ID、`AssetId` 与 `InstrumentSpec` tick/step 对齐校验测试。

use std::str::FromStr;

use domainx::{
    ASSET_ID_MAX_LEN, AssetId, Decimal, InstrumentKey, InstrumentSpec, StrongOrderId,
    StrongPortfolioId, StrongPositionId, StrongReportId, StrongTradeId, StrongTypeError,
    ValidationError, validate_price_tick, validate_qty_step,
};
use static_assertions::{assert_impl_all, assert_not_impl_any};

assert_impl_all!(StrongOrderId: Send, Sync, Eq, Ord, std::hash::Hash);
assert_impl_all!(StrongTradeId: Send, Sync, Eq, Ord, std::hash::Hash);
assert_impl_all!(StrongPositionId: Send, Sync, Eq, Ord, std::hash::Hash);
assert_impl_all!(StrongReportId: Send, Sync, Eq, Ord, std::hash::Hash);
assert_impl_all!(StrongPortfolioId: Send, Sync, Eq, Ord, std::hash::Hash);
assert_impl_all!(AssetId: Send, Sync, Eq, Ord, std::hash::Hash);
assert_impl_all!(InstrumentSpec: Send, Sync, Eq, std::hash::Hash);
assert_impl_all!(StrongTypeError: std::error::Error, Send, Sync);

// 强类型 ID 互不可隐式转换
assert_not_impl_any!(
    StrongOrderId: From<StrongTradeId>,
    From<StrongPositionId>,
    From<StrongReportId>,
    From<StrongPortfolioId>,
    From<String>,
    From<&'static str>
);
assert_not_impl_any!(
    StrongTradeId: From<StrongOrderId>,
    From<StrongPositionId>,
    From<StrongReportId>,
    From<StrongPortfolioId>
);
assert_not_impl_any!(
    StrongPositionId: From<StrongOrderId>,
    From<StrongTradeId>,
    From<StrongReportId>,
    From<StrongPortfolioId>
);
assert_not_impl_any!(
    StrongReportId: From<StrongOrderId>,
    From<StrongTradeId>,
    From<StrongPositionId>,
    From<StrongPortfolioId>
);
assert_not_impl_any!(
    StrongPortfolioId: From<StrongOrderId>,
    From<StrongTradeId>,
    From<StrongPositionId>,
    From<StrongReportId>
);

#[test]
fn strong_ids_accept_valid_and_reject_empty_or_whitespace() {
    let ord = StrongOrderId::try_new("ord-001").unwrap();
    let trd = StrongTradeId::from_str("trd-001").unwrap();
    let pos = StrongPositionId::try_from("pos-001").unwrap();
    let rpt = StrongReportId::try_from("rpt-001".to_string()).unwrap();
    let pf = StrongPortfolioId::try_new("pf-001").unwrap();

    assert_eq!(ord.as_str(), "ord-001");
    assert_eq!(ord.to_string(), "ord-001");
    assert_eq!(trd.as_ref(), "trd-001");
    assert_eq!(pos.into_inner(), "pos-001");
    assert_eq!(rpt.as_str(), "rpt-001");
    assert_eq!(pf.as_str(), "pf-001");

    // serde 往返（transparent JSON 字符串）
    let ord_json = serde_json::to_string(&ord).unwrap();
    assert_eq!(ord_json, r#""ord-001""#);
    assert_eq!(serde_json::from_str::<StrongOrderId>(&ord_json).unwrap(), ord);

    // 拒绝空串、纯空白、前后空白与控制字符（含 serde 反序列化路径）
    for bad in ["", "   ", "\t\n", " ord-1", "ord-1 ", "ord\n1", "ord\x001"] {
        assert!(StrongOrderId::try_new(bad).is_err(), "应拒绝 StrongOrderId({bad:?})");
        assert!(StrongTradeId::try_new(bad).is_err(), "应拒绝 StrongTradeId({bad:?})");
        assert!(StrongPositionId::try_new(bad).is_err(), "应拒绝 StrongPositionId({bad:?})");
        assert!(StrongReportId::try_new(bad).is_err(), "应拒绝 StrongReportId({bad:?})");
        assert!(StrongPortfolioId::try_new(bad).is_err(), "应拒绝 StrongPortfolioId({bad:?})");

        let bad_json = serde_json::to_string(bad).unwrap();
        assert!(
            serde_json::from_str::<StrongOrderId>(&bad_json).is_err(),
            "serde 应拒绝 StrongOrderId({bad:?})"
        );
    }
}

#[test]
fn asset_id_preserves_multi_char_crypto_tickers_without_truncation() {
    let max_len_asset = "A".repeat(ASSET_ID_MAX_LEN);
    let valid_cases = [
        "USD",
        "USDT",
        "USDC",
        "WBTC",
        "1000PEPE",
        "BTC_PERP",
        "ETH-2026",
        "A",
        max_len_asset.as_str(),
    ];

    for raw in valid_cases {
        let asset = AssetId::try_new(raw).unwrap();
        assert_eq!(asset.as_str(), raw, "AssetId 不得截断 {raw}");
        assert_eq!(asset.to_string(), raw);

        let json = serde_json::to_string(&asset).unwrap();
        let back: AssetId = serde_json::from_str(&json).unwrap();
        assert_eq!(back, asset);
    }

    let too_long = "A".repeat(ASSET_ID_MAX_LEN + 1);
    for bad in [
        "",
        " ",
        "USD ",
        " USD",
        "US D",
        "usdt",
        "Usdt",
        "BTC/USDT",
        "BTC.USD",
        "BTC:USD",
        "美元",
        too_long.as_str(),
    ] {
        let err = AssetId::try_new(bad).unwrap_err();
        assert!(matches!(err, StrongTypeError::InvalidAssetId(_)), "应拒绝 AssetId({bad:?})");

        let bad_json = serde_json::to_string(bad).unwrap();
        assert!(
            serde_json::from_str::<AssetId>(&bad_json).is_err(),
            "serde 应拒绝 AssetId({bad:?})"
        );
    }
}

fn btc_usdt_spec() -> InstrumentSpec {
    InstrumentSpec {
        instrument: InstrumentKey { exchange: "binance".into(), symbol: "BTCUSDT".into() },
        base_asset: AssetId::try_new("BTC").unwrap(),
        quote_asset: AssetId::try_new("USDT").unwrap(),
        tick_size: Decimal::new(5, 2),     // 0.05
        step_size: Decimal::new(1, 3),     // 0.001
        contract_multiplier: Decimal::ONE, // 1
    }
}

#[test]
fn instrument_spec_serde_and_validate() {
    let spec = btc_usdt_spec();
    spec.validate().unwrap();

    let json = serde_json::to_string(&spec).unwrap();
    let back: InstrumentSpec = serde_json::from_str(&json).unwrap();
    assert_eq!(back, spec);
    assert_eq!(back.quote_asset.as_str(), "USDT");

    let mut bad_tick = spec.clone();
    bad_tick.tick_size = Decimal::ZERO;
    assert!(matches!(bad_tick.validate().unwrap_err(), ValidationError::Price(_)));

    let mut bad_step = spec.clone();
    bad_step.step_size = Decimal::new(-1, 3);
    assert!(matches!(bad_step.validate().unwrap_err(), ValidationError::Quantity(..)));

    let mut bad_mult = spec;
    bad_mult.contract_multiplier = Decimal::ZERO;
    assert!(matches!(bad_mult.validate().unwrap_err(), ValidationError::Quantity(..)));
}

#[test]
fn validate_price_tick_accepts_multiples_and_rejects_misaligned_or_non_positive() {
    let spec = btc_usdt_spec(); // tick_size = 0.05

    // 合法正整数倍（含不同 scale 归一化场景）
    for price in [
        Decimal::new(5, 2),          // 0.05 (1x)
        Decimal::new(5_000_000, 2),  // 50000.00
        Decimal::new(50_000, 0),     // 50000 (scale < tick scale)
        Decimal::new(5_000_025, 2),  // 50000.25
        Decimal::new(10_000_050, 3), // 10000.050 (带尾随零但归一化后为 0.05 倍数)
    ] {
        validate_price_tick(price, &spec).unwrap_or_else(|e| {
            panic!("price={price} 应通过 tick_size=0.05 校验，却报错: {e}");
        });
    }

    // 非对齐或非正价格
    for bad_price in [
        Decimal::ZERO,
        Decimal::new(-5, 2),
        Decimal::new(1, 2),          // 0.01
        Decimal::new(5_000_023, 2),  // 50000.23
        Decimal::new(50_000_025, 3), // 50000.025 (比 tick 更深精度)
    ] {
        let err = validate_price_tick(bad_price, &spec).unwrap_err();
        assert!(
            matches!(err, ValidationError::Price(_)),
            "price={bad_price} 应返回 ValidationError::Price，得到 {err:?}"
        );
    }

    // 极大值与深小数 tick_size 无中间溢出
    let fine_spec = InstrumentSpec { tick_size: Decimal::new(1, 18), ..btc_usdt_spec() };
    validate_price_tick(Decimal::MAX, &fine_spec).unwrap();

    // 0.3 tick_size：1.0 不是 0.3 的整数倍，0.9 是 0.3 的整数倍
    let third_spec = InstrumentSpec { tick_size: Decimal::new(3, 1), ..btc_usdt_spec() };
    validate_price_tick(Decimal::new(9, 1), &third_spec).unwrap();
    assert!(validate_price_tick(Decimal::ONE, &third_spec).is_err());
}

#[test]
fn validate_qty_step_accepts_multiples_and_rejects_misaligned_or_non_positive() {
    let spec = btc_usdt_spec(); // step_size = 0.001

    for qty in [
        Decimal::new(1, 3),    // 0.001
        Decimal::new(25, 3),   // 0.025
        Decimal::new(15, 1),   // 1.5
        Decimal::new(100, 0),  // 100
        Decimal::new(1000, 6), // 0.001000 (带尾随零但归一化后等于 0.001)
    ] {
        validate_qty_step(qty, &spec).unwrap_or_else(|e| {
            panic!("qty={qty} 应通过 step_size=0.001 校验，却报错: {e}");
        });
    }

    for bad_qty in [
        Decimal::ZERO,
        Decimal::new(-1, 3),
        Decimal::new(5, 4),    // 0.0005
        Decimal::new(1001, 4), // 0.1001
    ] {
        let err = validate_qty_step(bad_qty, &spec).unwrap_err();
        assert!(
            matches!(err, ValidationError::Quantity(..)),
            "qty={bad_qty} 应返回 ValidationError::Quantity，得到 {err:?}"
        );
    }

    // 非正 step_size 直接拒绝
    let bad_spec = InstrumentSpec { step_size: Decimal::ZERO, ..btc_usdt_spec() };
    assert!(matches!(
        validate_qty_step(Decimal::ONE, &bad_spec).unwrap_err(),
        ValidationError::Quantity(..)
    ));
}
