//! 有限浮点与 EXACT/APPROX 数值来源隔离（TC-006 / GSTS §5.1 / APPROX-01..02）。
//!
//! 本模块实现：
//! - [`FiniteF64`]：内存构造（[`FiniteF64::try_new`]）拒绝 `NaN`/`±Inf` 并将 `-0.0` 规范化为
//!   `+0.0`；严格 wire 边界（[`FiniteF64::try_new_strict_wire`] 与 [`Deserialize`]）与 Feature 040
//!   黄金向量对齐，显式拒绝 `-0.0`；
//! - [`NumericMode`]、[`ExactProvenance`] 与 [`ProvenancedDecimal`]：阻止 `APPROX` 近似值
//!   冒充原始精确事实（`OriginalExact`），并在量化边界实测验证 `|approx - decimal| <= max_quantization_error`。
//!
//! # 编译期隔离守卫
//!
//! 无法绕过受检构造器直接构造 [`FiniteF64`]，也不能通过 `From<f64>` 隐式构造：
//!
//! ```compile_fail,E0423
//! use domainx::FiniteF64;
//!
//! let _ = FiniteF64(f64::NAN);
//! ```
//!
//! ```compile_fail,E0277
//! use domainx::FiniteF64;
//!
//! let _: FiniteF64 = 1.0_f64.into();
//! ```

use crate::{Decimal, DecimalError, RoundingStrategy};
use serde::de::{self, Deserializer};
use serde::ser::Serializer;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use thiserror::Error;

/// 近似数值与精确来源隔离校验错误。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum NumericError {
    /// 浮点值非有限（`NaN`、`+Inf` 或 `-Inf`）。
    #[error("近似浮点值必须有限，拒绝 NaN 或 ±Inf")]
    NonFiniteFloat,
    /// 严格 wire 边界出现负零（`-0.0`）。
    #[error("严格 wire 边界禁止负零 -0.0")]
    NegativeZeroWire,
    /// 量化最大误差界为负值。
    #[error("量化最大误差界不能为负: {0}")]
    NegativeErrorBound(String),
    /// 实际量化误差超出声明的 `max_quantization_error` 上界。
    #[error("实际量化误差 {actual} 超出声明上限 {max_allowed}")]
    QuantizationErrorExceedsBound {
        /// 实际量化绝对误差。
        actual: String,
        /// 声明允许的最大量化误差界。
        max_allowed: String,
    },
    /// 量化策略引用为空或包含非法空白/控制字符。
    #[error("量化策略引用 policy_ref 不能为空或含前后空白/控制字符")]
    InvalidPolicyRef,
    /// `APPROX` 近似来源试图声明为原始精确事实（`APPROX-02` 强制拒绝）。
    #[error("APPROX 近似数值禁止冒充原始精确事实（OriginalExact）")]
    ApproxCannotClaimOriginalExact,
    /// `EXACT` 精确来源与 `DerivedFromApprox` 派生声明冲突。
    #[error("EXACT 精确数值与 DerivedFromApprox 来源声明不匹配")]
    ProvenanceModeMismatch,
    /// 近似值向目标精度十进制量化失败（溢出或超 scale）。
    #[error("近似值量化为十进制失败: {0}")]
    QuantizationFailed(#[from] DecimalError),
}

/// 受检有限双精度浮点（内存层规范化 `-0.0 -> +0.0`，严格 wire 边界拒绝 `-0.0`）。
///
/// 仅用于统计、回归、误差界等 `APPROX` 路径；绝不用于精确资金结算。
///
/// - 内存构造 [`Self::try_new`]：拒绝 `NaN`/`±Inf`，将 `-0.0` 规范化为 `+0.0`；
/// - 严格 wire 入口 [`Self::try_new_strict_wire`] 与 [`Deserialize`]：按 Feature 040
///   黄金向量契约，同时拒绝 `NaN`/`±Inf` 与 `-0.0`。
#[derive(Debug, Clone, Copy)]
pub struct FiniteF64(f64);

impl FiniteF64 {
    /// 规范正零值（`+0.0`）。
    pub const ZERO: Self = Self(0.0);

    /// 内存层受检构造有限浮点值；自动将 `-0.0` 规范化为 `+0.0`。
    ///
    /// # Errors
    ///
    /// 当 `value` 为 `NaN`、`+Inf` 或 `-Inf` 时返回 [`NumericError::NonFiniteFloat`]。
    pub fn try_new(value: f64) -> Result<Self, NumericError> {
        if !value.is_finite() {
            return Err(NumericError::NonFiniteFloat);
        }
        let normalized = if value.to_bits() == (-0.0_f64).to_bits() { 0.0 } else { value };
        Ok(Self(normalized))
    }

    /// 严格 wire 受检构造：同时拒绝 `NaN`/`±Inf` 与负零 `-0.0`（对齐 Feature 040 严格 wire 向量）。
    ///
    /// # Errors
    ///
    /// - 当 `value` 非有限时返回 [`NumericError::NonFiniteFloat`]；
    /// - 当 `value` 为 `-0.0` 时返回 [`NumericError::NegativeZeroWire`]。
    pub fn try_new_strict_wire(value: f64) -> Result<Self, NumericError> {
        if !value.is_finite() {
            return Err(NumericError::NonFiniteFloat);
        }
        if value.to_bits() == (-0.0_f64).to_bits() {
            return Err(NumericError::NegativeZeroWire);
        }
        Ok(Self(value))
    }

    /// 返回底层有限浮点值（永不为 `NaN`、`±Inf` 或 `-0.0`）。
    #[must_use]
    pub const fn as_f64(self) -> f64 {
        self.0
    }

    /// [`Self::as_f64`] 的便捷别名。
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }
}

impl PartialEq for FiniteF64 {
    fn eq(&self, other: &Self) -> bool {
        // 不变量保证无 NaN 且无 -0.0，故按位比较与数学相等严格一致。
        self.0.to_bits() == other.0.to_bits()
    }
}

impl Eq for FiniteF64 {}

impl PartialOrd for FiniteF64 {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for FiniteF64 {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl Hash for FiniteF64 {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.to_bits().hash(state);
    }
}

impl fmt::Display for FiniteF64 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl TryFrom<f64> for FiniteF64 {
    type Error = NumericError;

    fn try_from(value: f64) -> Result<Self, Self::Error> {
        Self::try_new(value)
    }
}

impl Serialize for FiniteF64 {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f64(self.0)
    }
}

impl<'de> Deserialize<'de> for FiniteF64 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = f64::deserialize(deserializer)?;
        Self::try_new_strict_wire(raw).map_err(de::Error::custom)
    }
}

/// 数值路径分类：区分精确十进制与近似浮点来源（GSTS §5.1）。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NumericMode {
    /// 精确十进制来源。
    Exact,
    /// 近似浮点或统计模型来源。
    Approx,
}

/// `RoundingStrategy` 的稳定 wire 编解码辅助模块（与 `decimalx` 五种舍入策略一一对应）。
pub(crate) mod rounding_serde {
    use crate::RoundingStrategy;
    use serde::Deserialize;
    use serde::de::{self, Deserializer};
    use serde::ser::Serializer;

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde #[serde(with)] 序列化回调要求固定按引用接收字段"
    )]
    pub(crate) fn serialize<S: Serializer>(
        strategy: &RoundingStrategy,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let name = match strategy {
            RoundingStrategy::Floor => "floor",
            RoundingStrategy::Ceiling => "ceiling",
            RoundingStrategy::HalfUp => "half_up",
            RoundingStrategy::HalfDown => "half_down",
            RoundingStrategy::HalfEven => "half_even",
        };
        serializer.serialize_str(name)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<RoundingStrategy, D::Error> {
        let raw = String::deserialize(deserializer)?;
        match raw.as_str() {
            "floor" => Ok(RoundingStrategy::Floor),
            "ceiling" => Ok(RoundingStrategy::Ceiling),
            "half_up" => Ok(RoundingStrategy::HalfUp),
            "half_down" => Ok(RoundingStrategy::HalfDown),
            "half_even" => Ok(RoundingStrategy::HalfEven),
            other => Err(de::Error::custom(format!("未知舍入策略: {other:?}"))),
        }
    }
}

/// 精确十进制值的来源证明（隔离原始精确事实与近似量化派生值）。
///
/// 反序列化强制复检 `max_quantization_error >= 0` 与非空 `policy_ref`，禁止独立反序列化绕过。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "claim", rename_all = "snake_case")]
pub enum ExactProvenance {
    /// 原始精确事实（仅允许与 [`NumericMode::Exact`] 搭配）。
    OriginalExact,
    /// 经批准量化边界由 `APPROX` 近似值派生（显式记录舍入策略、最大误差界与策略引用）。
    DerivedFromApprox {
        /// 量化时采用的舍入策略。
        #[serde(with = "rounding_serde")]
        rounding: RoundingStrategy,
        /// 声明的最大非负量化误差界。
        max_quantization_error: FiniteF64,
        /// 批准该量化边界的策略标识。
        policy_ref: String,
    },
}

impl<'de> Deserialize<'de> for ExactProvenance {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(tag = "claim", rename_all = "snake_case", deny_unknown_fields)]
        enum ExactProvenanceWire {
            OriginalExact,
            DerivedFromApprox {
                #[serde(with = "rounding_serde")]
                rounding: RoundingStrategy,
                max_quantization_error: FiniteF64,
                policy_ref: String,
            },
        }
        match ExactProvenanceWire::deserialize(deserializer)? {
            ExactProvenanceWire::OriginalExact => Ok(Self::OriginalExact),
            ExactProvenanceWire::DerivedFromApprox {
                rounding,
                max_quantization_error,
                policy_ref,
            } => {
                let prov = Self::DerivedFromApprox { rounding, max_quantization_error, policy_ref };
                validate_exact_provenance(NumericMode::Approx, &prov).map_err(de::Error::custom)?;
                Ok(prov)
            }
        }
    }
}

fn validate_policy_ref(policy_ref: &str) -> Result<(), NumericError> {
    if policy_ref.is_empty()
        || policy_ref.trim().is_empty()
        || policy_ref.trim() != policy_ref
        || policy_ref.chars().any(char::is_control)
    {
        return Err(NumericError::InvalidPolicyRef);
    }
    Ok(())
}

/// 校验来源数值模式与精确声明是否一致（`APPROX-02` 守卫）。
///
/// # Errors
///
/// - 当 `source_mode == NumericMode::Approx` 却声称 [`ExactProvenance::OriginalExact`] 时，
///   返回 [`NumericError::ApproxCannotClaimOriginalExact`]；
/// - 当 `source_mode == NumericMode::Exact` 却声称 [`ExactProvenance::DerivedFromApprox`] 时，
///   返回 [`NumericError::ProvenanceModeMismatch`]；
/// - 当派生量化误差界为负或策略引用为空时返回对应 [`NumericError`]。
pub fn validate_exact_provenance(
    source_mode: NumericMode,
    provenance: &ExactProvenance,
) -> Result<(), NumericError> {
    match (source_mode, provenance) {
        (NumericMode::Exact, ExactProvenance::OriginalExact) => Ok(()),
        (NumericMode::Approx, ExactProvenance::OriginalExact) => {
            Err(NumericError::ApproxCannotClaimOriginalExact)
        }
        (NumericMode::Exact, ExactProvenance::DerivedFromApprox { .. }) => {
            Err(NumericError::ProvenanceModeMismatch)
        }
        (
            NumericMode::Approx,
            ExactProvenance::DerivedFromApprox { max_quantization_error, policy_ref, .. },
        ) => {
            if max_quantization_error.as_f64().is_sign_negative() {
                return Err(NumericError::NegativeErrorBound(max_quantization_error.to_string()));
            }
            validate_policy_ref(policy_ref)?;
            Ok(())
        }
    }
}

fn verify_quantization_error_bound(
    approx: FiniteF64,
    approx_text: &str,
    quantized: Decimal,
    max_quantization_error: FiniteF64,
) -> Result<(), NumericError> {
    let bound_text = max_quantization_error.as_f64().to_string();
    if let (Ok(approx_dec), Ok(bound_dec)) =
        (Decimal::from_scientific_str(approx_text), Decimal::from_scientific_str(&bound_text))
        && let Ok(diff) = approx_dec.checked_sub(quantized).and_then(Decimal::abs)
    {
        if diff > bound_dec {
            return Err(NumericError::QuantizationErrorExceedsBound {
                actual: diff.to_string(),
                max_allowed: bound_dec.to_string(),
            });
        }
        return Ok(());
    }

    let Ok(quantized_f64) = quantized.to_string().parse::<f64>() else {
        return Err(NumericError::NonFiniteFloat);
    };
    let actual = (approx.as_f64() - quantized_f64).abs();
    if !actual.is_finite() || actual > max_quantization_error.as_f64() {
        return Err(NumericError::QuantizationErrorExceedsBound {
            actual: actual.to_string(),
            max_allowed: max_quantization_error.to_string(),
        });
    }
    Ok(())
}

/// 携带来源证明的受检精确十进制值。
///
/// 反序列化强制执行 [`validate_exact_provenance`]，杜绝外部 JSON 伪造
/// `sourceMode = "approx"` 却声明 `claim = "original_exact"`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProvenancedDecimal {
    value: Decimal,
    source_mode: NumericMode,
    provenance: ExactProvenance,
}

impl ProvenancedDecimal {
    /// 受检构造带来源证明的十进制值。
    ///
    /// # Errors
    ///
    /// 当 `source_mode` 与 `provenance` 不满足 [`validate_exact_provenance`] 时返回 [`NumericError`]。
    pub fn try_new(
        value: Decimal,
        source_mode: NumericMode,
        provenance: ExactProvenance,
    ) -> Result<Self, NumericError> {
        validate_exact_provenance(source_mode, &provenance)?;
        Ok(Self { value, source_mode, provenance })
    }

    /// 构造来自精确路径的原始精确值。
    #[must_use]
    pub const fn original_exact(value: Decimal) -> Self {
        Self { value, source_mode: NumericMode::Exact, provenance: ExactProvenance::OriginalExact }
    }

    /// 在显式批准的量化边界将有限近似浮点转换为派生十进制值，并实测核验实际量化误差不超过声明上界。
    ///
    /// 内部调用 `Decimal::from_str_rounded` 执行单次十进制舍入，避免二次舍入，
    /// 验证 `|approx - decimal| <= max_quantization_error` 后将结果永久标记为
    /// [`NumericMode::Approx`] + [`ExactProvenance::DerivedFromApprox`]。
    ///
    /// # Errors
    ///
    /// 当误差界为负、策略引用不合法、目标精度超出 `0..=18`、数值溢出，或实际量化误差
    /// 超过 `max_quantization_error` 时返回 [`NumericError`]。
    pub fn try_quantize_approx(
        approx: FiniteF64,
        target_scale: u8,
        rounding: RoundingStrategy,
        max_quantization_error: FiniteF64,
        policy_ref: impl Into<String>,
    ) -> Result<Self, NumericError> {
        let provenance = ExactProvenance::DerivedFromApprox {
            rounding,
            max_quantization_error,
            policy_ref: policy_ref.into(),
        };
        validate_exact_provenance(NumericMode::Approx, &provenance)?;
        let approx_text = approx.as_f64().to_string();
        let decimal = Decimal::from_str_rounded(&approx_text, target_scale, rounding)?;
        verify_quantization_error_bound(approx, &approx_text, decimal, max_quantization_error)?;
        Ok(Self { value: decimal, source_mode: NumericMode::Approx, provenance })
    }

    /// 返回十进制数值。
    #[must_use]
    pub const fn value(&self) -> Decimal {
        self.value
    }

    /// 返回数值来源模式（`Exact` 或 `Approx`）。
    #[must_use]
    pub const fn source_mode(&self) -> NumericMode {
        self.source_mode
    }

    /// 返回精确来源证明。
    #[must_use]
    pub const fn provenance(&self) -> &ExactProvenance {
        &self.provenance
    }

    /// 判断本值是否为原始精确事实（`Approx` 派生值恒返回 `false`）。
    #[must_use]
    pub const fn is_original_exact(&self) -> bool {
        matches!(
            (self.source_mode, &self.provenance),
            (NumericMode::Exact, ExactProvenance::OriginalExact)
        )
    }
}

impl<'de> Deserialize<'de> for ProvenancedDecimal {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct ProvenancedDecimalWire {
            value: Decimal,
            source_mode: NumericMode,
            provenance: ExactProvenance,
        }
        let wire = ProvenancedDecimalWire::deserialize(deserializer)?;
        Self::try_new(wire.value, wire.source_mode, wire.provenance).map_err(de::Error::custom)
    }
}
