//! GUDS 共享基础值对象。
//!
//! 这些类型只承载稳定的领域值和边界校验。它们不读取外部资源，也不执行业务推断。

use serde::de::Error as DeError;
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;
use std::str::FromStr;
use thiserror::Error;

/// GUDS 文本值对象构造失败原因。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum GudsTypeError {
    /// 值为空或仅包含空白字符。
    #[error("{kind} 不能为空或纯空白")]
    Empty {
        /// 类型名称。
        kind: &'static str,
    },
    /// 值包含边界空白或控制字符。
    #[error("{kind} 不允许首尾空白或控制字符")]
    InvalidText {
        /// 类型名称。
        kind: &'static str,
    },
    /// 文本不是有效的无符号整数。
    #[error("ExactUint64 不是有效的非负 64 位整数")]
    InvalidUint64,
    /// 无符号整数超出 64 位范围。
    #[error("ExactUint64 超出 u64 范围")]
    Uint64Overflow,
}

fn validate_text(value: String, kind: &'static str) -> Result<String, GudsTypeError> {
    if value.is_empty() || value.trim().is_empty() {
        return Err(GudsTypeError::Empty { kind });
    }
    if value.trim() != value || value.chars().any(char::is_control) {
        return Err(GudsTypeError::InvalidText { kind });
    }
    Ok(value)
}

macro_rules! define_text_type {
    ($(#[$meta:meta])* $name:ident, $kind:literal) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            /// 以受检文本构造值对象。
            ///
            /// # Errors
            ///
            /// 当输入为空、首尾含空白或包含控制字符时返回 [`GudsTypeError`]。
            pub fn try_new(value: impl Into<String>) -> Result<Self, GudsTypeError> {
                Ok(Self(validate_text(value.into(), $kind)?))
            }

            /// 返回规范文本。
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }

            /// 消费值对象并返回文本。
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
            type Err = GudsTypeError;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                Self::try_new(value)
            }
        }

        impl TryFrom<String> for $name {
            type Error = GudsTypeError;

            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::try_new(value)
            }
        }

        impl TryFrom<&str> for $name {
            type Error = GudsTypeError;

            fn try_from(value: &str) -> Result<Self, Self::Error> {
                Self::try_new(value)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let raw = String::deserialize(deserializer)?;
                Self::try_new(raw).map_err(D::Error::custom)
            }
        }
    };
}

/// 规范无符号 64 位整数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ExactUint64(u64);

impl ExactUint64 {
    /// 构造无符号 64 位整数。
    #[must_use]
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    /// 返回整数值。
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for ExactUint64 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl From<u64> for ExactUint64 {
    fn from(value: u64) -> Self {
        Self::new(value)
    }
}

impl TryFrom<u128> for ExactUint64 {
    type Error = GudsTypeError;

    fn try_from(value: u128) -> Result<Self, Self::Error> {
        u64::try_from(value).map(Self::new).map_err(|_| GudsTypeError::Uint64Overflow)
    }
}

impl TryFrom<i64> for ExactUint64 {
    type Error = GudsTypeError;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        u64::try_from(value).map(Self::new).map_err(|_| GudsTypeError::InvalidUint64)
    }
}

impl FromStr for ExactUint64 {
    type Err = GudsTypeError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        value.parse::<u64>().map(Self::new).map_err(|_| GudsTypeError::InvalidUint64)
    }
}

define_text_type!(
    /// 规范字符串值对象。
    CanonicalString,
    "CanonicalString"
);
define_text_type!(
    /// 受控量纲标识。
    DimensionId,
    "DimensionId"
);
define_text_type!(
    /// 受控单位标识。
    UnitId,
    "UnitId"
);

/// 值存在性状态。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ValuePresence {
    /// 字段有可消费值。
    Known,
    /// 字段缺少可消费值。
    Unknown,
    /// 字段不适用于当前对象。
    NotApplicable,
}

impl fmt::Display for ValuePresence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Known => "Known",
            Self::Unknown => "Unknown",
            Self::NotApplicable => "NotApplicable",
        })
    }
}

impl FromStr for ValuePresence {
    type Err = GudsTypeError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "Known" => Ok(Self::Known),
            "Unknown" => Ok(Self::Unknown),
            "NotApplicable" => Ok(Self::NotApplicable),
            _ => Err(GudsTypeError::InvalidText { kind: "ValuePresence" }),
        }
    }
}

/// 缺失原因状态。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MissingReason {
    /// 来源没有发布该值。
    NotPublished,
    /// 来源没有提供该字段。
    SourceNotProvided,
    /// 该字段按来源规则预期缺失。
    ExpectedMissing,
    /// 当前对象不适用该字段。
    NotApplicable,
}

impl fmt::Display for MissingReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotPublished => "NotPublished",
            Self::SourceNotProvided => "SourceNotProvided",
            Self::ExpectedMissing => "ExpectedMissing",
            Self::NotApplicable => "NotApplicable",
        })
    }
}

impl FromStr for MissingReason {
    type Err = GudsTypeError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "NotPublished" => Ok(Self::NotPublished),
            "SourceNotProvided" => Ok(Self::SourceNotProvided),
            "ExpectedMissing" => Ok(Self::ExpectedMissing),
            "NotApplicable" => Ok(Self::NotApplicable),
            _ => Err(GudsTypeError::InvalidText { kind: "MissingReason" }),
        }
    }
}
