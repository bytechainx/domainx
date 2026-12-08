//! 强类型交易标识、资产标识与标的规格校验。
//!
//! 本模块与 [`crate::OrderId`] 等既有字符串别名并存，提供零破坏的强类型演进面：
//! - 5 个强类型 ID newtype（[`StrongOrderId`]、[`StrongTradeId`]、[`StrongPositionId`]、
//!   [`StrongReportId`]、[`StrongPortfolioId`]）均强制非空受检构造，且彼此不可隐式转换；
//! - [`AssetId`] 支持 `1..=32` 位 ASCII 大写字母/数字/`_`/`-`，不截断 4+ 字符加密资产（如 `USDT`/`1000PEPE`）；
//! - [`InstrumentSpec`] 与 [`validate_price_tick`] / [`validate_qty_step`] 提供精确十进制步进对齐校验。
//!
//! # 编译期类型隔离
//!
//! 不同强类型 ID 之间不能隐式转换或跨类型传参：
//!
//! ```compile_fail
//! use domainx::{StrongOrderId, StrongTradeId};
//!
//! fn accept_order_id(_id: StrongOrderId) {}
//! let trade_id = StrongTradeId::try_new("trade-1").unwrap();
//! accept_order_id(trade_id);
//! ```
//!
//! ```compile_fail
//! use domainx::{StrongPortfolioId, StrongPositionId};
//!
//! let pos_id = StrongPositionId::try_new("pos-1").unwrap();
//! let _pf_id: StrongPortfolioId = pos_id.into();
//! ```
//!
//! 私有字段不能绕过受检构造器：
//!
//! ```compile_fail
//! use domainx::StrongOrderId;
//!
//! let _ = StrongOrderId("raw".to_string());
//! ```

use crate::{Decimal, InstrumentKey, ValidationError};
use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use thiserror::Error;

/// [`AssetId`] 允许的最大 ASCII 字节长度。
pub const ASSET_ID_MAX_LEN: usize = 32;

/// 强类型标识或资产代码构造失败原因。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum StrongTypeError {
    /// 标识为空或仅包含空白字符。
    #[error("{kind} 不能为空或纯空白")]
    EmptyIdentifier {
        /// 标识类型名称。
        kind: &'static str,
    },
    /// 标识包含前后空白或控制字符。
    #[error("{kind} 不允许前后空白或控制字符")]
    InvalidIdentifier {
        /// 标识类型名称。
        kind: &'static str,
    },
    /// 资产标识不符合 `1..=32` 位 ASCII 大写字母/数字/`_`/`-` 规范。
    #[error("非法资产标识（须为 1..=32 位 ASCII 大写字母/数字/_/-）: {0:?}")]
    InvalidAssetId(String),
}

fn validate_strong_id(raw: &str, kind: &'static str) -> Result<(), StrongTypeError> {
    if raw.is_empty() || raw.trim().is_empty() {
        return Err(StrongTypeError::EmptyIdentifier { kind });
    }
    if raw.trim() != raw || raw.chars().any(char::is_control) {
        return Err(StrongTypeError::InvalidIdentifier { kind });
    }
    Ok(())
}

macro_rules! define_strong_id {
    ($(#[$meta:meta])* $name:ident, $kind:literal) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            /// 受检构造非空强类型标识（拒绝空串、纯空白、首尾空白与控制字符）。
            ///
            /// # Errors
            ///
            /// 当输入为空串、包含首尾空白或控制字符时返回 [`StrongTypeError`]。
            pub fn try_new(value: impl Into<String>) -> Result<Self, StrongTypeError> {
                let raw = value.into();
                validate_strong_id(&raw, $kind)?;
                Ok(Self(raw))
            }

            /// 返回底层字符串切片。
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }

            /// 消费自身并取出底层字符串。
            #[must_use]
            pub fn into_inner(self) -> String {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }

        impl FromStr for $name {
            type Err = StrongTypeError;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Self::try_new(s)
            }
        }

        impl TryFrom<String> for $name {
            type Error = StrongTypeError;

            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::try_new(value)
            }
        }

        impl TryFrom<&str> for $name {
            type Error = StrongTypeError;

            fn try_from(value: &str) -> Result<Self, Self::Error> {
                Self::try_new(value)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let raw = String::deserialize(deserializer)?;
                Self::try_new(raw).map_err(de::Error::custom)
            }
        }
    };
}

define_strong_id!(
    /// 强类型订单标识（非空受检构造；与 [`StrongTradeId`] 等互不可隐式转换）。
    ///
    /// ```compile_fail
    /// use domainx::{StrongOrderId, StrongReportId};
    ///
    /// let order_id = StrongOrderId::try_new("ord-1").unwrap();
    /// let _report_id: StrongReportId = order_id.into();
    /// ```
    StrongOrderId,
    "StrongOrderId"
);

define_strong_id!(
    /// 强类型成交标识（非空受检构造；与 [`StrongOrderId`] 等互不可隐式转换）。
    StrongTradeId,
    "StrongTradeId"
);

define_strong_id!(
    /// 强类型持仓标识（非空受检构造；与 [`StrongPortfolioId`] 等互不可隐式转换）。
    StrongPositionId,
    "StrongPositionId"
);

define_strong_id!(
    /// 强类型执行回报标识（非空受检构造；与 [`StrongOrderId`] 等互不可隐式转换）。
    StrongReportId,
    "StrongReportId"
);

define_strong_id!(
    /// 强类型投资组合标识（非空受检构造；与 [`StrongPositionId`] 等互不可隐式转换）。
    StrongPortfolioId,
    "StrongPortfolioId"
);

/// 强类型资产标识（支持 `1..=32` 位 ASCII 大写字母、数字、`_`、`-`）。
///
/// 完整承载法币与多字符加密资产代码（如 `"USD"`、`"USDT"`、`"USDC"`、`"WBTC"`、`"1000PEPE"`），
/// 不会像 3 字节 ISO-4217 类型那样发生截断。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct AssetId(String);

impl AssetId {
    /// 受检构造资产标识（仅允许 `1..=32` 位 `[A-Z0-9_-]`，拒绝空串、空白、小写与非法字符）。
    ///
    /// # Errors
    ///
    /// 当输入为空、超过 32 字节或包含非 `[A-Z0-9_-]` 字符时返回 [`StrongTypeError::InvalidAssetId`]。
    pub fn try_new(value: impl Into<String>) -> Result<Self, StrongTypeError> {
        let raw = value.into();
        let bytes = raw.as_bytes();
        if bytes.is_empty()
            || bytes.len() > ASSET_ID_MAX_LEN
            || !bytes
                .iter()
                .all(|&b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        {
            return Err(StrongTypeError::InvalidAssetId(raw));
        }
        Ok(Self(raw))
    }

    /// 返回底层资产代码切片。
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// 消费自身并取出底层字符串。
    #[must_use]
    pub fn into_inner(self) -> String {
        self.0
    }
}

impl fmt::Display for AssetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for AssetId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl FromStr for AssetId {
    type Err = StrongTypeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::try_new(s)
    }
}

impl TryFrom<String> for AssetId {
    type Error = StrongTypeError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::try_new(value)
    }
}

impl TryFrom<&str> for AssetId {
    type Error = StrongTypeError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::try_new(value)
    }
}

impl<'de> Deserialize<'de> for AssetId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::try_new(raw).map_err(de::Error::custom)
    }
}

/// 交易标的静态规格（最小变动价位、数量步进与合约乘数）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstrumentSpec {
    /// 跨层标的标识（`exchange` + `symbol`）。
    pub instrument: InstrumentKey,
    /// 基础资产（如 `BTC`、`WBTC`、`1000PEPE`）。
    pub base_asset: AssetId,
    /// 计价资产（如 `USD`、`USDT`、`USDC`）。
    pub quote_asset: AssetId,
    /// 最小价格变动单位（必须严格为正）。
    pub tick_size: Decimal,
    /// 最小数量步进单位（必须严格为正）。
    pub step_size: Decimal,
    /// 合约乘数（现货通常为 `1`，必须严格为正）。
    pub contract_multiplier: Decimal,
}

impl InstrumentSpec {
    /// 校验标的规格本身的数值不变量（`tick_size`、`step_size`、`contract_multiplier` 均须严格为正）。
    ///
    /// # Errors
    ///
    /// 当 `tick_size`、`step_size` 或 `contract_multiplier` 非正时返回 [`ValidationError`]。
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.tick_size <= Decimal::ZERO {
            return Err(ValidationError::Price(format!(
                "tick_size 必须严格为正: {}",
                self.tick_size
            )));
        }
        if self.step_size <= Decimal::ZERO {
            return Err(ValidationError::Quantity(
                format!("step_size 必须严格为正: {}", self.step_size),
                None,
            ));
        }
        if self.contract_multiplier <= Decimal::ZERO {
            return Err(ValidationError::Quantity(
                format!("contract_multiplier 必须严格为正: {}", self.contract_multiplier),
                None,
            ));
        }
        Ok(())
    }
}

/// 校验价格为正数且为 `spec.tick_size` 的精确整数倍。
///
/// # Errors
///
/// 当 `spec.tick_size` 或 `price` 非正，或 `price` 不是 `spec.tick_size` 的精确整数倍时返回 [`ValidationError::Price`]。
pub fn validate_price_tick(price: Decimal, spec: &InstrumentSpec) -> Result<(), ValidationError> {
    if spec.tick_size <= Decimal::ZERO {
        return Err(ValidationError::Price(format!("tick_size 必须严格为正: {}", spec.tick_size)));
    }
    if price <= Decimal::ZERO {
        return Err(ValidationError::Price(format!("price 必须严格为正: {price}")));
    }
    if !is_positive_exact_multiple(price, spec.tick_size) {
        return Err(ValidationError::Price(format!(
            "price({price}) 未按 tick_size({}) 对齐为整数倍",
            spec.tick_size
        )));
    }
    Ok(())
}

/// 校验数量为正数且为 `spec.step_size` 的精确整数倍。
///
/// # Errors
///
/// 当 `spec.step_size` 或 `qty` 非正，或 `qty` 不是 `spec.step_size` 的精确整数倍时返回 [`ValidationError::Quantity`]。
pub fn validate_qty_step(qty: Decimal, spec: &InstrumentSpec) -> Result<(), ValidationError> {
    if spec.step_size <= Decimal::ZERO {
        return Err(ValidationError::Quantity(
            format!("step_size 必须严格为正: {}", spec.step_size),
            None,
        ));
    }
    if qty <= Decimal::ZERO {
        return Err(ValidationError::Quantity(format!("qty 必须严格为正: {qty}"), None));
    }
    if !is_positive_exact_multiple(qty, spec.step_size) {
        return Err(ValidationError::Quantity(
            format!("qty({qty}) 未按 step_size({}) 对齐为整数倍", spec.step_size),
            None,
        ));
    }
    Ok(())
}

/// 判断两个严格正数 `Decimal` 是否满足 `value = k * step`（`k` 为正整数），全程零溢出。
fn is_positive_exact_multiple(value: Decimal, step: Decimal) -> bool {
    let v = value.normalize();
    let s = step.normalize();
    if v.mantissa() <= 0 || s.mantissa() <= 0 {
        return false;
    }
    // 归一化后两数尾数均无尾随零：若 v 的小数位更深，分母含因子 10 而分子不含因子 10，绝无可能整除。
    if v.scale() > s.scale() {
        return false;
    }

    let mv = v.mantissa().unsigned_abs();
    let ms = s.mantissa().unsigned_abs();
    let diff = u32::from(s.scale() - v.scale());

    let mut rem = mv % ms;
    for _ in 0..diff {
        if rem == 0 {
            return true;
        }
        rem = mul10_mod(rem, ms);
    }
    rem == 0
}

/// 在 `a < m`、`b < m` 且 `m <= i128::MAX as u128` 条件下无溢出计算 `(a + b) % m`。
const fn add_mod(a: u128, b: u128, m: u128) -> u128 {
    let sum = a + b;
    if sum >= m { sum - m } else { sum }
}

/// 在 `r < m` 且 `m <= i128::MAX as u128` 条件下无溢出计算 `(r * 10) % m`。
const fn mul10_mod(r: u128, m: u128) -> u128 {
    let r2 = add_mod(r, r, m);
    let r4 = add_mod(r2, r2, m);
    let r8 = add_mod(r4, r4, m);
    add_mod(r8, r2, m)
}
