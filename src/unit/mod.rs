//! 比率单位换算、绑定资产金额与具名合约名义价值算子（TC-006 / UNIT-01..05）。
//!
//! 本模块实现：
//! - [`RateUnit`] / [`RateValue`] / [`convert_rate_unit`]：`ratio`/`percent`/`bp` 精确十进制换算；
//! - [`AssetAmount`]：绑定 [`AssetId`]，同资产受检加减，跨资产裸加强制拒绝（`UNIT-03`）；
//! - [`spot_notional`]、[`linear_contract_notional`] / [`linear_contract_notional_with_spec`]
//!   与 [`inverse_contract_exposure`] / [`inverse_contract_exposure_with_spec`]（`UNIT-04..05`）。

mod notional;
pub use notional::{
    InverseContractExposure, inverse_contract_exposure, inverse_contract_exposure_with_spec,
    linear_contract_notional, linear_contract_notional_with_spec, spot_notional,
};

use crate::{AssetId, Decimal, DecimalError, ValuationError};
use serde::de::Deserializer;
use serde::{Deserialize, Serialize};

/// 比率量纲单位（`1 ratio = 100 percent = 10_000 bp`）。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RateUnit {
    /// 无量纲小数比率（如 `0.0001`）。
    Ratio,
    /// 百分比（如 `0.01%` 记为 `0.01`）。
    Percent,
    /// 基点（`bp`，`1 bp = 0.01% = 0.0001 ratio`）。
    #[serde(rename = "bp")]
    BasisPoint,
}

impl RateUnit {
    const fn exponent(self) -> i8 {
        match self {
            Self::Ratio => 0,
            Self::Percent => -2,
            Self::BasisPoint => -4,
        }
    }
}

/// 精确转换比率单位（`UNIT-01` / `UNIT-02`：零浮点运算、零隐式舍入）。
///
/// # Errors
///
/// 当十进制缩放超出 `Decimal` 表示范围（`i128` 尾数溢出或 `scale > MAX_SCALE`）时返回
/// [`ValuationError::Decimal`]。
pub fn convert_rate_unit(
    value: Decimal,
    from: RateUnit,
    to: RateUnit,
) -> Result<Decimal, ValuationError> {
    let shift = i32::from(from.exponent()) - i32::from(to.exponent());
    if shift == 0 || value.is_zero() {
        return Ok(value.normalize());
    }

    let norm = value.normalize();
    let cur_scale = i32::from(norm.scale());
    let new_scale = cur_scale - shift;

    if new_scale >= 0 {
        let target_scale = u8::try_from(new_scale).map_err(|_| DecimalError::ScaleOutOfRange {
            scale: u8::MAX,
            max: decimalx::MAX_SCALE,
        })?;
        return Decimal::try_new(norm.mantissa(), target_scale).map_err(ValuationError::Decimal);
    }

    let mul_exp = u32::try_from(-new_scale)
        .map_err(|_| ValuationError::Decimal(DecimalError::RepresentationOverflow))?;
    let factor = 10_i128
        .checked_pow(mul_exp)
        .ok_or(ValuationError::Decimal(DecimalError::RepresentationOverflow))?;
    let mantissa = norm
        .mantissa()
        .checked_mul(factor)
        .ok_or(ValuationError::Decimal(DecimalError::MantissaOverflow))?;
    Decimal::try_new(mantissa, 0).map_err(ValuationError::Decimal)
}

/// 携带显式 [`RateUnit`] 的精确比率值对象。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RateValue {
    value: Decimal,
    unit: RateUnit,
}

impl RateValue {
    /// 构造带单位的比率值。
    #[must_use]
    pub const fn new(value: Decimal, unit: RateUnit) -> Self {
        Self { value, unit }
    }

    /// 返回数值部分。
    #[must_use]
    pub const fn value(self) -> Decimal {
        self.value
    }

    /// 返回比率单位。
    #[must_use]
    pub const fn unit(self) -> RateUnit {
        self.unit
    }

    /// 精确换算到目标比率单位。
    ///
    /// # Errors
    ///
    /// 当换算发生十进制溢出或精度越界时返回 [`ValuationError::Decimal`]。
    pub fn convert_to(self, target: RateUnit) -> Result<Self, ValuationError> {
        let converted = convert_rate_unit(self.value, self.unit, target)?;
        Ok(Self { value: converted, unit: target })
    }
}

/// 绑定资产身份的精确金额/数量值对象（`UNIT-03`：同资产受检加减，跨资产强制拒绝）。
///
/// 不实现通用 `+` 运算符重载，必须显式调用 [`Self::checked_add`]：
///
/// ```compile_fail,E0369
/// use domainx::{AssetAmount, AssetId, Decimal};
///
/// let a = AssetAmount::new(AssetId::try_new("USDT").unwrap(), Decimal::new(100, 0));
/// let b = AssetAmount::new(AssetId::try_new("BTC").unwrap(), Decimal::new(1, 2));
/// let _ = a + b;
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetAmount {
    asset: AssetId,
    amount: Decimal,
}

impl AssetAmount {
    /// 构造带资产绑定的金额/数量。
    #[must_use]
    pub const fn new(asset: AssetId, amount: Decimal) -> Self {
        Self { asset, amount }
    }

    /// 返回绑定的资产标识。
    #[must_use]
    pub const fn asset(&self) -> &AssetId {
        &self.asset
    }

    /// 返回精确十进制数值。
    #[must_use]
    pub const fn amount(&self) -> Decimal {
        self.amount
    }

    /// 同资产受检加法；不同资产一律拒绝，绝不允许裸加。
    ///
    /// # Errors
    ///
    /// 当两侧资产不一致时返回 [`ValuationError::CrossAssetAdditionRejected`]；
    /// 当十进制加法溢出时返回 [`ValuationError::Decimal`]。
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

    /// 同资产受检减法；不同资产一律拒绝。
    ///
    /// # Errors
    ///
    /// 当两侧资产不一致时返回 [`ValuationError::CrossAssetAdditionRejected`]；
    /// 当十进制减法溢出时返回 [`ValuationError::Decimal`]。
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

impl<'de> Deserialize<'de> for AssetAmount {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct AssetAmountWire {
            asset: AssetId,
            amount: Decimal,
        }
        let wire = AssetAmountWire::deserialize(deserializer)?;
        Ok(Self::new(wire.asset, wire.amount))
    }
}
