//! 受检领域入口与反绕过值对象（TC-005 / GSTS §11.1）。
//!
//! 本模块在保持存量 DTO（[`crate::Order`]、[`crate::Trade`]、[`crate::Commission`]）零破坏兼容的前提下，
//! 提供字段全部私有、只能经受检校验路径构造与反序列化的领域对象：
//! - [`ValidatedOrder`] 与 [`try_validate_order`]：结合 [`crate::InstrumentIdentity`] 与
//!   [`crate::InstrumentSpec`] 校验身份一致性、强类型 ID、tick/step 对齐、数量守恒、价格组合、
//!   时间戳顺序与 GTD 截止时刻；
//! - [`ValidatedTrade`] 与 [`try_validate_trade`]：校验强类型成交/订单 ID、身份一致性、
//!   tick/step 对齐、手续费资产代码与受检纳秒时刻；
//! - 自定义 [`Deserialize`] 实现强制复走同一校验入口，禁止外部 JSON 绕过构造非法实例。
//!
//! # 编译期反绕过守卫
//!
//! 无法直接通过字面量构造 [`ValidatedOrder`]（全部字段私有）：
//!
//! ```compile_fail,E0451
//! use domainx::{StrongOrderId, ValidatedOrder};
//!
//! if let Ok(order_id) = StrongOrderId::try_new("ord-1") {
//!     let _ = ValidatedOrder {
//!         order_id,
//!         ..todo!()
//!     };
//! }
//! ```
//!
//! 无法直接通过字面量构造 [`ValidatedTrade`]（全部字段私有）：
//!
//! ```compile_fail,E0451
//! use domainx::{StrongTradeId, ValidatedTrade};
//!
//! if let Ok(trade_id) = StrongTradeId::try_new("trd-1") {
//!     let _ = ValidatedTrade {
//!         trade_id,
//!         ..todo!()
//!     };
//! }
//! ```
//!
//! [`crate::StrongOrderId`] 与 [`crate::StrongTradeId`] 在受检对象间严格隔离，不可混用：
//!
//! ```compile_fail,E0308
//! use domainx::{StrongOrderId, StrongTradeId, ValidatedOrder};
//!
//! fn accept_trade_id(_id: &StrongTradeId) {}
//! fn check(order: &ValidatedOrder) {
//!     let order_id: &StrongOrderId = order.order_id();
//!     accept_trade_id(order_id);
//! }
//! ```
//!
//! ```compile_fail,E0308
//! use domainx::{StrongOrderId, StrongTradeId, ValidatedTrade};
//!
//! fn accept_order_id(_id: &StrongOrderId) {}
//! fn check(trade: &ValidatedTrade) {
//!     let trade_id: &StrongTradeId = trade.trade_id();
//!     accept_order_id(trade_id);
//! }
//! ```

mod order;
mod trade;

pub use order::{ValidatedOrder, try_validate_order};
pub use trade::{ValidatedTrade, try_validate_trade};

use crate::{
    AssetId, Commission, Decimal, IdentityError, InstrumentKey, InstrumentSpec, StrongTypeError,
    TemporalError, UnixTimeNs, ValidationError,
};
use serde::de::Deserializer;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// 受检领域入口校验失败原因。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DomainValidationError {
    /// 强类型标识或资产代码非法。
    #[error("强类型标识校验失败: {0}")]
    StrongType(#[from] StrongTypeError),
    /// 标的或资产身份校验失败。
    #[error("身份边界校验失败: {0}")]
    Identity(#[from] IdentityError),
    /// 数量、价格或时间不变量校验失败。
    #[error("领域不变量校验失败: {0}")]
    Validation(#[from] ValidationError),
    /// 毫秒与纳秒时间受检换算失败。
    #[error("时间戳受检换算失败: {0}")]
    Temporal(#[from] TemporalError),
    /// 原始 DTO、完整标的身份与标的规格的 `(exchange, symbol)` 不一致。
    #[error("标的身份不一致 ({field}): 期望 {expected:?}, 实际 {actual:?}")]
    InstrumentMismatch {
        /// 冲突字段说明。
        field: &'static str,
        /// 期望的标的键。
        expected: InstrumentKey,
        /// 实际传入的标的键。
        actual: InstrumentKey,
    },
    /// 客户端订单标识非法（存在时不得为空串、纯空白、含首尾空白或控制字符）。
    #[error("client_order_id 存在时不能为空、含首尾空白或控制字符")]
    InvalidClientOrderId,
    /// 平均成交价与已成交数量组合或取值非法。
    #[error("avg_fill_price 不合法: {0}")]
    InvalidAvgFillPrice(String),
    /// 纳秒时间戳顺序不合法（`created_at > updated_at`）。
    #[error("时间顺序不合法: created_at({created_at:?}) 晚于 updated_at({updated_at:?})")]
    InvalidTimeOrder {
        /// 创建时刻。
        created_at: UnixTimeNs,
        /// 更新时刻。
        updated_at: UnixTimeNs,
    },
    /// GTD 截止时刻早于订单创建时刻。
    #[error("GTD 截止时刻({deadline:?}) 早于 created_at({created_at:?})")]
    InvalidGtdDeadline {
        /// 截止时刻。
        deadline: UnixTimeNs,
        /// 创建时刻。
        created_at: UnixTimeNs,
    },
    /// 订单状态与 `quantity`/`filled_quantity`/`remaining_quantity` 关系矛盾。
    #[error("订单状态与数量关系不一致: {0}")]
    InvalidOrderStatusQuantity(String),
    /// 对象内嵌的标的规格与权威品种主数据不一致。
    #[error(
        "内嵌标的规格与权威主数据不匹配: embedded={embedded:?}, authoritative={authoritative:?}"
    )]
    AuthoritativeSpecMismatch {
        /// 对象当前持有的标的规格。
        embedded: Box<InstrumentSpec>,
        /// 权威品种主数据规格。
        authoritative: Box<InstrumentSpec>,
    },
}

/// 严格拒绝未知字段的 `InstrumentKey` 反序列化代理（不破坏存量公开 `InstrumentKey` 兼容性）。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct StrictInstrumentKeyWire {
    exchange: String,
    symbol: String,
}

impl From<StrictInstrumentKeyWire> for InstrumentKey {
    fn from(wire: StrictInstrumentKeyWire) -> Self {
        Self { exchange: wire.exchange, symbol: wire.symbol }
    }
}

/// 严格拒绝未知字段的 `InstrumentSpec` 反序列化代理（用于 `ValidatedOrder`/`ValidatedTrade`）。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct StrictInstrumentSpecWire {
    instrument: StrictInstrumentKeyWire,
    base_asset: AssetId,
    quote_asset: AssetId,
    tick_size: Decimal,
    step_size: Decimal,
    contract_multiplier: Decimal,
}

impl From<StrictInstrumentSpecWire> for InstrumentSpec {
    fn from(wire: StrictInstrumentSpecWire) -> Self {
        Self {
            instrument: wire.instrument.into(),
            base_asset: wire.base_asset,
            quote_asset: wire.quote_asset,
            tick_size: wire.tick_size,
            step_size: wire.step_size,
            contract_multiplier: wire.contract_multiplier,
        }
    }
}

/// 受检订单有效期策略（GTD 截止时刻采用权威 [`UnixTimeNs`]）。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ValidatedTimeInForce {
    /// 持续有效，直到取消。
    Gtc,
    /// 立即成交，否则取消剩余部分。
    Ioc,
    /// 全部立即成交，否则全部取消。
    Fok,
    /// 指定截止时刻（UTC 纳秒，严格晚于或等于订单创建时间）。
    Gtd(UnixTimeNs),
}

struct UnixTimeNsWire(UnixTimeNs);

impl Serialize for UnixTimeNsWire {
    fn serialize<S: serde::ser::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        crate::time::serde_unix_time_ns::serialize(&self.0, serializer)
    }
}

impl<'de> Deserialize<'de> for UnixTimeNsWire {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        crate::time::serde_unix_time_ns::deserialize(deserializer).map(Self)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", content = "value", deny_unknown_fields)]
enum ValidatedTimeInForceWire {
    Gtc,
    Ioc,
    Fok,
    Gtd(UnixTimeNsWire),
}

impl Serialize for ValidatedTimeInForce {
    fn serialize<S: serde::ser::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let wire = match *self {
            Self::Gtc => ValidatedTimeInForceWire::Gtc,
            Self::Ioc => ValidatedTimeInForceWire::Ioc,
            Self::Fok => ValidatedTimeInForceWire::Fok,
            Self::Gtd(ts) => ValidatedTimeInForceWire::Gtd(UnixTimeNsWire(ts)),
        };
        wire.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ValidatedTimeInForce {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = ValidatedTimeInForceWire::deserialize(deserializer)?;
        Ok(match wire {
            ValidatedTimeInForceWire::Gtc => Self::Gtc,
            ValidatedTimeInForceWire::Ioc => Self::Ioc,
            ValidatedTimeInForceWire::Fok => Self::Fok,
            ValidatedTimeInForceWire::Gtd(UnixTimeNsWire(ts)) => Self::Gtd(ts),
        })
    }
}

/// 受检手续费明细（资产强制为规范 [`AssetId`]）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidatedCommission {
    amount: Decimal,
    asset: AssetId,
}

impl ValidatedCommission {
    /// 受检构造手续费明细（校验资产标识合法；允许零或负返佣，由上层业务按场景约束）。
    ///
    /// # Errors
    ///
    /// 当 `asset` 不满足 [`AssetId`] 规范时返回 [`DomainValidationError::StrongType`]。
    pub fn try_new(
        amount: Decimal,
        asset: impl Into<String>,
    ) -> Result<Self, DomainValidationError> {
        let asset = AssetId::try_new(asset)?;
        Ok(Self { amount, asset })
    }

    /// 由已校验的 [`AssetId`] 构造手续费明细。
    #[must_use]
    pub const fn from_parts(amount: Decimal, asset: AssetId) -> Self {
        Self { amount, asset }
    }

    /// 返回手续费金额。
    #[must_use]
    pub const fn amount(&self) -> Decimal {
        self.amount
    }

    /// 返回手续费计价资产标识。
    #[must_use]
    pub const fn asset(&self) -> &AssetId {
        &self.asset
    }

    /// 转换为存量未检 [`Commission`] DTO。
    #[must_use]
    pub fn to_legacy(&self) -> Commission {
        Commission { amount: self.amount, asset: self.asset.as_str().to_string() }
    }
}

impl<'de> Deserialize<'de> for ValidatedCommission {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct ValidatedCommissionWire {
            amount: Decimal,
            asset: AssetId,
        }
        let wire = ValidatedCommissionWire::deserialize(deserializer)?;
        Ok(Self::from_parts(wire.amount, wire.asset))
    }
}
