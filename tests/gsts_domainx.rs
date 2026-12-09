#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    reason = "集成测试允许断言式 unwrap/expect/panic"
)]
//! GSTS Round 1 (`domainx` T011/T013) 完整正反例与候选向量验证套件。
//!
//! 覆盖：
//! - TC-001 Path B (`ASSET-01..09`)：`AssetCode` 多剖面、受检转 `AssetId` 与 `AssetIdentity`；
//! - TC-002 (`IDENTITY-01`)：`ProductLine`、`ContractParams`、`InstrumentIdentity` 与 `InstrumentKey` 受检映射；
//! - TC-005 + 反绕过：`ValidatedOrder`、`ValidatedTrade`、自定义 `Deserialize` 篡改拦截；
//! - TC-004/006 (`UNIT-01..05`, `PNL-01..02`, `APPROX-01..02`)：量纲、具名名义价值算子、
//!   跨资产组合估值、`FiniteF64` 与 `EXACT`/`APPROX` 来源证明隔离。

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::{Add, Sub};
use std::str::FromStr;

use domainx::{
    ASSET_CODE_SOURCE_MAX_LEN, AssetAmount, AssetCode, AssetCodeProfile, AssetId, AssetIdentity,
    CivilDate, Commission, ContractParams, Decimal, DomainValidationError, ExactProvenance,
    ExchangeRateQuote, FiniteF64, IdentityError, InstrumentIdentity, InstrumentKey, InstrumentSpec,
    InverseContractExposure, NativeAssetPnL, NumericError, NumericMode, OptionKind, Order,
    OrderSide, OrderStatus, OrderType, PitQualification, PortfolioValuation, ProductLine,
    ProvenancedDecimal, RateUnit, RateValue, RoundingStrategy, StrongOrderId, StrongTradeId,
    TimeInForce, Trade, UnixTimeNs, UnvaluedAssetEntry, UnvaluedReason, ValidatedCommission,
    ValidatedOrder, ValidatedTimeInForce, ValidatedTrade, ValuationContext, ValuationCoverage,
    ValuationError, ValuedPnL, convert_rate_unit, inverse_contract_exposure,
    inverse_contract_exposure_with_spec, linear_contract_notional,
    linear_contract_notional_with_spec, spot_notional, try_validate_order, try_validate_trade,
    validate_exact_provenance, value_portfolio,
};
use serde_json::{Value, json};
use static_assertions::{assert_impl_all, assert_not_impl_any};

assert_impl_all!(AssetCode: Send, Sync, Eq, Ord, Hash);
assert_impl_all!(AssetIdentity: Send, Sync, Eq, Ord, Hash);
assert_impl_all!(ProductLine: Send, Sync, Eq, Ord, Hash, Copy);
assert_impl_all!(OptionKind: Send, Sync, Eq, Ord, Hash, Copy);
assert_impl_all!(ContractParams: Send, Sync, Eq, Hash);
assert_impl_all!(InstrumentIdentity: Send, Sync, Eq, Hash);
assert_impl_all!(ValidatedCommission: Send, Sync, Eq, Hash);
assert_impl_all!(ValidatedTimeInForce: Send, Sync, Eq, Hash, Copy);
assert_impl_all!(ValidatedOrder: Send, Sync, Eq);
assert_impl_all!(ValidatedTrade: Send, Sync, Eq);
assert_impl_all!(FiniteF64: Send, Sync, Eq, Ord, Hash, Copy);
assert_impl_all!(ProvenancedDecimal: Send, Sync, Eq);
assert_impl_all!(RateUnit: Send, Sync, Eq, Hash, Copy);
assert_impl_all!(RateValue: Send, Sync, Eq, Hash, Copy);
assert_impl_all!(AssetAmount: Send, Sync, Eq, Hash);
assert_impl_all!(InverseContractExposure: Send, Sync, Eq, Hash);
assert_impl_all!(PitQualification: Send, Sync, Eq, Hash);
assert_impl_all!(ExchangeRateQuote: Send, Sync, Eq, Hash);
assert_impl_all!(ValuationContext: Send, Sync, Eq);
assert_impl_all!(NativeAssetPnL: Send, Sync, Eq, Hash);
assert_impl_all!(ValuedPnL: Send, Sync, Eq);
assert_impl_all!(UnvaluedAssetEntry: Send, Sync, Eq, Hash);
assert_impl_all!(PortfolioValuation: Send, Sync, Eq);

assert_impl_all!(IdentityError: std::error::Error, Send, Sync);
assert_impl_all!(DomainValidationError: std::error::Error, Send, Sync);
assert_impl_all!(NumericError: std::error::Error, Send, Sync);
assert_impl_all!(ValuationError: std::error::Error, Send, Sync);

// 反绕过编译期 trait 约束：身份与受检数值不得由裸类型隐式转换或裸运算符混算
assert_not_impl_any!(AssetCode: From<String>, From<&'static str>, From<AssetId>);
assert_not_impl_any!(AssetIdentity: From<String>, From<&'static str>, From<AssetId>, From<AssetCode>);
assert_not_impl_any!(InstrumentIdentity: From<InstrumentKey>, From<String>, From<&'static str>);
assert_not_impl_any!(FiniteF64: From<f64>);
assert_not_impl_any!(AssetAmount: Add<AssetAmount>, Sub<AssetAmount>);
assert_not_impl_any!(NativeAssetPnL: Add<NativeAssetPnL>, Sub<NativeAssetPnL>);

fn asset(code: &str) -> AssetId {
    AssetId::try_new(code).unwrap()
}

fn dec(text: &str) -> Decimal {
    Decimal::from_str(text).unwrap()
}

fn btc_usdt_spec() -> InstrumentSpec {
    InstrumentSpec {
        instrument: InstrumentKey { exchange: "binance".into(), symbol: "BTCUSDT".into() },
        base_asset: asset("BTC"),
        quote_asset: asset("USDT"),
        tick_size: dec("0.05"),
        step_size: dec("0.001"),
        contract_multiplier: Decimal::ONE,
    }
}

fn btc_usdt_spot_identity() -> InstrumentIdentity {
    InstrumentKey { exchange: "binance".into(), symbol: "BTCUSDT".into() }
        .try_into_identity(ProductLine::Spot, None)
        .unwrap()
}

fn sample_valid_order() -> Order {
    Order {
        order_id: "ord-gsts-001".into(),
        instrument: InstrumentKey { exchange: "binance".into(), symbol: "BTCUSDT".into() },
        side: OrderSide::Buy,
        order_type: OrderType::Limit,
        status: OrderStatus::PartiallyFilled,
        price: Some(dec("50000.05")),
        stop_price: None,
        quantity: dec("1.500"),
        filled_quantity: dec("0.500"),
        remaining_quantity: dec("1.000"),
        avg_fill_price: Some(dec("50000.025")),
        time_in_force: TimeInForce::Gtd(1_700_000_060_000),
        created_at: 1_700_000_000_000,
        updated_at: 1_700_000_010_000,
        client_order_id: Some("cli-gsts-001".into()),
    }
}

fn sample_valid_trade() -> Trade {
    Trade {
        trade_id: "trd-gsts-001".into(),
        order_id: "ord-gsts-001".into(),
        instrument: InstrumentKey { exchange: "binance".into(), symbol: "BTCUSDT".into() },
        side: OrderSide::Buy,
        price: dec("50000.05"),
        quantity: dec("0.500"),
        commission: Some(Commission { amount: dec("0.00025"), asset: "BTC".into() }),
        executed_at: 1_700_000_005_000,
        is_maker: Some(true),
    }
}

fn hash_of<T: Hash>(value: &T) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

// ---------------------------------------------------------------------------
// 1. TC-001 Path B (ASSET-01..09) 与 AssetIdentity
// ---------------------------------------------------------------------------

#[test]
fn tc001_asset_01_to_09_profiles_and_checked_conversion() {
    // (id, code, rust_asset_id, node_vector_code, strict_intersection, source_raw)
    let matrix = [
        ("ASSET-01", "BTC", true, true, true, true),
        ("ASSET-02", "USDT", true, true, true, true),
        ("ASSET-03", "1000PEPE", true, true, true, true),
        ("ASSET-04", "BTC.B", false, true, false, true),
        ("ASSET-05", "_BTC", true, false, false, true),
        ("ASSET-06", "-BTC", true, false, false, true),
        ("ASSET-07", "BTC-USDT-PERP", true, true, true, true),
        ("ASSET-08", "btc", false, false, false, true),
        ("ASSET-09", "", false, false, false, false),
    ];

    for (id, raw, expect_rust, expect_vector, expect_inter, expect_source) in matrix {
        assert_eq!(AssetId::try_new(raw).is_ok(), expect_rust, "{id}: Rust AssetId 期望不符");
        assert_eq!(
            AssetCode::try_new(raw, "rust-legacy", AssetCodeProfile::CanonicalAssetId).is_ok(),
            expect_rust,
            "{id}: CanonicalAssetId 剖面期望不符"
        );
        assert_eq!(
            AssetCode::try_new(raw, "vector-v1", AssetCodeProfile::VectorCode).is_ok(),
            expect_vector,
            "{id}: VectorCode 剖面期望不符"
        );
        assert_eq!(
            AssetCode::try_new(raw, "intersection", AssetCodeProfile::StrictIntersection).is_ok(),
            expect_inter,
            "{id}: StrictIntersection 剖面期望不符"
        );
        let source_res = AssetCode::try_new(raw, "source", AssetCodeProfile::SourceRaw);
        assert_eq!(source_res.is_ok(), expect_source, "{id}: SourceRaw 剖面期望不符");

        if let Ok(code) = source_res {
            assert_eq!(code.raw(), raw, "{id}: SourceRaw 不得修改原文");
            assert_eq!(code.is_in_canonical_intersection(), expect_inter, "{id}: 交集判定不符");
            assert_eq!(code.matches_vector_profile(), expect_vector, "{id}: 向量剖面判定不符");
            assert_eq!(
                code.try_to_asset_id().is_ok(),
                expect_rust,
                "{id}: 受检转 AssetId 必须严格遵循规则"
            );
        }
    }

    // BTC.B 通过 VectorCode 保留原文，但不能静默折叠进 AssetId
    let btcb = AssetCode::try_new("BTC.B", "avalanche", AssetCodeProfile::VectorCode).unwrap();
    assert_eq!(btcb.raw(), "BTC.B");
    assert_eq!(btcb.profile(), AssetCodeProfile::VectorCode);
    assert!(matches!(
        btcb.try_to_asset_id().unwrap_err(),
        IdentityError::AssetIdConversionFailed { .. }
    ));

    // btc 通过 SourceRaw 保留小写，不盲目转大写
    let lower_btc =
        AssetCode::try_new("btc", "external-feed", AssetCodeProfile::SourceRaw).unwrap();
    assert_eq!(lower_btc.raw(), "btc");
    assert!(matches!(
        lower_btc.try_to_asset_id().unwrap_err(),
        IdentityError::AssetIdConversionFailed { .. }
    ));

    // SourceRaw 长度上限守卫
    let too_long = "A".repeat(ASSET_CODE_SOURCE_MAX_LEN + 1);
    assert!(matches!(
        AssetCode::try_new(too_long, "src", AssetCodeProfile::SourceRaw).unwrap_err(),
        IdentityError::InvalidAssetCode { profile: AssetCodeProfile::SourceRaw, .. }
    ));

    // AssetCode 反序列化防绕过
    let ok_json = serde_json::to_string(&btcb).unwrap();
    assert_eq!(serde_json::from_str::<AssetCode>(&ok_json).unwrap(), btcb);
    let tampered = json!({
        "raw": "BTC.B",
        "namespace": "avalanche",
        "profile": "canonical_asset_id"
    });
    assert!(
        serde_json::from_value::<AssetCode>(tampered).is_err(),
        "篡改 profile 使 BTC.B 冒充 canonical_asset_id 必须拒绝"
    );
}

#[test]
fn tc001_asset_identity_prevents_bare_string_guessing_and_cross_chain_collision() {
    let btc_code =
        AssetCode::try_new("BTC", "canonical", AssetCodeProfile::StrictIntersection).unwrap();
    let wbtc_code =
        AssetCode::try_new("WBTC", "canonical", AssetCodeProfile::StrictIntersection).unwrap();
    let tether_code =
        AssetCode::try_new("USDT", "canonical", AssetCodeProfile::StrictIntersection).unwrap();
    let fiat_usd_code =
        AssetCode::try_new("USD", "canonical", AssetCodeProfile::StrictIntersection).unwrap();
    let perp_code =
        AssetCode::try_new("BTC-USDT-PERP", "cex", AssetCodeProfile::CanonicalAssetId).unwrap();

    // 仅凭代码与命名空间缺少 network/issuer 时必须拒绝（含 BTC-USDT-PERP 负例）
    let err = AssetIdentity::try_new(perp_code, "cex-binance", None, None).unwrap_err();
    assert!(matches!(err, IdentityError::MissingIdentityDimension { .. }));

    let native_btc =
        AssetIdentity::try_new(btc_code, "native-l1", Some("bitcoin".into()), None).unwrap();
    let wrapped_btc = AssetIdentity::try_new(
        wbtc_code,
        "erc20",
        Some("ethereum-mainnet".into()),
        Some("bitgo".into()),
    )
    .unwrap();
    let eth_usdt = AssetIdentity::try_new(
        tether_code.clone(),
        "erc20",
        Some("ethereum-mainnet".into()),
        Some("tether".into()),
    )
    .unwrap();
    let tron_usdt = AssetIdentity::try_new(
        tether_code,
        "trc20",
        Some("tron-mainnet".into()),
        Some("tether".into()),
    )
    .unwrap();
    let fiat_usd =
        AssetIdentity::try_new(fiat_usd_code, "fiat", None, Some("iso-4217".into())).unwrap();

    assert_ne!(native_btc, wrapped_btc, "原生 BTC 与包装 WBTC 不得合并");
    assert_ne!(eth_usdt, tron_usdt, "不同链同名 USDT 不得合并");
    assert_ne!(eth_usdt, fiat_usd, "USDT 与 USD 不得合并");

    let mut set = HashSet::new();
    for id in [&native_btc, &wrapped_btc, &eth_usdt, &tron_usdt, &fiat_usd] {
        assert!(set.insert(id.clone()), "各资产身份必须互异");
    }
    assert_eq!(set.len(), 5);

    // JSON 往返与反绕过
    let wire = serde_json::to_value(&eth_usdt).unwrap();
    assert_eq!(serde_json::from_value::<AssetIdentity>(wire.clone()).unwrap(), eth_usdt);

    let mut stripped = wire;
    stripped["network"] = Value::Null;
    stripped["issuer"] = Value::Null;
    assert!(
        serde_json::from_value::<AssetIdentity>(stripped).is_err(),
        "反序列化缺少 network 与 issuer 的 AssetIdentity 必须拒绝"
    );
}

// ---------------------------------------------------------------------------
// 2. TC-002 (IDENTITY-01) ProductLine 与 InstrumentIdentity
// ---------------------------------------------------------------------------

#[test]
fn tc002_identity_01_spot_vs_usdm_and_contract_params_guards() {
    let key = InstrumentKey { exchange: "binance".into(), symbol: "BTCUSDT".into() };
    let spot = key.try_into_identity(ProductLine::Spot, None).unwrap();
    let usdm = key.try_into_identity(ProductLine::Usdm, None).unwrap();
    let coinm = InstrumentKey { exchange: "binance".into(), symbol: "BTCUSD_PERP".into() }
        .try_into_identity(ProductLine::Coinm, Some(ContractParams::perpetual(Some(asset("BTC")))))
        .unwrap();

    assert_ne!(spot, usdm, "IDENTITY-01: 同名 BTCUSDT 的 spot 与 usdm 不得为同一身份");
    assert_ne!(hash_of(&spot), hash_of(&usdm));
    assert_eq!(spot.to_instrument_key(), key);
    assert_eq!(usdm.to_instrument_key(), key);
    assert_eq!(ProductLine::from_str("spot").unwrap(), ProductLine::Spot);
    assert_eq!(ProductLine::from_str("usdm").unwrap(), ProductLine::Usdm);
    assert_eq!(ProductLine::from_str("coinm").unwrap(), ProductLine::Coinm);
    assert_eq!(ProductLine::from_str("options").unwrap(), ProductLine::Options);
    assert!(matches!(
        ProductLine::from_str("futures").unwrap_err(),
        IdentityError::InvalidProductLine(_)
    ));

    // Spot 不允许 contract_params
    assert!(matches!(
        key.try_into_identity(ProductLine::Spot, Some(ContractParams::perpetual(None)))
            .unwrap_err(),
        IdentityError::InvalidContractParams { product_line: ProductLine::Spot, .. }
    ));

    // 期权完整参数受检构造
    let expiry = CivilDate::try_new(2026, 12, 25).unwrap();
    let opt_params =
        ContractParams::try_option(expiry, dec("100000"), OptionKind::Call, Some(asset("USDT")))
            .unwrap();
    let option_id =
        InstrumentKey { exchange: "deribit".into(), symbol: "BTC-25DEC26-100000-C".into() }
            .try_into_identity(ProductLine::Options, Some(opt_params.clone()))
            .unwrap();
    assert_eq!(option_id.contract_params().unwrap().expiry(), Some(expiry));
    assert_eq!(option_id.contract_params().unwrap().strike(), Some(dec("100000")));
    assert_eq!(option_id.contract_params().unwrap().option_kind(), Some(OptionKind::Call));

    // Options 缺少参数或非正执行价必须拒绝
    assert!(matches!(
        key.try_into_identity(ProductLine::Options, None).unwrap_err(),
        IdentityError::InvalidContractParams { product_line: ProductLine::Options, .. }
    ));
    assert!(matches!(
        ContractParams::try_option(expiry, Decimal::ZERO, OptionKind::Put, None).unwrap_err(),
        IdentityError::InvalidContractParams { product_line: ProductLine::Options, .. }
    ));

    // Usdm / Coinm 不允许携带期权 strike/option_kind
    assert!(matches!(
        key.try_into_identity(ProductLine::Usdm, Some(opt_params)).unwrap_err(),
        IdentityError::InvalidContractParams { product_line: ProductLine::Usdm, .. }
    ));

    // 空 InstrumentKey 映射到 InstrumentIdentity 时必须拒绝（原 InstrumentKey 保持 ADR-001 兼容）
    let empty_key = InstrumentKey { exchange: String::new(), symbol: "BTCUSDT".into() };
    assert!(matches!(
        empty_key.try_into_identity(ProductLine::Spot, None).unwrap_err(),
        IdentityError::EmptyField { field: "venue" }
    ));

    // JSON 往返与篡改拦截
    for id in [&spot, &usdm, &coinm, &option_id] {
        let json_str = serde_json::to_string(id).unwrap();
        let back: InstrumentIdentity = serde_json::from_str(&json_str).unwrap();
        assert_eq!(&back, id);
    }

    let mut bad_opt = serde_json::to_value(&option_id).unwrap();
    bad_opt["contractParams"] = Value::Null;
    assert!(
        serde_json::from_value::<InstrumentIdentity>(bad_opt).is_err(),
        "反序列化无 contractParams 的 Options 必须拒绝"
    );
}

// ---------------------------------------------------------------------------
// 3. TC-005 ValidatedOrder / ValidatedTrade 与反绕过 Deserialize
// ---------------------------------------------------------------------------

type JsonMutator = fn(&mut Value);

#[test]
fn tc005_validated_order_constructs_roundtrips_and_blocks_all_bypass_attempts() {
    let spec = btc_usdt_spec();
    let identity = btc_usdt_spot_identity();
    let raw = sample_valid_order();

    let validated = try_validate_order(&raw, identity.clone(), &spec).unwrap();
    assert_eq!(validated.order_id(), &StrongOrderId::try_new("ord-gsts-001").unwrap());
    assert_eq!(validated.instrument(), &identity);
    assert_eq!(validated.quantity(), dec("1.500"));
    assert_eq!(validated.price(), Some(dec("50000.05")));
    assert_eq!(validated.avg_fill_price(), Some(dec("50000.025")));
    assert_eq!(
        validated.time_in_force(),
        ValidatedTimeInForce::Gtd(UnixTimeNs::from_unix_nanos(1_700_000_060_000_000_000))
    );
    assert_eq!(validated.to_legacy_order().unwrap(), raw);

    // JSON 往返
    let valid_json = serde_json::to_value(&validated).unwrap();
    assert_eq!(serde_json::from_value::<ValidatedOrder>(valid_json.clone()).unwrap(), validated);

    // 负例：构造期拦截各类非法输入
    let mut bad_tick = raw.clone();
    bad_tick.price = Some(dec("50000.03"));
    assert!(matches!(
        try_validate_order(&bad_tick, identity.clone(), &spec).unwrap_err(),
        DomainValidationError::Validation(_)
    ));

    let mut bad_step = raw.clone();
    bad_step.quantity = dec("1.5005");
    bad_step.remaining_quantity = dec("1.0005");
    assert!(matches!(
        try_validate_order(&bad_step, identity.clone(), &spec).unwrap_err(),
        DomainValidationError::Validation(_)
    ));

    let mut bad_avg = raw.clone();
    bad_avg.status = OrderStatus::New;
    bad_avg.filled_quantity = Decimal::ZERO;
    bad_avg.remaining_quantity = bad_avg.quantity;
    bad_avg.avg_fill_price = Some(dec("50000.00"));
    assert!(matches!(
        try_validate_order(&bad_avg, identity.clone(), &spec).unwrap_err(),
        DomainValidationError::InvalidAvgFillPrice(_)
    ));

    let other_id = InstrumentKey { exchange: "binance".into(), symbol: "ETHUSDT".into() }
        .try_into_identity(ProductLine::Spot, None)
        .unwrap();
    assert!(matches!(
        try_validate_order(&raw, other_id, &spec).unwrap_err(),
        DomainValidationError::InstrumentMismatch { field: "order.instrument", .. }
    ));

    let mut bad_spec = spec;
    bad_spec.instrument = InstrumentKey { exchange: "binance".into(), symbol: "ETHUSDT".into() };
    assert!(matches!(
        try_validate_order(&raw, identity, &bad_spec).unwrap_err(),
        DomainValidationError::InstrumentMismatch { field: "spec.instrument", .. }
    ));

    // 反绕过：篡改序列化 JSON 字段，全部必须被自定义 Deserialize 拒绝
    let tamper_cases: &[(&str, JsonMutator)] = &[
        ("空 orderId", |v| v["orderId"] = json!("")),
        ("首尾空白 clientOrderId", |v| v["clientOrderId"] = json!(" cli-1 ")),
        ("价格未按 tick 对齐", |v| v["price"] = json!({"mantissa": "5000003", "scale": 2})),
        ("数量未按 step 对齐", |v| {
            v["quantity"] = json!({"mantissa": "15005", "scale": 4});
            v["remainingQuantity"] = json!({"mantissa": "10005", "scale": 4});
        }),
        ("数量不守恒", |v| v["remainingQuantity"] = json!({"mantissa": "2000", "scale": 3})),
        ("Market 单携带 price", |v| v["orderType"] = json!("market")),
        ("spec 与 instrument 不一致", |v| v["spec"]["instrument"]["symbol"] = json!("ETHUSDT")),
        ("spec.tickSize <= 0", |v| v["spec"]["tickSize"] = json!({"mantissa": "0", "scale": 0})),
        ("createdAt > updatedAt", |v| v["createdAt"] = json!("1700000020000000000")),
        ("GTD 截止早于 createdAt", |v| {
            v["timeInForce"] = json!({"type": "Gtd", "value": "1699999999000000000"});
        }),
        ("非规范 UnixTimeNs 字符串", |v| v["createdAt"] = json!("+1700000000000000000")),
        ("未知字段注入", |v| {
            v.as_object_mut().unwrap().insert("forgedTrusted".into(), json!(true));
        }),
    ];

    for &(label, mutate) in tamper_cases {
        let mut mutated = valid_json.clone();
        mutate(&mut mutated);
        assert!(
            serde_json::from_value::<ValidatedOrder>(mutated).is_err(),
            "自定义 Deserialize 必须拒绝篡改场景: {label}"
        );
    }

    // 亚毫秒纳秒时间戳不得静默截断回旧毫秒 Order
    let mut sub_ms_json = valid_json;
    sub_ms_json["updatedAt"] = json!("1700000010000000001");
    let sub_ms_order: ValidatedOrder = serde_json::from_value(sub_ms_json).unwrap();
    assert!(sub_ms_order.to_legacy_order().is_err(), "亚毫秒纳秒回转旧毫秒 DTO 必须拒绝截断");
}

#[test]
fn tc005_validated_trade_constructs_roundtrips_and_blocks_bypass() {
    let spec = btc_usdt_spec();
    let identity = btc_usdt_spot_identity();
    let raw = sample_valid_trade();

    let validated = try_validate_trade(&raw, identity.clone(), &spec).unwrap();
    assert_eq!(validated.trade_id(), &StrongTradeId::try_new("trd-gsts-001").unwrap());
    assert_eq!(validated.order_id(), &StrongOrderId::try_new("ord-gsts-001").unwrap());
    assert_eq!(
        validated.commission(),
        Some(&ValidatedCommission::from_parts(dec("0.00025"), asset("BTC")))
    );
    assert_eq!(validated.to_legacy_trade().unwrap(), raw);

    let valid_json = serde_json::to_value(&validated).unwrap();
    assert_eq!(serde_json::from_value::<ValidatedTrade>(valid_json.clone()).unwrap(), validated);

    // 非法手续费资产拒绝
    let mut bad_fee = raw;
    bad_fee.commission = Some(Commission { amount: dec("1"), asset: "btc".into() });
    assert!(matches!(
        try_validate_trade(&bad_fee, identity, &spec).unwrap_err(),
        DomainValidationError::StrongType(_)
    ));

    // JSON 反序列化防绕过
    let mut bad_price = valid_json.clone();
    bad_price["price"] = json!({"mantissa": "5000001", "scale": 2});
    assert!(serde_json::from_value::<ValidatedTrade>(bad_price).is_err());

    let mut bad_trade_id = valid_json.clone();
    bad_trade_id["tradeId"] = json!("   ");
    assert!(serde_json::from_value::<ValidatedTrade>(bad_trade_id).is_err());

    let mut bad_comm = valid_json;
    bad_comm["commission"]["asset"] = json!("BTC.B");
    assert!(serde_json::from_value::<ValidatedTrade>(bad_comm).is_err());
}

// ---------------------------------------------------------------------------
// 4. TC-006 量纲与具名合约名义价值算子 (UNIT-01..05)
// ---------------------------------------------------------------------------

#[test]
fn tc006_unit_01_to_05_vectors() {
    // UNIT-01: 0.01 percent -> 0.0001 ratio
    let u01 = convert_rate_unit(dec("0.01"), RateUnit::Percent, RateUnit::Ratio).unwrap();
    assert_eq!(u01, dec("0.0001"));
    assert_eq!(
        RateValue::new(dec("0.01"), RateUnit::Percent).convert_to(RateUnit::Ratio).unwrap(),
        RateValue::new(dec("0.0001"), RateUnit::Ratio)
    );

    // UNIT-02: 0.01 percent -> 1 bp
    let u02 = convert_rate_unit(dec("0.01"), RateUnit::Percent, RateUnit::BasisPoint).unwrap();
    assert_eq!(u02, dec("1"));
    assert_eq!(
        convert_rate_unit(dec("1"), RateUnit::Ratio, RateUnit::BasisPoint).unwrap(),
        dec("10000")
    );
    assert_eq!(
        convert_rate_unit(dec("-0.01"), RateUnit::Percent, RateUnit::BasisPoint).unwrap(),
        dec("-1")
    );

    // UNIT-03: 100 USDT + 0.01 BTC -> REJECT
    let usdt_100 = AssetAmount::new(asset("USDT"), dec("100"));
    let btc_001 = AssetAmount::new(asset("BTC"), dec("0.01"));
    let err = usdt_100.checked_add(&btc_001).unwrap_err();
    assert!(matches!(
        err,
        ValuationError::CrossAssetAdditionRejected { ref left, ref right }
            if left.as_str() == "USDT" && right.as_str() == "BTC"
    ));

    // 同资产允许受检加法，且 USDT != USD、BTC != WBTC
    let usdt_50 = AssetAmount::new(asset("USDT"), dec("50"));
    assert_eq!(usdt_100.checked_add(&usdt_50).unwrap().amount(), dec("150"));
    assert!(usdt_100.checked_add(&AssetAmount::new(asset("USD"), dec("100"))).is_err());
    assert!(btc_001.checked_add(&AssetAmount::new(asset("WBTC"), dec("0.01"))).is_err());

    // UNIT-04: 线性合约名义价值 2 * 0.001 * 50000 = 100 USDT
    let linear =
        linear_contract_notional(dec("2"), dec("0.001"), dec("50000"), asset("USDT")).unwrap();
    assert_eq!(linear, AssetAmount::new(asset("USDT"), dec("100")));

    let usdm_spec = InstrumentSpec {
        instrument: InstrumentKey { exchange: "binance".into(), symbol: "BTCUSDT".into() },
        base_asset: asset("BTC"),
        quote_asset: asset("USDT"),
        tick_size: dec("0.1"),
        step_size: dec("1"),
        contract_multiplier: dec("0.001"),
    };
    let usdm_id = usdm_spec.instrument.try_into_identity(ProductLine::Usdm, None).unwrap();
    let linear_checked =
        linear_contract_notional_with_spec(dec("2"), dec("50000"), &usdm_id, &usdm_spec).unwrap();
    assert_eq!(linear_checked, AssetAmount::new(asset("USDT"), dec("100")));

    // 反向合约不得调用线性合约算子
    let coinm_spec = InstrumentSpec {
        instrument: InstrumentKey { exchange: "binance".into(), symbol: "BTCUSD_PERP".into() },
        base_asset: asset("BTC"),
        quote_asset: asset("USD"),
        tick_size: dec("0.1"),
        step_size: dec("1"),
        contract_multiplier: dec("100"),
    };
    let coinm_id = coinm_spec.instrument.try_into_identity(ProductLine::Coinm, None).unwrap();
    assert!(matches!(
        linear_contract_notional_with_spec(dec("2"), dec("50000"), &coinm_id, &coinm_spec)
            .unwrap_err(),
        ValuationError::ProductLineMismatch { actual: ProductLine::Coinm, .. }
    ));

    // UNIT-05: 反向合约面值 2 * 100 = 200 USD；按 50000 折算 base 等价 = 0.004 BTC
    let inverse = inverse_contract_exposure(
        dec("2"),
        dec("100"),
        dec("50000"),
        asset("BTC"),
        asset("USD"),
        8,
        RoundingStrategy::HalfEven,
    )
    .unwrap();
    assert_eq!(inverse.face_value(), &AssetAmount::new(asset("USD"), dec("200")));
    assert_eq!(inverse.base_equivalent(), &AssetAmount::new(asset("BTC"), dec("0.004")));

    let inverse_checked = inverse_contract_exposure_with_spec(
        dec("2"),
        dec("50000"),
        &coinm_id,
        &coinm_spec,
        8,
        RoundingStrategy::HalfEven,
    )
    .unwrap();
    assert_eq!(inverse_checked, inverse);

    // 线性合约不得调用反向合约算子
    assert!(matches!(
        inverse_contract_exposure_with_spec(
            dec("2"),
            dec("50000"),
            &usdm_id,
            &usdm_spec,
            8,
            RoundingStrategy::HalfEven,
        )
        .unwrap_err(),
        ValuationError::ProductLineMismatch { actual: ProductLine::Usdm, .. }
    ));

    // 单次舍入守卫（ROUND-01 原则：1.49 / 1 按 HalfUp 舍入到 scale=0 得 1，不得二次舍入成 2）
    let single_round = inverse_contract_exposure(
        dec("1"),
        dec("1.49"),
        dec("1"),
        asset("BTC"),
        asset("USD"),
        0,
        RoundingStrategy::HalfUp,
    )
    .unwrap();
    assert_eq!(single_round.base_equivalent().amount(), dec("1"));

    // 现货名义价值算子
    let spot = spot_notional(dec("0.5"), dec("50000"), asset("USDT")).unwrap();
    assert_eq!(spot, AssetAmount::new(asset("USDT"), dec("25000")));
    assert!(spot_notional(dec("-1"), dec("50000"), asset("USDT")).is_err());
}

// ---------------------------------------------------------------------------
// 5. TC-004 跨资产组合估值 (PNL-01..02)
// ---------------------------------------------------------------------------

#[test]
fn tc004_pnl_01_and_pnl_02_portfolio_valuation_and_pit_guards() {
    let as_of = UnixTimeNs::from_unix_nanos(1_700_000_000_000_000_000);
    let items = [
        NativeAssetPnL::new(asset("USDT"), dec("100")),
        NativeAssetPnL::new(asset("BTC"), dec("0.01")),
    ];

    // 跨资产 NativeAssetPnL 裸加拒绝
    assert!(matches!(
        items[0].checked_add(&items[1]).unwrap_err(),
        ValuationError::CrossAssetAdditionRejected { .. }
    ));

    // PNL-01: 完整合格 PIT 报价 BTC->USDT @ 60000 -> 700 USDT
    let qualified_quote = ExchangeRateQuote::try_new(
        asset("BTC"),
        asset("USDT"),
        dec("60000"),
        as_of,
        "binance-spot-mark/v1",
        PitQualification::try_qualified("pit-receipt-btc-usdt-001").unwrap(),
    )
    .unwrap();
    let ctx_ok = ValuationContext::try_new(
        asset("USDT"),
        as_of,
        "valuation-policy/v1",
        RoundingStrategy::HalfEven,
        None,
        vec![qualified_quote],
    )
    .unwrap();
    let val_ok = ctx_ok.evaluate_portfolio(&items).unwrap();
    assert_eq!(val_ok.coverage(), ValuationCoverage::Complete);
    assert!(val_ok.is_complete());
    assert_eq!(val_ok.report_asset().as_str(), "USDT");
    assert_eq!(val_ok.total_valued_pnl(), Some(dec("700")));
    assert_eq!(val_ok.valued_entries().len(), 2);
    assert_eq!(val_ok.unvalued_entries(), []);

    // 同资产多笔损益受检合并 + 负 PnL + 反向报价不静默求逆 + 重复报价拒绝
    let split_items = [
        NativeAssetPnL::new(asset("USDT"), dec("-150")),
        NativeAssetPnL::new(asset("USDT"), dec("50")),
        NativeAssetPnL::new(asset("BTC"), dec("0.004")),
        NativeAssetPnL::new(asset("BTC"), dec("0.006")),
    ];
    let val_split = ctx_ok.evaluate_portfolio(&split_items).unwrap();
    assert_eq!(val_split.total_valued_pnl(), Some(dec("500")));

    let reverse_quote = ExchangeRateQuote::try_new(
        asset("USDT"),
        asset("BTC"),
        dec("0.00001666"),
        as_of,
        "binance-reverse/v1",
        PitQualification::try_qualified("pit-reverse").unwrap(),
    )
    .unwrap();
    let ctx_reverse = ValuationContext::try_new(
        asset("USDT"),
        as_of,
        "valuation-policy/v1",
        RoundingStrategy::HalfEven,
        None,
        vec![reverse_quote],
    )
    .unwrap();
    let val_reverse = ctx_reverse.evaluate_portfolio(&items).unwrap();
    assert_eq!(val_reverse.coverage(), ValuationCoverage::Incomplete);
    assert_eq!(val_reverse.total_valued_pnl(), None);

    // 重复方向报价与同资产自报价均拒绝
    assert!(matches!(
        ExchangeRateQuote::try_new(
            asset("USDT"),
            asset("USDT"),
            Decimal::ONE,
            as_of,
            "self",
            PitQualification::try_qualified("ev").unwrap(),
        )
        .unwrap_err(),
        ValuationError::InvalidValuationContext(_)
    ));
    let q_dup = ExchangeRateQuote::try_new(
        asset("BTC"),
        asset("USDT"),
        dec("60000"),
        as_of,
        "src",
        PitQualification::try_qualified("ev").unwrap(),
    )
    .unwrap();
    assert!(matches!(
        ValuationContext::try_new(
            asset("USDT"),
            as_of,
            "policy/v1",
            RoundingStrategy::HalfEven,
            None,
            vec![q_dup.clone(), q_dup],
        )
        .unwrap_err(),
        ValuationError::InvalidValuationContext(_)
    ));

    // JSON 往返
    let val_ok_json = serde_json::to_value(&val_ok).unwrap();
    assert_eq!(serde_json::from_value::<PortfolioValuation>(val_ok_json.clone()).unwrap(), val_ok);

    // PNL-02: 缺少 BTC->USDT 合格报价 -> Incomplete，绝不补零输出 100
    let ctx_missing = ValuationContext::try_new(
        asset("USDT"),
        as_of,
        "valuation-policy/v1",
        RoundingStrategy::HalfEven,
        None,
        vec![],
    )
    .unwrap();
    let val_missing = value_portfolio(&items, &ctx_missing).unwrap();
    assert_eq!(val_missing.coverage(), ValuationCoverage::Incomplete);
    assert!(!val_missing.is_complete());
    assert_eq!(val_missing.total_valued_pnl(), None, "PNL-02: 缺合格报价时绝不得补零输出总值");
    assert_eq!(val_missing.valued_entries().len(), 1);
    assert_eq!(val_missing.valued_entries()[0].native_asset().as_str(), "USDT");
    assert_eq!(val_missing.unvalued_entries().len(), 1);
    assert_eq!(val_missing.unvalued_entries()[0].asset().as_str(), "BTC");
    assert_eq!(val_missing.unvalued_entries()[0].native_amount(), dec("0.01"));
    assert_eq!(val_missing.unvalued_entries()[0].reason(), &UnvaluedReason::MissingQuote);

    // 报价未通过 PIT 合格校验 -> Incomplete
    let unqualified_quote = ExchangeRateQuote::try_new(
        asset("BTC"),
        asset("USDT"),
        dec("60000"),
        as_of,
        "binance-spot-mark/v1",
        PitQualification::try_unqualified("missing consumer availability receipt").unwrap(),
    )
    .unwrap();
    let ctx_unqual = ValuationContext::try_new(
        asset("USDT"),
        as_of,
        "valuation-policy/v1",
        RoundingStrategy::HalfEven,
        None,
        vec![unqualified_quote],
    )
    .unwrap();
    let val_unqual = ctx_unqual.evaluate_portfolio(&items).unwrap();
    assert_eq!(val_unqual.coverage(), ValuationCoverage::Incomplete);
    assert_eq!(val_unqual.total_valued_pnl(), None);
    assert!(matches!(
        val_unqual.unvalued_entries()[0].reason(),
        UnvaluedReason::UnqualifiedQuote { .. }
    ));

    // 未来报价（quote.as_of > ctx.as_of）严格 PIT 拒绝 -> Incomplete
    let future_ts = UnixTimeNs::from_unix_nanos(as_of.as_unix_nanos() + 1);
    let future_quote = ExchangeRateQuote::try_new(
        asset("BTC"),
        asset("USDT"),
        dec("60000"),
        future_ts,
        "binance-spot-mark/v1",
        PitQualification::try_qualified("pit-receipt-future").unwrap(),
    )
    .unwrap();
    let ctx_future = ValuationContext::try_new(
        asset("USDT"),
        as_of,
        "valuation-policy/v1",
        RoundingStrategy::HalfEven,
        None,
        vec![future_quote],
    )
    .unwrap();
    let val_future = ctx_future.evaluate_portfolio(&items).unwrap();
    assert_eq!(val_future.coverage(), ValuationCoverage::Incomplete);
    assert_eq!(val_future.total_valued_pnl(), None);
    assert_eq!(
        val_future.unvalued_entries()[0].reason(),
        &UnvaluedReason::FutureQuote { quote_as_of: future_ts, valuation_as_of: as_of }
    );

    // 反绕过：伪造 Incomplete 却填了 totalValuedPnl 或伪造 Complete 却篡改总和均被 Deserialize 拒绝
    let mut forged_incomplete = serde_json::to_value(&val_missing).unwrap();
    forged_incomplete["totalValuedPnl"] = json!({"mantissa": "100", "scale": 0});
    assert!(serde_json::from_value::<PortfolioValuation>(forged_incomplete).is_err());

    let mut forged_sum = val_ok_json;
    forged_sum["totalValuedPnl"] = json!({"mantissa": "999", "scale": 0});
    assert!(serde_json::from_value::<PortfolioValuation>(forged_sum).is_err());
}

// ---------------------------------------------------------------------------
// 6. TC-006 FiniteF64 与 APPROX-01..02 隔离
// ---------------------------------------------------------------------------

#[test]
fn tc006_approx_01_and_approx_02_finite_f64_and_provenance_isolation() {
    // APPROX-01: 拒 NaN / +Inf / -Inf，规范化 -0.0 -> +0.0
    assert_eq!(FiniteF64::try_new(f64::NAN), Err(NumericError::NonFiniteFloat));
    assert_eq!(FiniteF64::try_new(f64::INFINITY), Err(NumericError::NonFiniteFloat));
    assert_eq!(FiniteF64::try_new(f64::NEG_INFINITY), Err(NumericError::NonFiniteFloat));

    let neg_zero = FiniteF64::try_new(-0.0).unwrap();
    assert_eq!(neg_zero, FiniteF64::ZERO);
    assert_eq!(neg_zero.as_f64().to_bits(), 0.0_f64.to_bits());
    assert_eq!(hash_of(&neg_zero), hash_of(&FiniteF64::ZERO));

    // 严格 wire 边界对齐 Feature 040：JSON 中的 -0.0 与 try_new_strict_wire(-0.0) 必须拒绝，
    // 而内存规范化后的 +0.0 序列化往返正常通过
    assert_eq!(FiniteF64::try_new_strict_wire(-0.0), Err(NumericError::NegativeZeroWire));
    assert!(
        serde_json::from_str::<FiniteF64>("-0.0").is_err(),
        "D-P1-3: 严格 JSON wire 必须拒绝 -0.0"
    );
    let serialized_zero = serde_json::to_string(&neg_zero).unwrap();
    assert_eq!(serde_json::from_str::<FiniteF64>(&serialized_zero).unwrap(), FiniteF64::ZERO);

    // APPROX-02: APPROX 来源绝不得宣称 OriginalExact
    assert_eq!(
        validate_exact_provenance(NumericMode::Approx, &ExactProvenance::OriginalExact),
        Err(NumericError::ApproxCannotClaimOriginalExact)
    );
    assert_eq!(
        ProvenancedDecimal::try_new(
            dec("1.23"),
            NumericMode::Approx,
            ExactProvenance::OriginalExact,
        ),
        Err(NumericError::ApproxCannotClaimOriginalExact)
    );

    // 经批准量化边界构造派生精确值（单次舍入且永久标明非原始精确）
    let quantized = ProvenancedDecimal::try_quantize_approx(
        FiniteF64::try_new(1.49).unwrap(),
        0,
        RoundingStrategy::HalfUp,
        FiniteF64::try_new(0.5).unwrap(),
        "quant-policy/v1",
    )
    .unwrap();
    assert_eq!(quantized.value(), dec("1"));
    assert_eq!(quantized.source_mode(), NumericMode::Approx);
    assert!(!quantized.is_original_exact());

    let orig = ProvenancedDecimal::original_exact(dec("100.25"));
    assert!(orig.is_original_exact());
    assert_eq!(orig.source_mode(), NumericMode::Exact);

    // JSON 反序列化防绕过：禁止外部伪造 sourceMode="approx" + claim="original_exact"
    let forged = json!({
        "value": { "mantissa": "100", "scale": 0 },
        "sourceMode": "approx",
        "provenance": { "claim": "original_exact" }
    });
    assert!(
        serde_json::from_value::<ProvenancedDecimal>(forged).is_err(),
        "APPROX-02: 反序列化不得允许 approx 伪造 original_exact"
    );
}

// ---------------------------------------------------------------------------
// 7. Round 2 红队对抗测试（D-P0-1..3 + D-P1-1..3）
// ---------------------------------------------------------------------------

#[test]
fn r2_redteam_d_p0_1_valued_pnl_and_portfolio_anti_forgery() {
    let as_of = UnixTimeNs::from_unix_nanos(1_700_000_000_000_000_000);
    let items = [
        NativeAssetPnL::new(asset("USDT"), dec("100")),
        NativeAssetPnL::new(asset("BTC"), dec("1.0")),
    ];
    let quote = ExchangeRateQuote::try_new(
        asset("BTC"),
        asset("USDT"),
        dec("60000"),
        as_of,
        "binance-spot/v1",
        PitQualification::try_qualified("pit-ev-1").unwrap(),
    )
    .unwrap();
    let ctx = ValuationContext::try_new(
        asset("USDT"),
        as_of,
        "policy/v1",
        RoundingStrategy::HalfUp,
        Some(2),
        vec![quote],
    )
    .unwrap();
    let valid = ctx.evaluate_portfolio(&items).unwrap();
    assert_eq!(valid.total_valued_pnl(), Some(dec("60100.00")));
    let valid_json = serde_json::to_value(&valid).unwrap();
    assert_eq!(serde_json::from_value::<PortfolioValuation>(valid_json.clone()).unwrap(), valid);

    // 攻击 1：跨资产 ValuedPnL 把 1 BTC @ 60000 伪造为 valuedAmount=0
    let forged_btc_pnl = json!({
        "nativeAsset": "BTC",
        "nativeAmount": { "mantissa": "10", "scale": 1 },
        "reportAsset": "USDT",
        "valuedAmount": { "mantissa": "0", "scale": 0 },
        "asOf": "1700000000000000000",
        "rounding": "half_even",
        "targetScale": null,
        "appliedRate": { "mantissa": "60000", "scale": 0 },
        "evidenceRef": "forged:1"
    });
    assert!(
        serde_json::from_value::<ValuedPnL>(forged_btc_pnl).is_err(),
        "D-P0-1: 必须拦截跨资产 ValuedPnL 伪造归零"
    );

    // 攻击 2：同资产 ValuedPnL 篡改 valuedAmount != nativeAmount
    let forged_same_asset = json!({
        "nativeAsset": "USDT",
        "nativeAmount": { "mantissa": "100", "scale": 0 },
        "reportAsset": "USDT",
        "valuedAmount": { "mantissa": "0", "scale": 0 },
        "asOf": "1700000000000000000",
        "rounding": "half_even",
        "targetScale": null
    });
    assert!(
        serde_json::from_value::<ValuedPnL>(forged_same_asset).is_err(),
        "D-P0-1: 必须拦截同资产 ValuedPnL 金额篡改"
    );

    // 攻击 3：PortfolioValuation 中 valuedEntries 重复同一资产
    let mut dup_valued = valid_json.clone();
    let first_entry = dup_valued["valuedEntries"][0].clone();
    dup_valued["valuedEntries"].as_array_mut().unwrap().push(first_entry);
    dup_valued["totalValuedPnl"] = json!({"mantissa": "12010000", "scale": 2});
    assert!(
        serde_json::from_value::<PortfolioValuation>(dup_valued).is_err(),
        "D-P0-1: 必须拒绝 valuedEntries 重复资产"
    );

    // 攻击 4：同一资产同时出现在 valuedEntries 与 unvaluedEntries
    let mut overlap = valid_json.clone();
    overlap["coverage"] = json!("incomplete");
    overlap["totalValuedPnl"] = Value::Null;
    overlap["unvaluedEntries"] = json!([{
        "asset": "BTC",
        "nativeAmount": { "mantissa": "1", "scale": 0 },
        "reason": { "kind": "missing_quote" }
    }]);
    assert!(
        serde_json::from_value::<PortfolioValuation>(overlap).is_err(),
        "D-P0-1: 必须拒绝跨列表重叠资产"
    );

    // 攻击 5：reportAsset (USDT) 混入 unvaluedEntries
    let mut report_unvalued = valid_json;
    report_unvalued["coverage"] = json!("incomplete");
    report_unvalued["totalValuedPnl"] = Value::Null;
    report_unvalued["valuedEntries"] = json!([]);
    report_unvalued["unvaluedEntries"] = json!([{
        "asset": "USDT",
        "nativeAmount": { "mantissa": "100", "scale": 0 },
        "reason": { "kind": "missing_quote" }
    }]);
    assert!(
        serde_json::from_value::<PortfolioValuation>(report_unvalued).is_err(),
        "D-P0-1: report_asset 不得进入 unvaluedEntries"
    );

    // 攻击 6：FutureQuote 时间倒置（quoteAsOf <= valuationAsOf）必须拒绝
    let inverted_future = json!({
        "asset": "BTC",
        "nativeAmount": { "mantissa": "1", "scale": 0 },
        "reason": {
            "kind": "future_quote",
            "quote_as_of": "1700000000000000000",
            "valuation_as_of": "1700000000000000000"
        }
    });
    assert!(
        serde_json::from_value::<UnvaluedAssetEntry>(inverted_future).is_err(),
        "D-P0-1: FutureQuote 必须严格满足 quote_as_of > valuation_as_of"
    );

    // 攻击 7：PortfolioValuation 内 FutureQuote 的 valuation_as_of 与组合 asOf 不一致
    let mismatch_future_pf = json!({
        "reportAsset": "USDT",
        "asOf": "1700000000000000000",
        "policyVersion": "policy/v1",
        "rounding": "half_even",
        "targetScale": null,
        "coverage": "incomplete",
        "totalValuedPnl": null,
        "valuedEntries": [],
        "unvaluedEntries": [{
            "asset": "BTC",
            "nativeAmount": { "mantissa": "1", "scale": 0 },
            "reason": {
                "kind": "future_quote",
                "quote_as_of": "1700000000000000010",
                "valuation_as_of": "1700000000000000005"
            }
        }]
    });
    assert!(
        serde_json::from_value::<PortfolioValuation>(mismatch_future_pf).is_err(),
        "D-P0-1: FutureQuote.valuation_as_of 必须等于组合 asOf"
    );
}

#[test]
fn r2_redteam_d_p0_2_inverse_contract_exposure_anti_bypass() {
    // base_asset == quote_asset 必须拒绝
    assert!(matches!(
        inverse_contract_exposure(
            dec("2"),
            dec("100"),
            dec("50000"),
            asset("BTC"),
            asset("BTC"),
            8,
            RoundingStrategy::HalfEven,
        )
        .unwrap_err(),
        ValuationError::InvalidInput { field: "base_asset/quote_asset", .. }
    ));

    // 合法零张数往返正常
    let zero_exp = inverse_contract_exposure(
        Decimal::ZERO,
        dec("100"),
        dec("50000"),
        asset("BTC"),
        asset("USD"),
        8,
        RoundingStrategy::HalfEven,
    )
    .unwrap();
    let zero_json = serde_json::to_string(&zero_exp).unwrap();
    assert_eq!(serde_json::from_str::<InverseContractExposure>(&zero_json).unwrap(), zero_exp);

    // JSON 反序列化拦截负值、同资产、零面值非零敞口、未知字段
    let bad_payloads = [
        (
            "负敞口+同资产",
            json!({
                "faceValue": { "asset": "USD", "amount": { "mantissa": "-1000", "scale": 0 } },
                "baseEquivalent": { "asset": "USD", "amount": { "mantissa": "-50", "scale": 0 } }
            }),
        ),
        (
            "零面值非零基础等价",
            json!({
                "faceValue": { "asset": "USD", "amount": { "mantissa": "0", "scale": 0 } },
                "baseEquivalent": { "asset": "BTC", "amount": { "mantissa": "99", "scale": 0 } }
            }),
        ),
        (
            "同资产正向",
            json!({
                "faceValue": { "asset": "USD", "amount": { "mantissa": "100", "scale": 0 } },
                "baseEquivalent": { "asset": "USD", "amount": { "mantissa": "1", "scale": 0 } }
            }),
        ),
        (
            "未知字段注入",
            json!({
                "faceValue": { "asset": "USD", "amount": { "mantissa": "200", "scale": 0 } },
                "baseEquivalent": { "asset": "BTC", "amount": { "mantissa": "4", "scale": 3 } },
                "extra": true
            }),
        ),
    ];
    for (label, payload) in bad_payloads {
        assert!(
            serde_json::from_value::<InverseContractExposure>(payload).is_err(),
            "D-P0-2: InverseContractExposure 反序列化必须拒绝 {label}"
        );
    }
}

#[test]
fn r2_redteam_d_p0_3_quantization_error_bound_and_exact_provenance_anti_bypass() {
    // 1.49 -> 1 实际量化误差为 0.49，声明 0.0 虚假零误差必须拒绝
    let err = ProvenancedDecimal::try_quantize_approx(
        FiniteF64::try_new(1.49).unwrap(),
        0,
        RoundingStrategy::HalfUp,
        FiniteF64::ZERO,
        "policy/v1",
    )
    .unwrap_err();
    assert!(matches!(err, NumericError::QuantizationErrorExceedsBound { .. }));

    // 略小于 0.49 拒绝，恰好等于 0.49 通过（纯十进制比较无二进制浮点漂移）
    assert!(matches!(
        ProvenancedDecimal::try_quantize_approx(
            FiniteF64::try_new(1.49).unwrap(),
            0,
            RoundingStrategy::HalfUp,
            FiniteF64::try_new(0.489_999).unwrap(),
            "policy/v1",
        )
        .unwrap_err(),
        NumericError::QuantizationErrorExceedsBound { .. }
    ));
    let exact_bound = ProvenancedDecimal::try_quantize_approx(
        FiniteF64::try_new(1.49).unwrap(),
        0,
        RoundingStrategy::HalfUp,
        FiniteF64::try_new(0.49).unwrap(),
        "policy/v1",
    )
    .unwrap();
    assert_eq!(exact_bound.value(), dec("1"));

    // ExactProvenance 独立反序列化必须拦截负误差界与空策略引用
    for bad in [
        json!({
            "claim": "derived_from_approx",
            "rounding": "half_up",
            "max_quantization_error": -1.0,
            "policy_ref": "policy/v1"
        }),
        json!({
            "claim": "derived_from_approx",
            "rounding": "half_up",
            "max_quantization_error": 0.1,
            "policy_ref": ""
        }),
        json!({
            "claim": "derived_from_approx",
            "rounding": "half_up",
            "max_quantization_error": 0.1,
            "policy_ref": " policy/v1 "
        }),
    ] {
        assert!(
            serde_json::from_value::<ExactProvenance>(bad).is_err(),
            "D-P0-3: ExactProvenance 独立反序列化必须拒绝非法误差界或空策略引用"
        );
    }
}

#[test]
fn r2_redteam_d_p1_1_and_p1_2_order_status_spec_boundary_and_available_at() {
    let spec = btc_usdt_spec();
    let identity = btc_usdt_spot_identity();

    // D-P1-1: OrderStatus 与数量三元组矛盾拦截
    let mut filled_with_zero = sample_valid_order();
    filled_with_zero.status = OrderStatus::Filled;
    filled_with_zero.filled_quantity = Decimal::ZERO;
    filled_with_zero.remaining_quantity = filled_with_zero.quantity;
    filled_with_zero.avg_fill_price = None;
    assert!(matches!(
        try_validate_order(&filled_with_zero, identity.clone(), &spec).unwrap_err(),
        DomainValidationError::InvalidOrderStatusQuantity(_)
    ));

    let mut new_with_filled = sample_valid_order();
    new_with_filled.status = OrderStatus::New;
    assert!(matches!(
        try_validate_order(&new_with_filled, identity.clone(), &spec).unwrap_err(),
        DomainValidationError::InvalidOrderStatusQuantity(_)
    ));

    let mut partial_zero_rem = sample_valid_order();
    partial_zero_rem.status = OrderStatus::PartiallyFilled;
    partial_zero_rem.filled_quantity = partial_zero_rem.quantity;
    partial_zero_rem.remaining_quantity = Decimal::ZERO;
    assert!(matches!(
        try_validate_order(&partial_zero_rem, identity.clone(), &spec).unwrap_err(),
        DomainValidationError::InvalidOrderStatusQuantity(_)
    ));

    // D-P1-1: spec 内部未知字段注入拒绝 + verify_against_spec 拦截篡改 tick_size
    let validated = try_validate_order(&sample_valid_order(), identity.clone(), &spec).unwrap();
    validated.verify_against_spec(&spec).unwrap();

    let mut valid_json = serde_json::to_value(&validated).unwrap();
    valid_json["spec"].as_object_mut().unwrap().insert("extraSpecField".into(), json!(1));
    assert!(
        serde_json::from_value::<ValidatedOrder>(valid_json).is_err(),
        "D-P1-1: ValidatedOrder 反序列化必须拒绝 spec 内部未知字段"
    );

    let mut forged_spec_json = serde_json::to_value(&validated).unwrap();
    forged_spec_json["spec"]["tickSize"] = json!({"mantissa": "1", "scale": 8});
    forged_spec_json["price"] = json!({"mantissa": "5000000000001", "scale": 8});
    let self_consistent: ValidatedOrder = serde_json::from_value(forged_spec_json).unwrap();
    assert!(matches!(
        self_consistent.verify_against_spec(&spec).unwrap_err(),
        DomainValidationError::AuthoritativeSpecMismatch { .. }
    ));

    let validated_trade = try_validate_trade(&sample_valid_trade(), identity, &spec).unwrap();
    validated_trade.verify_against_spec(&spec).unwrap();
    let mut forged_trade_spec = spec;
    forged_trade_spec.tick_size = dec("0.01");
    assert!(matches!(
        validated_trade.verify_against_spec(&forged_trade_spec).unwrap_err(),
        DomainValidationError::AuthoritativeSpecMismatch { .. }
    ));

    // D-P1-2: PitQualification 独立反序列化拒空字符串
    assert!(
        serde_json::from_str::<PitQualification>(r#"{"status":"qualified","evidence_ref":""}"#)
            .is_err()
    );
    assert!(
        serde_json::from_str::<PitQualification>(r#"{"status":"unqualified","reason":"  "}"#)
            .is_err()
    );

    // D-P1-2: available_at < observed_at 拒绝；t_obs=50, t_avail=120 在 cutoff=100 必拒未来泄漏
    let t50 = UnixTimeNs::from_unix_nanos(50);
    let t100 = UnixTimeNs::from_unix_nanos(100);
    let t120 = UnixTimeNs::from_unix_nanos(120);
    assert!(matches!(
        ExchangeRateQuote::try_new_with_availability(
            asset("BTC"),
            asset("USDT"),
            dec("60000"),
            t120,
            t50,
            "binance/v1",
            PitQualification::try_qualified("ev-1").unwrap(),
        )
        .unwrap_err(),
        ValuationError::InvalidValuationContext(_)
    ));

    let delayed_quote = ExchangeRateQuote::try_new_with_availability(
        asset("BTC"),
        asset("USDT"),
        dec("60000"),
        t50,
        t120,
        "binance/v1",
        PitQualification::try_qualified("ev-delayed").unwrap(),
    )
    .unwrap();
    let quote_json = serde_json::to_string(&delayed_quote).unwrap();
    assert_eq!(serde_json::from_str::<ExchangeRateQuote>(&quote_json).unwrap(), delayed_quote);

    let items = [
        NativeAssetPnL::new(asset("USDT"), dec("100")),
        NativeAssetPnL::new(asset("BTC"), dec("0.01")),
    ];
    let ctx_100 = ValuationContext::try_new(
        asset("USDT"),
        t100,
        "policy/v1",
        RoundingStrategy::HalfEven,
        None,
        vec![delayed_quote.clone()],
    )
    .unwrap();
    let res_100 = ctx_100.evaluate_portfolio(&items).unwrap();
    assert_eq!(res_100.coverage(), ValuationCoverage::Incomplete);
    assert_eq!(res_100.total_valued_pnl(), None);
    assert_eq!(
        res_100.unvalued_entries()[0].reason(),
        &UnvaluedReason::FutureQuote { quote_as_of: t120, valuation_as_of: t100 }
    );

    let ctx_120 = ValuationContext::try_new(
        asset("USDT"),
        t120,
        "policy/v1",
        RoundingStrategy::HalfEven,
        None,
        vec![delayed_quote],
    )
    .unwrap();
    let res_120 = ctx_120.evaluate_portfolio(&items).unwrap();
    assert_eq!(res_120.coverage(), ValuationCoverage::Complete);
    assert_eq!(res_120.total_valued_pnl(), Some(dec("700")));
}
