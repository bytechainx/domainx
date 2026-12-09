//! 跨资产组合估值与严格 PIT 报价上下文（TC-004 / GSTS §5.5 / PNL-01..02）。
//!
//! 本模块实现：
//! - [`PitQualification`] 与 [`ExchangeRateQuote`]：显式定向汇率报价（`1 base = rate quote`）、
//!   系统消费可用时刻 `available_at` 及严格 PIT 可消费性证据标记；
//! - [`ValuationContext`]：绑定报告资产、估值时刻 [`UnixTimeNs`]、估值策略、舍入规则与报价表；
//! - [`NativeAssetPnL`]、[`ValuedPnL`] 与 [`PortfolioValuation`] / [`value_portfolio`]：
//!   跨资产裸加拒绝，缺合格报价或出现未来报价时返回 [`ValuationCoverage::Incomplete`] 且
//!   `total_valued_pnl()` 为 `None`，绝不补零。

mod portfolio;
mod quote;

pub use portfolio::{
    PortfolioValuation, UnvaluedAssetEntry, UnvaluedReason, ValuationCoverage, value_portfolio,
};
pub use quote::{ExchangeRateQuote, PitQualification};

use crate::approx::rounding_serde;
use crate::{
    AssetId, Decimal, DecimalError, InstrumentKey, ProductLine, RoundingStrategy, UnixTimeNs,
    ValidationError,
};
use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use thiserror::Error;

/// 量纲换算、合约名义价值计算或跨资产估值失败原因。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ValuationError {
    /// 禁止跨资产裸加或裸减。
    #[error("禁止跨资产直接运算: 左侧资产 {left} 与右侧资产 {right} 不一致")]
    CrossAssetAdditionRejected {
        /// 左侧资产标识。
        left: AssetId,
        /// 右侧资产标识。
        right: AssetId,
    },
    /// 十进制精确运算溢出、除零或超出最大精度。
    #[error("十进制运算失败: {0}")]
    Decimal(#[from] DecimalError),
    /// 标的规格数值不变量校验失败。
    #[error("标的规格校验失败: {0}")]
    SpecValidation(#[from] ValidationError),
    /// 产品线与所调用的具名合约算子不匹配。
    #[error("产品线 {actual} 不允许调用 {expected} 算子")]
    ProductLineMismatch {
        /// 期望的产品线说明。
        expected: &'static str,
        /// 实际传入的产品线。
        actual: ProductLine,
    },
    /// 标的身份与标的规格的 `(exchange, symbol)` 不一致。
    #[error("标的身份与规格不匹配: 身份={identity:?}, 规格={spec:?}")]
    InstrumentSpecMismatch {
        /// 标的身份投影键。
        identity: InstrumentKey,
        /// 规格中的标的键。
        spec: InstrumentKey,
    },
    /// 算子输入数值不在合法业务定义域内（如负张数、非正合约面值或非正价格）。
    #[error("输入参数 {field} 非法: {reason}")]
    InvalidInput {
        /// 字段名称。
        field: &'static str,
        /// 原因说明。
        reason: String,
    },
    /// 估值上下文或报价字段非法（空引用、非正汇率、同资产自报价或重复报价）。
    #[error("估值上下文配置非法: {0}")]
    InvalidValuationContext(String),
}

pub(crate) fn validate_non_empty_meta(
    raw: &str,
    field: &'static str,
) -> Result<(), ValuationError> {
    if raw.is_empty()
        || raw.trim().is_empty()
        || raw.trim() != raw
        || raw.chars().any(char::is_control)
    {
        return Err(ValuationError::InvalidValuationContext(format!(
            "{field} 不能为空、含首尾空白或控制字符"
        )));
    }
    Ok(())
}

/// 跨资产组合估值上下文（绑定报告资产、估值时刻、策略版本、舍入规则与汇率报价表）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValuationContext {
    report_asset: AssetId,
    #[serde(with = "crate::time::serde_unix_time_ns")]
    as_of: UnixTimeNs,
    policy_version: String,
    #[serde(with = "rounding_serde")]
    rounding: RoundingStrategy,
    target_scale: Option<u8>,
    quotes: Vec<ExchangeRateQuote>,
}

impl ValuationContext {
    /// 受检构造估值上下文。
    ///
    /// # Errors
    ///
    /// 当 `policy_version` 非法、`target_scale > 18` 或同一 `(base_asset, quote_asset)`
    /// 存在重复冲突报价时返回 [`ValuationError::InvalidValuationContext`]。
    pub fn try_new(
        report_asset: AssetId,
        as_of: UnixTimeNs,
        policy_version: impl Into<String>,
        rounding: RoundingStrategy,
        target_scale: Option<u8>,
        quotes: Vec<ExchangeRateQuote>,
    ) -> Result<Self, ValuationError> {
        let policy_version = policy_version.into();
        validate_non_empty_meta(&policy_version, "policy_version")?;
        if let Some(scale) = target_scale
            && scale > decimalx::MAX_SCALE
        {
            return Err(ValuationError::InvalidValuationContext(format!(
                "target_scale({scale}) 超出最大精度 {}",
                decimalx::MAX_SCALE
            )));
        }
        let mut seen = BTreeSet::new();
        for q in &quotes {
            let pair = (q.base_asset().as_str().to_string(), q.quote_asset().as_str().to_string());
            if !seen.insert(pair) {
                return Err(ValuationError::InvalidValuationContext(format!(
                    "存在重复汇率报价方向: {} -> {}",
                    q.base_asset(),
                    q.quote_asset()
                )));
            }
        }
        Ok(Self { report_asset, as_of, policy_version, rounding, target_scale, quotes })
    }

    /// 返回目标报告资产。
    #[must_use]
    pub const fn report_asset(&self) -> &AssetId {
        &self.report_asset
    }

    /// 返回估值时点（严格 PIT 截止时刻）。
    #[must_use]
    pub const fn as_of(&self) -> UnixTimeNs {
        self.as_of
    }

    /// 返回估值策略标识。
    #[must_use]
    pub fn policy_version(&self) -> &str {
        &self.policy_version
    }

    /// 返回目标精度舍入策略。
    #[must_use]
    pub const fn rounding(&self) -> RoundingStrategy {
        self.rounding
    }

    /// 返回可选目标输出小数位。
    #[must_use]
    pub const fn target_scale(&self) -> Option<u8> {
        self.target_scale
    }

    /// 返回已注册的汇率报价切片。
    #[must_use]
    pub fn quotes(&self) -> &[ExchangeRateQuote] {
        &self.quotes
    }

    /// 按本估值上下文对一组原生资产盈亏执行严格跨资产组合估值（`PNL-01` / `PNL-02`）。
    ///
    /// # Errors
    ///
    /// 当同资产汇总、汇率乘法、目标精度缩放或合计累加发生十进制溢出时返回 [`ValuationError::Decimal`]。
    pub fn evaluate_portfolio(
        &self,
        items: &[NativeAssetPnL],
    ) -> Result<PortfolioValuation, ValuationError> {
        value_portfolio(items, self)
    }

    pub(crate) fn find_quote(&self, source_asset: &AssetId) -> Option<&ExchangeRateQuote> {
        self.quotes
            .iter()
            .find(|q| q.base_asset() == source_asset && q.quote_asset() == &self.report_asset)
    }
}

impl<'de> Deserialize<'de> for ValuationContext {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct ValuationContextWire {
            report_asset: AssetId,
            #[serde(with = "crate::time::serde_unix_time_ns")]
            as_of: UnixTimeNs,
            policy_version: String,
            #[serde(with = "rounding_serde")]
            rounding: RoundingStrategy,
            #[serde(default)]
            target_scale: Option<u8>,
            #[serde(default)]
            quotes: Vec<ExchangeRateQuote>,
        }
        let wire = ValuationContextWire::deserialize(deserializer)?;
        Self::try_new(
            wire.report_asset,
            wire.as_of,
            wire.policy_version,
            wire.rounding,
            wire.target_scale,
            wire.quotes,
        )
        .map_err(de::Error::custom)
    }
}

/// 原生资产计价损益（允许正、零或负值；禁止跨资产裸加）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeAssetPnL {
    asset: AssetId,
    amount: Decimal,
}

impl NativeAssetPnL {
    /// 构造原资产损益项。
    #[must_use]
    pub const fn new(asset: AssetId, amount: Decimal) -> Self {
        Self { asset, amount }
    }

    /// 返回原生计价资产。
    #[must_use]
    pub const fn asset(&self) -> &AssetId {
        &self.asset
    }

    /// 返回原生损益金额。
    #[must_use]
    pub const fn amount(&self) -> Decimal {
        self.amount
    }

    /// 同资产损益受检累加；跨资产直接拒绝（`UNIT-03`）。
    ///
    /// # Errors
    ///
    /// 当资产不一致时返回 [`ValuationError::CrossAssetAdditionRejected`]；
    /// 溢出时返回 [`ValuationError::Decimal`]。
    pub fn checked_add(&self, other: &Self) -> Result<Self, ValuationError> {
        if self.asset != other.asset {
            return Err(ValuationError::CrossAssetAdditionRejected {
                left: self.asset.clone(),
                right: other.asset.clone(),
            });
        }
        let sum = self.amount.checked_add(other.amount)?;
        Ok(Self { asset: self.asset.clone(), amount: sum })
    }

    /// 同资产损益受检相减；跨资产直接拒绝。
    ///
    /// # Errors
    ///
    /// 当资产不一致时返回 [`ValuationError::CrossAssetAdditionRejected`]；
    /// 溢出时返回 [`ValuationError::Decimal`]。
    pub fn checked_sub(&self, other: &Self) -> Result<Self, ValuationError> {
        if self.asset != other.asset {
            return Err(ValuationError::CrossAssetAdditionRejected {
                left: self.asset.clone(),
                right: other.asset.clone(),
            });
        }
        let diff = self.amount.checked_sub(other.amount)?;
        Ok(Self { asset: self.asset.clone(), amount: diff })
    }
}

impl<'de> Deserialize<'de> for NativeAssetPnL {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct NativeAssetPnLWire {
            asset: AssetId,
            amount: Decimal,
        }
        let wire = NativeAssetPnLWire::deserialize(deserializer)?;
        Ok(Self::new(wire.asset, wire.amount))
    }
}

/// 已折算到目标报告资产的单资产估值损益明细。
///
/// 反序列化强制依 `rounding` 与 `target_scale` 重算 `native_amount * applied_rate`
/// 并核对 `valued_amount` 精确相等，彻底阻断伪造折算或静默归零攻击。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValuedPnL {
    pub(crate) native_asset: AssetId,
    pub(crate) native_amount: Decimal,
    pub(crate) report_asset: AssetId,
    pub(crate) valued_amount: Decimal,
    #[serde(with = "crate::time::serde_unix_time_ns")]
    pub(crate) as_of: UnixTimeNs,
    #[serde(with = "rounding_serde")]
    pub(crate) rounding: RoundingStrategy,
    pub(crate) target_scale: Option<u8>,
    pub(crate) applied_rate: Option<Decimal>,
    pub(crate) evidence_ref: Option<String>,
}

impl ValuedPnL {
    /// 返回原生资产标识。
    #[must_use]
    pub const fn native_asset(&self) -> &AssetId {
        &self.native_asset
    }

    /// 返回折算前的原生损益金额。
    #[must_use]
    pub const fn native_amount(&self) -> Decimal {
        self.native_amount
    }

    /// 返回目标报告资产标识。
    #[must_use]
    pub const fn report_asset(&self) -> &AssetId {
        &self.report_asset
    }

    /// 返回折算后的报告资产损益金额。
    #[must_use]
    pub const fn valued_amount(&self) -> Decimal {
        self.valued_amount
    }

    /// 返回估值时刻。
    #[must_use]
    pub const fn as_of(&self) -> UnixTimeNs {
        self.as_of
    }

    /// 返回折算缩放所用的舍入策略。
    #[must_use]
    pub const fn rounding(&self) -> RoundingStrategy {
        self.rounding
    }

    /// 返回折算缩放的可选目标小数位。
    #[must_use]
    pub const fn target_scale(&self) -> Option<u8> {
        self.target_scale
    }

    /// 返回所用汇率（同资产恒等映射时为 `None`）。
    #[must_use]
    pub const fn applied_rate(&self) -> Option<Decimal> {
        self.applied_rate
    }

    /// 返回报价的 PIT 证据引用（同资产恒等映射时为 `None`）。
    #[must_use]
    pub fn evidence_ref(&self) -> Option<&str> {
        self.evidence_ref.as_deref()
    }
}

impl<'de> Deserialize<'de> for ValuedPnL {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct ValuedPnLWire {
            native_asset: AssetId,
            native_amount: Decimal,
            report_asset: AssetId,
            valued_amount: Decimal,
            #[serde(with = "crate::time::serde_unix_time_ns")]
            as_of: UnixTimeNs,
            #[serde(with = "rounding_serde")]
            rounding: RoundingStrategy,
            #[serde(default)]
            target_scale: Option<u8>,
            #[serde(default)]
            applied_rate: Option<Decimal>,
            #[serde(default)]
            evidence_ref: Option<String>,
        }
        let wire = ValuedPnLWire::deserialize(deserializer)?;
        let expected_raw = if wire.native_asset == wire.report_asset {
            if wire.applied_rate.is_some() || wire.evidence_ref.is_some() {
                return Err(de::Error::custom(
                    "同资产恒等映射的 ValuedPnL 不得附带外部 applied_rate 或 evidence_ref",
                ));
            }
            wire.native_amount
        } else {
            let Some(rate) = wire.applied_rate else {
                return Err(de::Error::custom("跨资产 ValuedPnL 必须携带正汇率 applied_rate"));
            };
            if rate <= Decimal::ZERO {
                return Err(de::Error::custom(format!("applied_rate 必须严格为正: {rate}")));
            }
            let Some(ref ev) = wire.evidence_ref else {
                return Err(de::Error::custom("跨资产 ValuedPnL 必须携带非空 evidence_ref"));
            };
            validate_non_empty_meta(ev, "evidence_ref").map_err(de::Error::custom)?;
            wire.native_amount.checked_mul(rate).map_err(de::Error::custom)?
        };
        let expected_valued = match wire.target_scale {
            Some(scale) => {
                expected_raw.checked_rescale(scale, wire.rounding).map_err(de::Error::custom)?
            }
            None => expected_raw,
        };
        if wire.valued_amount != expected_valued {
            return Err(de::Error::custom(format!(
                "ValuedPnL 折算金额算术不一致: 期望 {expected_valued}, 实际 {}",
                wire.valued_amount
            )));
        }
        Ok(Self {
            native_asset: wire.native_asset,
            native_amount: wire.native_amount,
            report_asset: wire.report_asset,
            valued_amount: wire.valued_amount,
            as_of: wire.as_of,
            rounding: wire.rounding,
            target_scale: wire.target_scale,
            applied_rate: wire.applied_rate,
            evidence_ref: wire.evidence_ref,
        })
    }
}
