//! 现货、线性合约与反向合约的具名名义价值算子（`UNIT-04` / `UNIT-05`）。

use super::AssetAmount;
use crate::{
    AssetId, Decimal, DecimalError, InstrumentIdentity, InstrumentSpec, ProductLine,
    RoundingStrategy, ValuationError,
};
use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

/// 现货名义价值具名算子：`base_quantity * price`（结果绑定计价资产）。
///
/// # Errors
///
/// 当 `base_quantity < 0`、`price <= 0` 或十进制乘法溢出时返回 [`ValuationError`]。
pub fn spot_notional(
    base_quantity: Decimal,
    price: Decimal,
    quote_asset: AssetId,
) -> Result<AssetAmount, ValuationError> {
    if base_quantity < Decimal::ZERO {
        return Err(ValuationError::InvalidInput {
            field: "base_quantity",
            reason: format!("现货数量不能为负: {base_quantity}"),
        });
    }
    if price <= Decimal::ZERO {
        return Err(ValuationError::InvalidInput {
            field: "price",
            reason: format!("价格必须严格为正: {price}"),
        });
    }
    let notional = base_quantity.checked_mul(price)?;
    Ok(AssetAmount::new(quote_asset, notional))
}

/// 线性合约名义价值具名算子：`contracts * contract_size * price`（`UNIT-04`）。
///
/// # Errors
///
/// 当 `contracts < 0`、`contract_size <= 0`、`price <= 0` 或十进制乘法溢出时返回 [`ValuationError`]。
pub fn linear_contract_notional(
    contracts: Decimal,
    contract_size: Decimal,
    price: Decimal,
    quote_asset: AssetId,
) -> Result<AssetAmount, ValuationError> {
    if contracts < Decimal::ZERO {
        return Err(ValuationError::InvalidInput {
            field: "contracts",
            reason: format!("合约张数不能为负: {contracts}"),
        });
    }
    if contract_size <= Decimal::ZERO {
        return Err(ValuationError::InvalidInput {
            field: "contract_size",
            reason: format!("单张合约乘数/规模必须严格为正: {contract_size}"),
        });
    }
    if price <= Decimal::ZERO {
        return Err(ValuationError::InvalidInput {
            field: "price",
            reason: format!("价格必须严格为正: {price}"),
        });
    }
    let base_exposure = contracts.checked_mul(contract_size)?;
    let notional = base_exposure.checked_mul(price)?;
    Ok(AssetAmount::new(quote_asset, notional))
}

/// 绑定 [`InstrumentIdentity`] 与 [`InstrumentSpec`] 的线性合约名义价值算子。
///
/// 仅接受 [`ProductLine::Usdm`]，拒绝将反向合约（`Coinm`）或期权（`Options`）混入线性公式。
///
/// # Errors
///
/// 当产品线非 `Usdm`、标的身份与规格不匹配、规格非法或乘法溢出时返回 [`ValuationError`]。
pub fn linear_contract_notional_with_spec(
    contracts: Decimal,
    price: Decimal,
    identity: &InstrumentIdentity,
    spec: &InstrumentSpec,
) -> Result<AssetAmount, ValuationError> {
    if identity.product_line() != ProductLine::Usdm {
        return Err(ValuationError::ProductLineMismatch {
            expected: "usdm (线性合约)",
            actual: identity.product_line(),
        });
    }
    spec.validate()?;
    let identity_key = identity.to_instrument_key();
    if spec.instrument != identity_key {
        return Err(ValuationError::InstrumentSpecMismatch {
            identity: identity_key,
            spec: spec.instrument.clone(),
        });
    }
    linear_contract_notional(contracts, spec.contract_multiplier, price, spec.quote_asset.clone())
}

/// 反向合约（币本位）面值与按指定价格折算的基础资产等价敞口（`UNIT-05`）。
///
/// `base_equivalent` 仅为当前参考价格下的基础资产等价敞口，不代表实际已实现盈亏。
/// 反序列化强制校验非负金额、基础/计价资产互异以及零面值必对应零等价敞口。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InverseContractExposure {
    face_value: AssetAmount,
    base_equivalent: AssetAmount,
}

impl InverseContractExposure {
    /// 返回计价资产面值总额（`contracts * face_value_per_contract`）。
    #[must_use]
    pub const fn face_value(&self) -> &AssetAmount {
        &self.face_value
    }

    /// 返回按给定价格折算的基础资产等价敞口（`face_value / price`）。
    #[must_use]
    pub const fn base_equivalent(&self) -> &AssetAmount {
        &self.base_equivalent
    }
}

impl<'de> Deserialize<'de> for InverseContractExposure {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct InverseContractExposureWire {
            face_value: AssetAmount,
            base_equivalent: AssetAmount,
        }
        let wire = InverseContractExposureWire::deserialize(deserializer)?;
        if wire.face_value.amount() < Decimal::ZERO {
            return Err(de::Error::custom(format!(
                "反向合约 face_value 不能为负: {}",
                wire.face_value.amount()
            )));
        }
        if wire.base_equivalent.amount() < Decimal::ZERO {
            return Err(de::Error::custom(format!(
                "反向合约 base_equivalent 不能为负: {}",
                wire.base_equivalent.amount()
            )));
        }
        if wire.face_value.asset() == wire.base_equivalent.asset() {
            return Err(de::Error::custom(format!(
                "反向合约 face_value 与 base_equivalent 资产不得相同: {}",
                wire.face_value.asset()
            )));
        }
        if wire.face_value.amount().is_zero() && !wire.base_equivalent.amount().is_zero() {
            return Err(de::Error::custom("反向合约 face_value 为 0 时 base_equivalent 必须为 0"));
        }
        Ok(Self { face_value: wire.face_value, base_equivalent: wire.base_equivalent })
    }
}

/// 反向合约名义面值与基础资产等价算子（`UNIT-05`）：
/// - 面值：`contracts * face_value_per_contract`（以 `quote_asset` 计价）；
/// - 基础资产等价：`face_value / price`（以 `base_asset` 计价，在 `base_scale` 精度下单次舍入）。
///
/// # Errors
///
/// 当 `base_asset == quote_asset`、`contracts < 0`、`face_value_per_contract <= 0`、`price <= 0`、
/// `base_scale > 18` 或十进制乘除溢出时返回 [`ValuationError`]。
pub fn inverse_contract_exposure(
    contracts: Decimal,
    face_value_per_contract: Decimal,
    price: Decimal,
    base_asset: AssetId,
    quote_asset: AssetId,
    base_scale: u8,
    rounding: RoundingStrategy,
) -> Result<InverseContractExposure, ValuationError> {
    if base_asset == quote_asset {
        return Err(ValuationError::InvalidInput {
            field: "base_asset/quote_asset",
            reason: format!("反向合约基础资产与计价资产不得相同: {base_asset}"),
        });
    }
    if contracts < Decimal::ZERO {
        return Err(ValuationError::InvalidInput {
            field: "contracts",
            reason: format!("合约张数不能为负: {contracts}"),
        });
    }
    if face_value_per_contract <= Decimal::ZERO {
        return Err(ValuationError::InvalidInput {
            field: "face_value_per_contract",
            reason: format!("单张合约面值必须严格为正: {face_value_per_contract}"),
        });
    }
    if price <= Decimal::ZERO {
        return Err(ValuationError::InvalidInput {
            field: "price",
            reason: format!("价格必须严格为正: {price}"),
        });
    }
    let face_total = contracts.checked_mul(face_value_per_contract)?;
    let base_eq = div_single_rounding(face_total, price, base_scale, rounding)?;
    Ok(InverseContractExposure {
        face_value: AssetAmount::new(quote_asset, face_total),
        base_equivalent: AssetAmount::new(base_asset, base_eq),
    })
}

/// 绑定 [`InstrumentIdentity`] 与 [`InstrumentSpec`] 的反向合约敞口算子。
///
/// 仅接受 [`ProductLine::Coinm`]，拒绝将现货、线性合约或期权混入反向公式。
///
/// # Errors
///
/// 当产品线非 `Coinm`、标的身份与规格不匹配、规格非法或运算溢出时返回 [`ValuationError`]。
pub fn inverse_contract_exposure_with_spec(
    contracts: Decimal,
    price: Decimal,
    identity: &InstrumentIdentity,
    spec: &InstrumentSpec,
    base_scale: u8,
    rounding: RoundingStrategy,
) -> Result<InverseContractExposure, ValuationError> {
    if identity.product_line() != ProductLine::Coinm {
        return Err(ValuationError::ProductLineMismatch {
            expected: "coinm (反向合约)",
            actual: identity.product_line(),
        });
    }
    spec.validate()?;
    let identity_key = identity.to_instrument_key();
    if spec.instrument != identity_key {
        return Err(ValuationError::InstrumentSpecMismatch {
            identity: identity_key,
            spec: spec.instrument.clone(),
        });
    }
    inverse_contract_exposure(
        contracts,
        spec.contract_multiplier,
        price,
        spec.base_asset.clone(),
        spec.quote_asset.clone(),
        base_scale,
        rounding,
    )
}

/// 在指定 `target_scale` 下执行单次舍入的受检十进制除法，避免二次舍入（不修改 `decimalx` 签名）。
fn div_single_rounding(
    numerator: Decimal,
    denominator: Decimal,
    target_scale: u8,
    rounding: RoundingStrategy,
) -> Result<Decimal, DecimalError> {
    if denominator.is_zero() {
        return Err(DecimalError::DivisionByZero);
    }
    if target_scale > decimalx::MAX_SCALE {
        return Err(DecimalError::ScaleOutOfRange {
            scale: target_scale,
            max: decimalx::MAX_SCALE,
        });
    }
    let n = numerator.normalize();
    let d = denominator.normalize();
    if target_scale >= n.scale() && target_scale >= d.scale() {
        let expanded = n.checked_rescale(target_scale, rounding)?;
        return expanded.checked_div(d, rounding);
    }

    let exp = i32::from(target_scale) - i32::from(n.scale()) + i32::from(d.scale());
    let (scaled_num, scaled_den) = if exp >= 0 {
        let pow = u32::try_from(exp).map_err(|_| DecimalError::RepresentationOverflow)?;
        let factor = 10_i128.checked_pow(pow).ok_or(DecimalError::RepresentationOverflow)?;
        let num = n.mantissa().checked_mul(factor).ok_or(DecimalError::MantissaOverflow)?;
        (num, d.mantissa())
    } else {
        let pow = u32::try_from(-exp).map_err(|_| DecimalError::RepresentationOverflow)?;
        let factor = 10_i128.checked_pow(pow).ok_or(DecimalError::RepresentationOverflow)?;
        let den = d.mantissa().checked_mul(factor).ok_or(DecimalError::MantissaOverflow)?;
        (n.mantissa(), den)
    };

    let q = scaled_num.checked_div(scaled_den).ok_or(DecimalError::MantissaOverflow)?;
    let r = scaled_num.checked_rem(scaled_den).ok_or(DecimalError::MantissaOverflow)?;
    let rounded = round_quotient_remainder(q, r, scaled_den, rounding)?;
    Decimal::try_new(rounded, target_scale)
}

fn round_quotient_remainder(
    q: i128,
    r: i128,
    d: i128,
    strategy: RoundingStrategy,
) -> Result<i128, DecimalError> {
    if r == 0 {
        return Ok(q);
    }
    let neg = (r < 0) ^ (d < 0);
    let abs_r = r.unsigned_abs();
    let abs_d = d.unsigned_abs();
    let cmp_half = match abs_r.checked_mul(2) {
        Some(two_r) => two_r.cmp(&abs_d),
        None => Ordering::Greater,
    };
    let round_away = match strategy {
        RoundingStrategy::Floor => neg,
        RoundingStrategy::Ceiling => !neg,
        RoundingStrategy::HalfUp => matches!(cmp_half, Ordering::Greater | Ordering::Equal),
        RoundingStrategy::HalfDown => matches!(cmp_half, Ordering::Greater),
        RoundingStrategy::HalfEven => match cmp_half {
            Ordering::Greater => true,
            Ordering::Equal => q % 2 != 0,
            Ordering::Less => false,
        },
    };
    if !round_away {
        return Ok(q);
    }
    if neg {
        q.checked_sub(1).ok_or(DecimalError::RoundingOverflow)
    } else {
        q.checked_add(1).ok_or(DecimalError::RoundingOverflow)
    }
}
