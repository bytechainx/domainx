//! 受检成交值对象与反绕过校验入口（TC-005）。

use super::{DomainValidationError, StrictInstrumentSpecWire, ValidatedCommission};
use crate::{
    Decimal, InstrumentIdentity, InstrumentSpec, OrderSide, StrongOrderId, StrongTradeId,
    TemporalError, Trade, UnixTimeNs, timestamp_ms_to_unix_time_ns,
    unix_time_ns_to_timestamp_ms_checked, validate_price_tick, validate_qty_step,
};
use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize};

/// 经过完整身份、规格、tick/step、手续费与时间校验的可信成交值对象（TC-005）。
///
/// 全部字段私有，只能通过 [`try_validate_trade`]、[`Self::try_from_raw`] 或
/// 强制复检的自定义 [`Deserialize`] 构造。
///
/// 安全信任边界说明：反序列化仅证明成交字段与其内嵌 `spec` 之间自洽（并拒绝任何未知字段）；
/// 面对不可信外部输入时，消费方必须调用 [`Self::verify_against_spec`] 与权威品种主数据核验。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidatedTrade {
    trade_id: StrongTradeId,
    order_id: StrongOrderId,
    instrument: InstrumentIdentity,
    spec: InstrumentSpec,
    side: OrderSide,
    price: Decimal,
    quantity: Decimal,
    commission: Option<ValidatedCommission>,
    #[serde(with = "crate::time::serde_unix_time_ns")]
    executed_at: UnixTimeNs,
    is_maker: Option<bool>,
}

struct ValidatedTradeParts {
    trade_id: StrongTradeId,
    order_id: StrongOrderId,
    instrument: InstrumentIdentity,
    spec: InstrumentSpec,
    side: OrderSide,
    price: Decimal,
    quantity: Decimal,
    commission: Option<ValidatedCommission>,
    executed_at: UnixTimeNs,
    is_maker: Option<bool>,
}

impl ValidatedTrade {
    /// 结合完整 [`InstrumentIdentity`] 与 [`InstrumentSpec`] 校验存量 [`Trade`] 并构造受检实例。
    ///
    /// # Errors
    ///
    /// 当任一身份、强类型 ID、规格、tick/step、手续费资产或时间不变量失败时返回
    /// [`DomainValidationError`]。
    pub fn try_from_raw(
        raw: &Trade,
        instrument: InstrumentIdentity,
        spec: &InstrumentSpec,
    ) -> Result<Self, DomainValidationError> {
        try_validate_trade(raw, instrument, spec)
    }

    fn try_from_parts(parts: ValidatedTradeParts) -> Result<Self, DomainValidationError> {
        parts.spec.validate()?;

        let expected_key = parts.instrument.to_instrument_key();
        if parts.spec.instrument != expected_key {
            return Err(DomainValidationError::InstrumentMismatch {
                field: "spec.instrument",
                expected: expected_key,
                actual: parts.spec.instrument,
            });
        }

        validate_price_tick(parts.price, &parts.spec)?;
        validate_qty_step(parts.quantity, &parts.spec)?;

        Ok(Self {
            trade_id: parts.trade_id,
            order_id: parts.order_id,
            instrument: parts.instrument,
            spec: parts.spec,
            side: parts.side,
            price: parts.price,
            quantity: parts.quantity,
            commission: parts.commission,
            executed_at: parts.executed_at,
            is_maker: parts.is_maker,
        })
    }

    /// 将成交内嵌的标的规格与权威品种主数据比对（不可信外部 JSON 反序列化后的强制核验入口）。
    ///
    /// # Errors
    ///
    /// 当权威规格本身无效或与本成交内嵌 `spec` 不一致时返回 [`DomainValidationError`]。
    pub fn verify_against_spec(
        &self,
        authoritative: &InstrumentSpec,
    ) -> Result<(), DomainValidationError> {
        authoritative.validate()?;
        if &self.spec != authoritative {
            return Err(DomainValidationError::AuthoritativeSpecMismatch {
                embedded: Box::new(self.spec.clone()),
                authoritative: Box::new(authoritative.clone()),
            });
        }
        Ok(())
    }

    /// 无损投影回存量 [`Trade`] DTO（当成交时刻含亚毫秒纳秒时拒绝截断）。
    ///
    /// # Errors
    ///
    /// 当 `executed_at` 存在非零亚毫秒分量时返回 [`TemporalError`]。
    pub fn to_legacy_trade(&self) -> Result<Trade, TemporalError> {
        let executed_at = unix_time_ns_to_timestamp_ms_checked(self.executed_at)?;
        Ok(Trade {
            trade_id: self.trade_id.as_str().to_string(),
            order_id: self.order_id.as_str().to_string(),
            instrument: self.instrument.to_instrument_key(),
            side: self.side.clone(),
            price: self.price,
            quantity: self.quantity,
            commission: self.commission.as_ref().map(ValidatedCommission::to_legacy),
            executed_at,
            is_maker: self.is_maker,
        })
    }

    /// 返回受检强类型成交标识。
    #[must_use]
    pub const fn trade_id(&self) -> &StrongTradeId {
        &self.trade_id
    }

    /// 返回受检强类型父订单标识。
    #[must_use]
    pub const fn order_id(&self) -> &StrongOrderId {
        &self.order_id
    }

    /// 返回完整受检标的身份。
    #[must_use]
    pub const fn instrument(&self) -> &InstrumentIdentity {
        &self.instrument
    }

    /// 返回绑定并通过校验的标的规格。
    #[must_use]
    pub const fn spec(&self) -> &InstrumentSpec {
        &self.spec
    }

    /// 返回成交方向。
    #[must_use]
    pub const fn side(&self) -> &OrderSide {
        &self.side
    }

    /// 返回成交价格（严格为正且已通过 tick 对齐校验）。
    #[must_use]
    pub const fn price(&self) -> Decimal {
        self.price
    }

    /// 返回成交数量（严格为正且已通过 step 对齐校验）。
    #[must_use]
    pub const fn quantity(&self) -> Decimal {
        self.quantity
    }

    /// 返回受检手续费明细。
    #[must_use]
    pub const fn commission(&self) -> Option<&ValidatedCommission> {
        self.commission.as_ref()
    }

    /// 返回成交时间（权威纳秒时刻）。
    #[must_use]
    pub const fn executed_at(&self) -> UnixTimeNs {
        self.executed_at
    }

    /// 返回是否为 maker 成交。
    #[must_use]
    pub const fn is_maker(&self) -> Option<bool> {
        self.is_maker
    }
}

impl<'de> Deserialize<'de> for ValidatedTrade {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct ValidatedTradeWire {
            trade_id: StrongTradeId,
            order_id: StrongOrderId,
            instrument: InstrumentIdentity,
            spec: StrictInstrumentSpecWire,
            side: OrderSide,
            price: Decimal,
            quantity: Decimal,
            #[serde(default)]
            commission: Option<ValidatedCommission>,
            #[serde(with = "crate::time::serde_unix_time_ns")]
            executed_at: UnixTimeNs,
            #[serde(default)]
            is_maker: Option<bool>,
        }
        let wire = ValidatedTradeWire::deserialize(deserializer)?;
        Self::try_from_parts(ValidatedTradeParts {
            trade_id: wire.trade_id,
            order_id: wire.order_id,
            instrument: wire.instrument,
            spec: wire.spec.into(),
            side: wire.side,
            price: wire.price,
            quantity: wire.quantity,
            commission: wire.commission,
            executed_at: wire.executed_at,
            is_maker: wire.is_maker,
        })
        .map_err(de::Error::custom)
    }
}

/// 成交受检入口：校验存量 [`Trade`]、完整 [`InstrumentIdentity`] 与 [`InstrumentSpec`]，
/// 仅在全部不变量成立后构造 [`ValidatedTrade`]。
///
/// # Errors
///
/// 当强类型 ID、标的身份匹配、规格有效性、tick/step 对齐、手续费资产或
/// 时间戳换算任一项失败时返回 [`DomainValidationError`]。
pub fn try_validate_trade(
    raw: &Trade,
    instrument: InstrumentIdentity,
    spec: &InstrumentSpec,
) -> Result<ValidatedTrade, DomainValidationError> {
    let expected_key = instrument.to_instrument_key();
    if raw.instrument != expected_key {
        return Err(DomainValidationError::InstrumentMismatch {
            field: "trade.instrument",
            expected: expected_key,
            actual: raw.instrument.clone(),
        });
    }

    let trade_id = StrongTradeId::try_new(raw.trade_id.as_str())?;
    let order_id = StrongOrderId::try_new(raw.order_id.as_str())?;
    let executed_at = timestamp_ms_to_unix_time_ns(raw.executed_at)?;
    let commission = match raw.commission.as_ref() {
        None => None,
        Some(c) => Some(ValidatedCommission::try_new(c.amount, c.asset.as_str())?),
    };

    ValidatedTrade::try_from_parts(ValidatedTradeParts {
        trade_id,
        order_id,
        instrument,
        spec: spec.clone(),
        side: raw.side.clone(),
        price: raw.price,
        quantity: raw.quantity,
        commission,
        executed_at,
        is_maker: raw.is_maker,
    })
}
