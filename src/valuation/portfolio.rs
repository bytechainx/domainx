//! 跨资产组合估值输出与估值执行函数（`PNL-01` / `PNL-02`）。
// [INPUT]: 依赖估值上下文、原生资产损益、报价与十进制运算。
// [OUTPUT]: 提供组合估值入口、覆盖状态、已估值组合与资产缺口明细。
// [POS]: 执行跨资产估值并校验组合反序列化的不变量。
// [PROTOCOL]: 变更时更新此头部，然后检查 CLAUDE.md

use super::{
    NativeAssetPnL, PitQualification, ValuationContext, ValuationError, ValuedPnL,
    validate_non_empty_meta,
};
use crate::approx::rounding_serde;
use crate::{AssetId, Decimal, RoundingStrategy, UnixTimeNs};
use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// 组合估值覆盖状态。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValuationCoverage {
    /// 所有资产均已完成合格估值，可输出完整组合总损益。
    Complete,
    /// 至少存在一项缺少合格 `PIT` 报价的资产，绝不补零伪造完整总损益。
    Incomplete,
}

/// 单资产未能完成合格估值的原因。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum UnvaluedReason {
    /// 上下文中缺少 `(asset -> report_asset)` 方向汇率报价。
    MissingQuote,
    /// 报价未通过 `PIT` 合格校验。
    UnqualifiedQuote {
        /// 不合格说明。
        reason: String,
    },
    /// 报价观测或可用时刻晚于估值时刻（严格 `PIT` 拒绝未来报价泄漏）。
    FutureQuote {
        /// 违规的未来报价时刻（观测时刻或系统可用时刻）。
        #[serde(with = "crate::time::serde_unix_time_ns")]
        quote_as_of: UnixTimeNs,
        /// 估值截止时刻。
        #[serde(with = "crate::time::serde_unix_time_ns")]
        valuation_as_of: UnixTimeNs,
    },
}

/// 无法完成合格估值的原生资产缺口明细（保留原始金额，绝不补零）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnvaluedAssetEntry {
    asset: AssetId,
    native_amount: Decimal,
    reason: UnvaluedReason,
}

impl UnvaluedAssetEntry {
    /// 返回缺口资产标识。
    #[must_use]
    pub const fn asset(&self) -> &AssetId {
        &self.asset
    }

    /// 返回未折算的原生资产损益金额。
    #[must_use]
    pub const fn native_amount(&self) -> Decimal {
        self.native_amount
    }

    /// 返回无法估值的原因。
    #[must_use]
    pub const fn reason(&self) -> &UnvaluedReason {
        &self.reason
    }
}

impl<'de> Deserialize<'de> for UnvaluedAssetEntry {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct UnvaluedAssetEntryWire {
            asset: AssetId,
            native_amount: Decimal,
            reason: UnvaluedReason,
        }
        let wire = UnvaluedAssetEntryWire::deserialize(deserializer)?;
        match wire.reason {
            UnvaluedReason::MissingQuote => {}
            UnvaluedReason::UnqualifiedQuote { ref reason } => {
                validate_non_empty_meta(reason, "reason").map_err(de::Error::custom)?;
            }
            UnvaluedReason::FutureQuote { quote_as_of, valuation_as_of } => {
                if quote_as_of <= valuation_as_of {
                    return Err(de::Error::custom(format!(
                        "FutureQuote 必须满足 quote_as_of({quote_as_of:?}) > valuation_as_of({valuation_as_of:?})"
                    )));
                }
            }
        }
        Ok(Self { asset: wire.asset, native_amount: wire.native_amount, reason: wire.reason })
    }
}

/// 跨资产组合估值输出（绑定覆盖状态、总损益、已估值明细与缺口明细）。
///
/// 不变量（同时由构造函数与自定义 [`Deserialize`] 强制维护）：
/// - `valued_entries` 与 `unvalued_entries` 内外资产均严格唯一互斥，且 `report_asset` 永不进入 `unvalued_entries`；
/// - 当 `coverage == ValuationCoverage::Complete` 时，`unvalued_entries` 恒为空，且 `total_valued_pnl` 等于明细之和；
/// - 当 `coverage == ValuationCoverage::Incomplete` 时，`unvalued_entries` 恒非空，且 `total_valued_pnl` 恒为 `None`（绝不补零）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortfolioValuation {
    report_asset: AssetId,
    #[serde(with = "crate::time::serde_unix_time_ns")]
    as_of: UnixTimeNs,
    policy_version: String,
    #[serde(with = "rounding_serde")]
    rounding: RoundingStrategy,
    target_scale: Option<u8>,
    coverage: ValuationCoverage,
    total_valued_pnl: Option<Decimal>,
    valued_entries: Vec<ValuedPnL>,
    unvalued_entries: Vec<UnvaluedAssetEntry>,
}

impl PortfolioValuation {
    /// 返回目标报告资产。
    #[must_use]
    pub const fn report_asset(&self) -> &AssetId {
        &self.report_asset
    }

    /// 返回估值时刻。
    #[must_use]
    pub const fn as_of(&self) -> UnixTimeNs {
        self.as_of
    }

    /// 返回估值策略标识。
    #[must_use]
    pub fn policy_version(&self) -> &str {
        &self.policy_version
    }

    /// 返回组合估值所采用的舍入策略。
    #[must_use]
    pub const fn rounding(&self) -> RoundingStrategy {
        self.rounding
    }

    /// 返回组合估值所采用的可选目标小数位。
    #[must_use]
    pub const fn target_scale(&self) -> Option<u8> {
        self.target_scale
    }

    /// 返回估值覆盖状态（`Complete` 或 `Incomplete`）。
    #[must_use]
    pub const fn coverage(&self) -> ValuationCoverage {
        self.coverage
    }

    /// 快捷判断组合估值是否完整覆盖。
    #[must_use]
    pub const fn is_complete(&self) -> bool {
        matches!(self.coverage, ValuationCoverage::Complete)
    }

    /// 返回完整覆盖时的报告资产总损益；若为 `Incomplete` 则恒返回 `None`（绝不补零）。
    #[must_use]
    pub const fn total_valued_pnl(&self) -> Option<Decimal> {
        self.total_valued_pnl
    }

    /// 返回已完成合格估值的单资产明细。
    #[must_use]
    pub fn valued_entries(&self) -> &[ValuedPnL] {
        &self.valued_entries
    }

    /// 返回缺少合格报价或未通过 `PIT` 校验的资产缺口明细。
    #[must_use]
    pub fn unvalued_entries(&self) -> &[UnvaluedAssetEntry] {
        &self.unvalued_entries
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PortfolioValuationWire {
    report_asset: AssetId,
    #[serde(with = "crate::time::serde_unix_time_ns")]
    as_of: UnixTimeNs,
    policy_version: String,
    #[serde(with = "rounding_serde")]
    rounding: RoundingStrategy,
    #[serde(default)]
    target_scale: Option<u8>,
    coverage: ValuationCoverage,
    #[serde(default)]
    total_valued_pnl: Option<Decimal>,
    #[serde(default)]
    valued_entries: Vec<ValuedPnL>,
    #[serde(default)]
    unvalued_entries: Vec<UnvaluedAssetEntry>,
}

impl<'de> Deserialize<'de> for PortfolioValuation {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = PortfolioValuationWire::deserialize(deserializer)?;
        validate_non_empty_meta(&wire.policy_version, "policy_version")
            .map_err(de::Error::custom)?;
        if let Some(scale) = wire.target_scale
            && scale > decimalx::MAX_SCALE
        {
            return Err(de::Error::custom(format!("target_scale({scale}) 超出最大精度")));
        }

        validate_portfolio_entries::<D::Error>(&wire)?;

        match wire.coverage {
            ValuationCoverage::Complete => {
                if !wire.unvalued_entries.is_empty() {
                    return Err(de::Error::custom("Complete 组合估值不允许存在 unvalued_entries"));
                }
                let expected_sum =
                    Decimal::checked_sum(wire.valued_entries.iter().map(ValuedPnL::valued_amount))
                        .map_err(de::Error::custom)?;
                if wire.total_valued_pnl != Some(expected_sum) {
                    return Err(de::Error::custom(format!(
                        "Complete 组合估值总损益不匹配明细之和: 期望 {expected_sum}, 实际 {:?}",
                        wire.total_valued_pnl
                    )));
                }
            }
            ValuationCoverage::Incomplete => {
                if wire.unvalued_entries.is_empty() {
                    return Err(de::Error::custom("Incomplete 组合估值必须提供至少一条缺口明细"));
                }
                if wire.total_valued_pnl.is_some() {
                    return Err(de::Error::custom(
                        "Incomplete 组合估值不得输出 total_valued_pnl（禁止补零伪造完整总值）",
                    ));
                }
            }
        }
        Ok(Self {
            report_asset: wire.report_asset,
            as_of: wire.as_of,
            policy_version: wire.policy_version,
            rounding: wire.rounding,
            target_scale: wire.target_scale,
            coverage: wire.coverage,
            total_valued_pnl: wire.total_valued_pnl,
            valued_entries: wire.valued_entries,
            unvalued_entries: wire.unvalued_entries,
        })
    }
}

fn validate_portfolio_entries<E: de::Error>(wire: &PortfolioValuationWire) -> Result<(), E> {
    let mut seen_assets = BTreeSet::new();
    for entry in &wire.valued_entries {
        if entry.report_asset() != &wire.report_asset
            || entry.as_of() != wire.as_of
            || entry.rounding() != wire.rounding
            || entry.target_scale() != wire.target_scale
        {
            return Err(E::custom("ValuedPnL 明细与组合报告资产、估值时刻或舍入精度策略不一致"));
        }
        if !seen_assets.insert(entry.native_asset()) {
            return Err(E::custom(format!(
                "valued_entries 存在重复资产: {}",
                entry.native_asset()
            )));
        }
    }
    for unvalued in &wire.unvalued_entries {
        if unvalued.asset() == &wire.report_asset {
            return Err(E::custom(format!(
                "报告资产 {} 不得进入 unvalued_entries",
                wire.report_asset
            )));
        }
        if !seen_assets.insert(unvalued.asset()) {
            return Err(E::custom(format!(
                "资产 {} 在 valued_entries 与 unvalued_entries 中重复或重叠",
                unvalued.asset()
            )));
        }
        if let UnvaluedReason::FutureQuote { quote_as_of, valuation_as_of } = unvalued.reason()
            && (*quote_as_of <= *valuation_as_of || *valuation_as_of != wire.as_of)
        {
            return Err(E::custom(
                "FutureQuote 的 valuation_as_of 必须等于组合 as_of 且 quote_as_of > valuation_as_of",
            ));
        }
    }
    Ok(())
}

/// 对多资产原生损益按 [`ValuationContext`] 执行严格跨资产组合估值（`PNL-01` / `PNL-02`）。
///
/// 1. 先按相同原生资产受检聚合（不发生跨资产裸加）；
/// 2. 与 `ctx.report_asset()` 相同的资产直接 1:1 计入报告资产；
/// 3. 其余资产查找 `(asset -> report_asset)` 定向报价，校验 `effective_available_at <= ctx.as_of`
///    （同时阻断未来观测与晚到可用泄漏）且 `PitQualification::Qualified` 后做受检乘法与可选单次缩放；
/// 4. 任一资产缺报价、未合格或报价晚于估值时点时，返回 `Incomplete` 且 `total_valued_pnl = None`。
///
/// # Errors
///
/// 当同资产累加、汇率换算、缩放或组合汇总发生十进制溢出时返回 [`ValuationError::Decimal`]。
pub fn value_portfolio(
    items: &[NativeAssetPnL],
    ctx: &ValuationContext,
) -> Result<PortfolioValuation, ValuationError> {
    let mut aggregated: BTreeMap<AssetId, Decimal> = BTreeMap::new();
    for item in items {
        let entry = aggregated.entry(item.asset().clone()).or_insert(Decimal::ZERO);
        *entry = entry.checked_add(item.amount())?;
    }

    let mut valued_entries = Vec::new();
    let mut unvalued_entries = Vec::new();

    for (asset, native_amount) in aggregated {
        if &asset == ctx.report_asset() {
            valued_entries.push(value_report_asset(asset, native_amount, ctx)?);
            continue;
        }

        let Some(quote) = ctx.find_quote(&asset) else {
            unvalued_entries.push(UnvaluedAssetEntry {
                asset,
                native_amount,
                reason: UnvaluedReason::MissingQuote,
            });
            continue;
        };

        let effective_ts = quote.effective_available_at();
        if effective_ts > ctx.as_of() {
            unvalued_entries.push(UnvaluedAssetEntry {
                asset,
                native_amount,
                reason: UnvaluedReason::FutureQuote {
                    quote_as_of: effective_ts,
                    valuation_as_of: ctx.as_of(),
                },
            });
            continue;
        }

        match quote.pit_qualification() {
            PitQualification::Qualified { evidence_ref } => {
                let raw_valued = native_amount.checked_mul(quote.rate())?;
                let valued_amount = match ctx.target_scale() {
                    Some(scale) => raw_valued.checked_rescale(scale, ctx.rounding())?,
                    None => raw_valued,
                };
                valued_entries.push(ValuedPnL {
                    native_asset: asset,
                    native_amount,
                    report_asset: ctx.report_asset().clone(),
                    valued_amount,
                    as_of: ctx.as_of(),
                    rounding: ctx.rounding(),
                    target_scale: ctx.target_scale(),
                    applied_rate: Some(quote.rate()),
                    evidence_ref: Some(evidence_ref.clone()),
                });
            }
            PitQualification::Unqualified { reason } => {
                unvalued_entries.push(UnvaluedAssetEntry {
                    asset,
                    native_amount,
                    reason: UnvaluedReason::UnqualifiedQuote { reason: reason.clone() },
                });
            }
        }
    }

    let (coverage, total_valued_pnl) = if unvalued_entries.is_empty() {
        let total = Decimal::checked_sum(valued_entries.iter().map(ValuedPnL::valued_amount))?;
        (ValuationCoverage::Complete, Some(total))
    } else {
        (ValuationCoverage::Incomplete, None)
    };

    Ok(PortfolioValuation {
        report_asset: ctx.report_asset().clone(),
        as_of: ctx.as_of(),
        policy_version: ctx.policy_version().to_string(),
        rounding: ctx.rounding(),
        target_scale: ctx.target_scale(),
        coverage,
        total_valued_pnl,
        valued_entries,
        unvalued_entries,
    })
}

fn value_report_asset(
    asset: AssetId,
    native_amount: Decimal,
    ctx: &ValuationContext,
) -> Result<ValuedPnL, ValuationError> {
    let valued_amount = match ctx.target_scale() {
        Some(scale) => native_amount.checked_rescale(scale, ctx.rounding())?,
        None => native_amount,
    };
    Ok(ValuedPnL {
        native_asset: asset,
        native_amount,
        report_asset: ctx.report_asset().clone(),
        valued_amount,
        as_of: ctx.as_of(),
        rounding: ctx.rounding(),
        target_scale: ctx.target_scale(),
        applied_rate: None,
        evidence_ref: None,
    })
}
