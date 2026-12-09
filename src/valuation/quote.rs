//! PIT 资格标记与显式方向汇率报价（含系统可用时刻 `available_at` 防未来泄漏）。

use super::{ValuationError, validate_non_empty_meta};
use crate::{AssetId, Decimal, UnixTimeNs};
use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize};

/// 报价的 PIT（Point-in-Time）消费资格标记（禁止用普通布尔值冒充可见性证据）。
///
/// 反序列化强制校验 `evidence_ref` / `reason` 非空且无首尾空白或控制字符。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PitQualification {
    /// 已通过严格 PIT 可消费性核验。
    Qualified {
        /// 可回溯的 PIT 证据引用（非空）。
        evidence_ref: String,
    },
    /// 未通过 PIT 核验或缺少可见性证明。
    Unqualified {
        /// 不合格原因说明（非空）。
        reason: String,
    },
}

impl PitQualification {
    /// 构造已合格的 PIT 标记。
    ///
    /// # Errors
    ///
    /// 当 `evidence_ref` 为空或包含非法空白/控制字符时返回 [`ValuationError::InvalidValuationContext`]。
    pub fn try_qualified(evidence_ref: impl Into<String>) -> Result<Self, ValuationError> {
        let evidence_ref = evidence_ref.into();
        validate_non_empty_meta(&evidence_ref, "evidence_ref")?;
        Ok(Self::Qualified { evidence_ref })
    }

    /// 构造未合格的 PIT 标记。
    ///
    /// # Errors
    ///
    /// 当 `reason` 为空或包含非法空白/控制字符时返回 [`ValuationError::InvalidValuationContext`]。
    pub fn try_unqualified(reason: impl Into<String>) -> Result<Self, ValuationError> {
        let reason = reason.into();
        validate_non_empty_meta(&reason, "reason")?;
        Ok(Self::Unqualified { reason })
    }

    /// 判断是否通过严格 PIT 资格核验。
    #[must_use]
    pub const fn is_qualified(&self) -> bool {
        matches!(self, Self::Qualified { .. })
    }

    pub(crate) fn validate(&self) -> Result<(), ValuationError> {
        match self {
            Self::Qualified { evidence_ref } => {
                validate_non_empty_meta(evidence_ref, "evidence_ref")
            }
            Self::Unqualified { reason } => validate_non_empty_meta(reason, "reason"),
        }
    }
}

impl<'de> Deserialize<'de> for PitQualification {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
        enum PitQualificationWire {
            Qualified { evidence_ref: String },
            Unqualified { reason: String },
        }
        match PitQualificationWire::deserialize(deserializer)? {
            PitQualificationWire::Qualified { evidence_ref } => {
                Self::try_qualified(evidence_ref).map_err(de::Error::custom)
            }
            PitQualificationWire::Unqualified { reason } => {
                Self::try_unqualified(reason).map_err(de::Error::custom)
            }
        }
    }
}

/// 显式方向汇率报价（`1 base_asset = rate quote_asset`）。
///
/// 区分观测/生效时刻 `as_of` 与可选系统消费可用时刻 `available_at`：
/// - 若提供 `available_at`，强制满足 `available_at >= as_of`；
/// - 若 `available_at` 为 `None`，调用方须保证 `as_of` 已是经 PIT 证明的消费可用时刻；
/// - 组合估值时同时检查 `as_of <= ctx.as_of` 与 `available_at <= ctx.as_of`，杜绝晚到报价未来泄漏。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExchangeRateQuote {
    base_asset: AssetId,
    quote_asset: AssetId,
    rate: Decimal,
    #[serde(with = "crate::time::serde_unix_time_ns")]
    as_of: UnixTimeNs,
    #[serde(default, with = "crate::time::serde_unix_time_ns_option")]
    available_at: Option<UnixTimeNs>,
    source_ref: String,
    pit_qualification: PitQualification,
}

impl ExchangeRateQuote {
    /// 受检构造定向汇率报价（未单独区分可用时刻时，`as_of` 即视为经 PIT 证明的消费可用时刻）。
    ///
    /// # Errors
    ///
    /// 当 `base_asset == quote_asset`、`rate <= 0`、`source_ref` 非法或
    /// `pit_qualification` 文本字段非法时返回 [`ValuationError::InvalidValuationContext`]。
    pub fn try_new(
        base_asset: AssetId,
        quote_asset: AssetId,
        rate: Decimal,
        as_of: UnixTimeNs,
        source_ref: impl Into<String>,
        pit_qualification: PitQualification,
    ) -> Result<Self, ValuationError> {
        Self::try_construct(
            base_asset,
            quote_asset,
            rate,
            as_of,
            None,
            source_ref,
            pit_qualification,
        )
    }

    /// 受检构造显式区分观测时刻（`observed_at`）与系统消费可用时刻（`available_at`）的定向汇率报价。
    ///
    /// # Errors
    ///
    /// 当 `available_at < observed_at` 或任一基础字段不合法时返回
    /// [`ValuationError::InvalidValuationContext`]。
    pub fn try_new_with_availability(
        base_asset: AssetId,
        quote_asset: AssetId,
        rate: Decimal,
        observed_at: UnixTimeNs,
        available_at: UnixTimeNs,
        source_ref: impl Into<String>,
        pit_qualification: PitQualification,
    ) -> Result<Self, ValuationError> {
        Self::try_construct(
            base_asset,
            quote_asset,
            rate,
            observed_at,
            Some(available_at),
            source_ref,
            pit_qualification,
        )
    }

    fn try_construct(
        base_asset: AssetId,
        quote_asset: AssetId,
        rate: Decimal,
        as_of: UnixTimeNs,
        available_at: Option<UnixTimeNs>,
        source_ref: impl Into<String>,
        pit_qualification: PitQualification,
    ) -> Result<Self, ValuationError> {
        if base_asset == quote_asset {
            return Err(ValuationError::InvalidValuationContext(format!(
                "同资产 {base_asset} 无需汇率报价（1:1 恒等）"
            )));
        }
        if rate <= Decimal::ZERO {
            return Err(ValuationError::InvalidValuationContext(format!(
                "汇率必须严格为正: {rate}"
            )));
        }
        if let Some(avail) = available_at
            && avail < as_of
        {
            return Err(ValuationError::InvalidValuationContext(format!(
                "系统消费可用时刻 available_at({avail:?}) 不得早于观测时刻 as_of({as_of:?})"
            )));
        }
        let source_ref = source_ref.into();
        validate_non_empty_meta(&source_ref, "source_ref")?;
        pit_qualification.validate()?;
        Ok(Self {
            base_asset,
            quote_asset,
            rate,
            as_of,
            available_at,
            source_ref,
            pit_qualification,
        })
    }

    /// 返回被折算的基础资产。
    #[must_use]
    pub const fn base_asset(&self) -> &AssetId {
        &self.base_asset
    }

    /// 返回目标计价资产。
    #[must_use]
    pub const fn quote_asset(&self) -> &AssetId {
        &self.quote_asset
    }

    /// 返回定向汇率（`quote_asset / base_asset`）。
    #[must_use]
    pub const fn rate(&self) -> Decimal {
        self.rate
    }

    /// 返回报价观测/生效时刻。
    #[must_use]
    pub const fn as_of(&self) -> UnixTimeNs {
        self.as_of
    }

    /// 返回显式系统消费可用时刻（如未单独区分则返回 `None`）。
    #[must_use]
    pub const fn available_at(&self) -> Option<UnixTimeNs> {
        self.available_at
    }

    /// 返回用于严格 PIT 截止比较的有效消费可用时刻（`max(as_of, available_at)`）。
    #[must_use]
    pub fn effective_available_at(&self) -> UnixTimeNs {
        self.available_at.map_or(self.as_of, |avail| self.as_of.max(avail))
    }

    /// 返回报价来源与版本引用。
    #[must_use]
    pub fn source_ref(&self) -> &str {
        &self.source_ref
    }

    /// 返回 PIT 合格性标记。
    #[must_use]
    pub const fn pit_qualification(&self) -> &PitQualification {
        &self.pit_qualification
    }
}

impl<'de> Deserialize<'de> for ExchangeRateQuote {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct ExchangeRateQuoteWire {
            base_asset: AssetId,
            quote_asset: AssetId,
            rate: Decimal,
            #[serde(with = "crate::time::serde_unix_time_ns")]
            as_of: UnixTimeNs,
            #[serde(default, with = "crate::time::serde_unix_time_ns_option")]
            available_at: Option<UnixTimeNs>,
            source_ref: String,
            pit_qualification: PitQualification,
        }
        let wire = ExchangeRateQuoteWire::deserialize(deserializer)?;
        Self::try_construct(
            wire.base_asset,
            wire.quote_asset,
            wire.rate,
            wire.as_of,
            wire.available_at,
            wire.source_ref,
            wire.pit_qualification,
        )
        .map_err(de::Error::custom)
    }
}
