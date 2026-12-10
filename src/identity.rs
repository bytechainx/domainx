//! 资产代码剖面、资产身份与标的身份边界（TC-001 Path B + TC-002）。
//!
//! 本模块与存量 [`AssetId`]、[`crate::InstrumentKey`] 零破坏共存，建立清晰的身份层次：
//! - [`AssetCode`]：保留来源原始代码与语法剖面（[`AssetCodeProfile`]），显式区分跨语言
//!   接受集合差异（如 `BTC.B`、`_BTC`、`-BTC`），并提供到 [`AssetId`] 的受检转换；
//! - [`AssetIdentity`]：强制绑定 `asset_code` + `namespace` + 至少一项适用身份维度
//!   （`network` 或 `issuer`），杜绝仅凭裸字符串猜测资产身份；
//! - [`ProductLine`] 与 [`InstrumentIdentity`]：区分 `Spot`/`Usdm`/`Coinm`/`Options`
//!   及合约参数，并为既有 [`crate::InstrumentKey`] 提供显式受检映射。
//!
//! # 编译期反绕过守卫
//!
//! [`AssetIdentity`] 禁止直接字面量构造或从裸字符串隐式转换：
//!
//! ```compile_fail,E0451
//! use domainx::{AssetCode, AssetCodeProfile, AssetIdentity};
//!
//! let code = AssetCode::try_new("BTC", "canonical", AssetCodeProfile::StrictIntersection).unwrap();
//! let _id = AssetIdentity {
//!     asset_code: code,
//!     namespace: "native-l1".to_string(),
//!     network: Some("bitcoin".to_string()),
//!     issuer: None,
//! };
//! ```
//!
//! ```compile_fail,E0277
//! use domainx::AssetIdentity;
//!
//! let _id: AssetIdentity = "BTC".into();
//! ```

mod instrument;
pub use instrument::{ContractParams, InstrumentIdentity, OptionKind, ProductLine};

use crate::{AssetId, StrongTypeError};
use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize};
use std::fmt;
use thiserror::Error;

/// [`AssetCodeProfile::SourceRaw`] 允许的最大原始代码字节长度。
pub const ASSET_CODE_SOURCE_MAX_LEN: usize = 64;

/// 资产与标的身份构造或映射失败原因。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum IdentityError {
    /// 必填身份字段为空或纯空白。
    #[error("身份字段 {field} 不能为空或纯空白")]
    EmptyField {
        /// 字段名称。
        field: &'static str,
    },
    /// 身份字段包含首尾空白、控制字符或超长。
    #[error("身份字段 {field} 不合法: {detail}")]
    InvalidField {
        /// 字段名称。
        field: &'static str,
        /// 具体原因说明。
        detail: String,
    },
    /// 资产代码不符合所声明的语法剖面。
    #[error("资产代码 {raw:?} 不符合语法剖面 {profile:?}")]
    InvalidAssetCode {
        /// 目标语法剖面。
        profile: AssetCodeProfile,
        /// 原始资产代码。
        raw: String,
    },
    /// 无法将 [`AssetCode`] 无损转换为规范 [`AssetId`]。
    #[error("资产代码 {raw:?} 无法转换为规范 AssetId: {source}")]
    AssetIdConversionFailed {
        /// 原始资产代码。
        raw: String,
        /// 底层强类型校验错误。
        #[source]
        source: StrongTypeError,
    },
    /// 构造 [`AssetIdentity`] 时缺少 `network` / `issuer` 适用身份维度。
    #[error(
        "资产身份 ({namespace}:{asset_code}) 缺少 network 或 issuer 身份维度，禁止仅凭代码猜测身份"
    )]
    MissingIdentityDimension {
        /// 资产代码文本。
        asset_code: String,
        /// 命名空间。
        namespace: String,
    },
    /// 非法的 [`ProductLine`] 字符串。
    #[error("未知产品线（须为 spot/usdm/coinm/options）: {0:?}")]
    InvalidProductLine(String),
    /// 衍生品合约参数与产品线约束冲突。
    #[error("产品线 {product_line} 的合约参数不合法: {reason}")]
    InvalidContractParams {
        /// 目标产品线。
        product_line: ProductLine,
        /// 冲突说明。
        reason: String,
    },
}

pub(crate) fn validate_non_empty_token(
    raw: &str,
    field: &'static str,
) -> Result<(), IdentityError> {
    if raw.is_empty() || raw.trim().is_empty() {
        return Err(IdentityError::EmptyField { field });
    }
    if raw.trim() != raw {
        return Err(IdentityError::InvalidField {
            field,
            detail: "不允许包含前后空白".to_string(),
        });
    }
    if raw.chars().any(char::is_control) {
        return Err(IdentityError::InvalidField {
            field,
            detail: "不允许包含控制字符".to_string(),
        });
    }
    Ok(())
}

/// 资产代码语法剖面（TC-001 Path B：显式区分各层级语法契约而非静默折叠）。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetCodeProfile {
    /// Rust `domainx::AssetId` 既有剖面：`1..=32` 位 ASCII `[A-Z0-9_-]`（接受 `_BTC`/`-BTC`，拒绝 `BTC.B`）。
    CanonicalAssetId,
    /// 跨语言向量 `ASSET_RE` 剖面：`^[A-Z0-9][A-Z0-9._-]{0,31}$`（接受 `BTC.B`，拒绝首字符 `_`/`-`）。
    VectorCode,
    /// `CanonicalAssetId` 与 `VectorCode` 的严格交集：`^[A-Z0-9][A-Z0-9_-]{0,31}$`。
    StrictIntersection,
    /// 来源原始代码剖面：`1..=64` 字节非空无控制字符，完整保留大小写与点号，不做猜测。
    SourceRaw,
}

impl AssetCodeProfile {
    /// 校验 `raw` 是否满足本语法剖面约束。
    #[must_use]
    pub fn accepts(self, raw: &str) -> bool {
        let bytes = raw.as_bytes();
        match self {
            Self::CanonicalAssetId => {
                !bytes.is_empty()
                    && bytes.len() <= crate::ASSET_ID_MAX_LEN
                    && bytes.iter().all(|&b| {
                        b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_' || b == b'-'
                    })
            }
            Self::VectorCode => {
                let Some(&first) = bytes.first() else {
                    return false;
                };
                bytes.len() <= crate::ASSET_ID_MAX_LEN
                    && (first.is_ascii_uppercase() || first.is_ascii_digit())
                    && bytes[1..].iter().all(|&b| {
                        b.is_ascii_uppercase()
                            || b.is_ascii_digit()
                            || b == b'.'
                            || b == b'_'
                            || b == b'-'
                    })
            }
            Self::StrictIntersection => {
                let Some(&first) = bytes.first() else {
                    return false;
                };
                bytes.len() <= crate::ASSET_ID_MAX_LEN
                    && (first.is_ascii_uppercase() || first.is_ascii_digit())
                    && bytes[1..].iter().all(|&b| {
                        b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_' || b == b'-'
                    })
            }
            Self::SourceRaw => {
                !bytes.is_empty()
                    && bytes.len() <= ASSET_CODE_SOURCE_MAX_LEN
                    && !raw.trim().is_empty()
                    && raw.trim() == raw
                    && !raw.chars().any(char::is_control)
            }
        }
    }
}

/// 保留来源原始语法剖面的资产代码值对象。
///
/// 语法合法仅证明文本符合所声明的 [`AssetCodeProfile`]，不证明真实资产存在；
/// 真实资产经济身份必须由 [`AssetIdentity`] 表达。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetCode {
    raw: String,
    namespace: String,
    profile: AssetCodeProfile,
}

impl AssetCode {
    /// 按指定命名空间与语法剖面受检构造 [`AssetCode`]（保留 `raw` 原文，不自动转大写或裁剪）。
    ///
    /// # Errors
    ///
    /// 当 `namespace` 为空/含非法空白控制字符，或 `raw` 不符合 `profile` 时返回 [`IdentityError`]。
    pub fn try_new(
        raw: impl Into<String>,
        namespace: impl Into<String>,
        profile: AssetCodeProfile,
    ) -> Result<Self, IdentityError> {
        let raw = raw.into();
        let namespace = namespace.into();
        validate_non_empty_token(&namespace, "namespace")?;
        if !profile.accepts(&raw) {
            return Err(IdentityError::InvalidAssetCode { profile, raw });
        }
        Ok(Self { raw, namespace, profile })
    }

    /// 由既有规范 [`AssetId`] 与显式命名空间构造 [`AssetCodeProfile::CanonicalAssetId`] 剖面代码。
    ///
    /// # Errors
    ///
    /// 当 `namespace` 不合法时返回 [`IdentityError`]。
    pub fn try_from_asset_id(
        asset_id: &AssetId,
        namespace: impl Into<String>,
    ) -> Result<Self, IdentityError> {
        Self::try_new(asset_id.as_str(), namespace, AssetCodeProfile::CanonicalAssetId)
    }

    /// 返回未修改的原始代码文本。
    #[must_use]
    pub fn raw(&self) -> &str {
        &self.raw
    }

    /// 返回来源或注册命名空间。
    #[must_use]
    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    /// 返回声明的语法剖面。
    #[must_use]
    pub const fn profile(&self) -> AssetCodeProfile {
        self.profile
    }

    /// 显式受检映射为规范 [`AssetId`]；不会对小写、点号或非法字符做隐式改写。
    ///
    /// # Errors
    ///
    /// 当 `raw` 不满足 [`AssetId`] 规范（例如 `BTC.B` 或 `btc`）时返回
    /// [`IdentityError::AssetIdConversionFailed`]。
    pub fn try_to_asset_id(&self) -> Result<AssetId, IdentityError> {
        AssetId::try_new(self.raw.as_str()).map_err(|source| {
            IdentityError::AssetIdConversionFailed { raw: self.raw.clone(), source }
        })
    }

    /// 判断原始代码是否落在 Rust `AssetId` 与跨语言 `ASSET_RE` 的严格交集内。
    #[must_use]
    pub fn is_in_canonical_intersection(&self) -> bool {
        AssetCodeProfile::StrictIntersection.accepts(&self.raw)
    }

    /// 判断原始代码是否满足跨语言向量 `ASSET_RE` 剖面。
    #[must_use]
    pub fn matches_vector_profile(&self) -> bool {
        AssetCodeProfile::VectorCode.accepts(&self.raw)
    }
}

impl fmt::Display for AssetCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.namespace, self.raw)
    }
}

impl<'de> Deserialize<'de> for AssetCode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct AssetCodeWire {
            raw: String,
            namespace: String,
            profile: AssetCodeProfile,
        }
        let wire = AssetCodeWire::deserialize(deserializer)?;
        Self::try_new(wire.raw, wire.namespace, wire.profile).map_err(de::Error::custom)
    }
}

/// 绑定来源代码与适用身份维度的资产权威身份（TC-001）。
///
/// 强制携带 `asset_code`、`namespace` 及至少一项区分维度（`network` 或 `issuer`），
/// 确保同名不同链资产（如 Ethereum USDT 与 Tron USDT）、原生与包装资产（`BTC` 与 `WBTC`）、
/// 法币与稳定币（`USD` 与 `USDT`）永不自动合并。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetIdentity {
    asset_code: AssetCode,
    namespace: String,
    network: Option<String>,
    issuer: Option<String>,
}

impl AssetIdentity {
    /// 受检构造 [`AssetIdentity`]。
    ///
    /// # Errors
    ///
    /// 当 `namespace`、`network` 或 `issuer` 非法，或 `network` 与 `issuer` 同时缺失时返回 [`IdentityError`]。
    pub fn try_new(
        asset_code: AssetCode,
        namespace: impl Into<String>,
        network: Option<String>,
        issuer: Option<String>,
    ) -> Result<Self, IdentityError> {
        let namespace = namespace.into();
        validate_non_empty_token(&namespace, "namespace")?;
        if let Some(ref net) = network {
            validate_non_empty_token(net, "network")?;
        }
        if let Some(ref iss) = issuer {
            validate_non_empty_token(iss, "issuer")?;
        }
        if network.is_none() && issuer.is_none() {
            return Err(IdentityError::MissingIdentityDimension {
                asset_code: asset_code.raw().to_string(),
                namespace,
            });
        }
        Ok(Self { asset_code, namespace, network, issuer })
    }

    /// 返回绑定的 [`AssetCode`]。
    #[must_use]
    pub const fn asset_code(&self) -> &AssetCode {
        &self.asset_code
    }

    /// 返回权威命名空间。
    #[must_use]
    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    /// 返回适用的网络或链标识。
    #[must_use]
    pub fn network(&self) -> Option<&str> {
        self.network.as_deref()
    }

    /// 返回适用的发行方或合约权威标识。
    #[must_use]
    pub fn issuer(&self) -> Option<&str> {
        self.issuer.as_deref()
    }
}

impl fmt::Display for AssetIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}|{}|net={}|issuer={}",
            self.namespace,
            self.asset_code.raw(),
            self.network.as_deref().unwrap_or("-"),
            self.issuer.as_deref().unwrap_or("-")
        )
    }
}

impl<'de> Deserialize<'de> for AssetIdentity {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct AssetIdentityWire {
            asset_code: AssetCode,
            namespace: String,
            #[serde(default)]
            network: Option<String>,
            #[serde(default)]
            issuer: Option<String>,
        }
        let wire = AssetIdentityWire::deserialize(deserializer)?;
        Self::try_new(wire.asset_code, wire.namespace, wire.network, wire.issuer)
            .map_err(de::Error::custom)
    }
}
