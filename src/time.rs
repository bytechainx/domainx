//! 受检时间值对象重导出与毫秒/纳秒无损桥接（E-01：`domainx -> temporal`）。
//!
//! 本模块在保持既有 [`crate::Timestamp`]（`i64` Unix 毫秒）零破坏兼容的前提下，
//! 重导出 `temporal` 的权威时间类型，并提供显式受检的双向换算函数：
//! - [`timestamp_ms_to_unix_time_ns`]：将 Unix 毫秒换算为 [`UnixTimeNs`]，溢出时拒绝；
//! - [`unix_time_ns_to_timestamp_ms_checked`]：将 [`UnixTimeNs`] 无损换算回 Unix 毫秒，
//!   存在非零亚毫秒纳秒时拒绝截断。

use crate::Timestamp;
use temporal::{PrecisionLossPolicy, TimePrecision, stored_to_unix_ns, unix_ns_to_stored};

pub use temporal::{
    CivilDate, ObservationGranularity, ObservationPeriod, PrecisionError, TemporalError, UnixTimeNs,
};

/// `UnixTimeNs` 的严格 JSON 字符串编解码辅助模块（GSTS §10.1：64 位规范整数字符串）。
pub(crate) mod serde_unix_time_ns {
    use serde::Deserialize;
    use serde::de::{self, Deserializer};
    use serde::ser::Serializer;
    use temporal::UnixTimeNs;

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde #[serde(with)] 序列化回调要求固定按引用接收字段"
    )]
    pub(crate) fn serialize<S: Serializer>(
        value: &UnixTimeNs,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&value.as_unix_nanos().to_string())
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<UnixTimeNs, D::Error> {
        let raw = String::deserialize(deserializer)?;
        parse_strict_i64_str(&raw).map(UnixTimeNs::from_unix_nanos).map_err(de::Error::custom)
    }

    pub(crate) fn parse_strict_i64_str(raw: &str) -> Result<i64, String> {
        let bytes = raw.as_bytes();
        if bytes.is_empty() {
            return Err("UnixTimeNs 整数字符串不能为空".to_string());
        }
        let valid_shape = if bytes == b"0" {
            true
        } else {
            let digits = match bytes.first() {
                Some(b'-') => &bytes[1..],
                _ => bytes,
            };
            matches!(digits.first(), Some(b'1'..=b'9')) && digits.iter().all(u8::is_ascii_digit)
        };
        if !valid_shape {
            return Err(format!("UnixTimeNs 必须为规范十进制整数字符串，拒绝 {raw:?}"));
        }
        raw.parse::<i64>().map_err(|_| format!("UnixTimeNs 超出 i64 纳秒范围: {raw:?}"))
    }
}

/// `Option<UnixTimeNs>` 的严格 JSON 字符串编解码辅助模块（GSTS §10.1）。
pub(crate) mod serde_unix_time_ns_option {
    use super::serde_unix_time_ns::parse_strict_i64_str;
    use serde::Deserialize;
    use serde::de::{self, Deserializer};
    use serde::ser::Serializer;
    use temporal::UnixTimeNs;

    #[expect(
        clippy::ref_option,
        reason = "serde #[serde(with)] 序列化回调要求固定按 &Option<T> 接收字段"
    )]
    pub(crate) fn serialize<S: Serializer>(
        value: &Option<UnixTimeNs>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value {
            Some(ts) => serializer.serialize_some(&ts.as_unix_nanos().to_string()),
            None => serializer.serialize_none(),
        }
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<UnixTimeNs>, D::Error> {
        let raw = Option::<String>::deserialize(deserializer)?;
        match raw {
            None => Ok(None),
            Some(text) => parse_strict_i64_str(&text)
                .map(|ns| Some(UnixTimeNs::from_unix_nanos(ns)))
                .map_err(de::Error::custom),
        }
    }
}

/// `Option<CivilDate>` 的规范 `YYYY-MM-DD` JSON 编解码辅助模块（GSTS §10.1）。
pub(crate) mod serde_civil_date_option {
    use serde::Deserialize;
    use serde::de::{self, Deserializer};
    use serde::ser::Serializer;
    use std::str::FromStr;
    use temporal::CivilDate;

    #[expect(
        clippy::ref_option,
        clippy::trivially_copy_pass_by_ref,
        reason = "serde #[serde(with)] 序列化回调要求固定按 &Option<T> 接收字段"
    )]
    pub(crate) fn serialize<S: Serializer>(
        value: &Option<CivilDate>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value {
            Some(date) => serializer.serialize_some(&date.to_string()),
            None => serializer.serialize_none(),
        }
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<CivilDate>, D::Error> {
        let raw = Option::<String>::deserialize(deserializer)?;
        match raw {
            None => Ok(None),
            Some(text) => {
                if text.len() != 10 {
                    return Err(de::Error::custom(format!(
                        "CivilDate 必须严格符合 YYYY-MM-DD 格式: {text:?}"
                    )));
                }
                CivilDate::from_str(&text)
                    .map(Some)
                    .map_err(|err| de::Error::custom(format!("非法 CivilDate({text:?}): {err}")))
            }
        }
    }
}

/// 将 [`Timestamp`]（UTC Unix 毫秒）受检换算为 [`UnixTimeNs`]。
///
/// # Errors
///
/// 当毫秒值乘以 `1_000_000` 超出 `i64` 纳秒表示范围时，返回
/// [`TemporalError::Precision`]`(`[`PrecisionError::Overflow`]`)`。
///
/// # Examples
///
/// ```
/// use domainx::{PrecisionError, TemporalError, UnixTimeNs, timestamp_ms_to_unix_time_ns};
///
/// let ts = timestamp_ms_to_unix_time_ns(1_700_000_000_000)?;
/// assert_eq!(ts, UnixTimeNs::from_unix_nanos(1_700_000_000_000_000_000));
/// assert_eq!(
///     timestamp_ms_to_unix_time_ns(i64::MAX),
///     Err(TemporalError::Precision(PrecisionError::Overflow))
/// );
/// # Ok::<(), TemporalError>(())
/// ```
pub fn timestamp_ms_to_unix_time_ns(ms: Timestamp) -> Result<UnixTimeNs, TemporalError> {
    let nanos = stored_to_unix_ns(ms, TimePrecision::Milliseconds)?;
    Ok(UnixTimeNs::from_unix_nanos(nanos))
}

/// 将 [`UnixTimeNs`] 无损换算为 [`Timestamp`]（UTC Unix 毫秒）。
///
/// # Errors
///
/// 仅当纳秒值严格对齐整毫秒（`as_unix_nanos() % 1_000_000 == 0`）时成功；
/// 任何非零亚毫秒分量（无论正负时刻）均拒绝截断，返回
/// [`TemporalError::Precision`]`(`[`PrecisionError::PrecisionLoss`]`)`。
///
/// # Examples
///
/// ```
/// use domainx::{
///     PrecisionError, TemporalError, UnixTimeNs, unix_time_ns_to_timestamp_ms_checked,
/// };
///
/// let exact = UnixTimeNs::from_unix_nanos(1_700_000_000_000_000_000);
/// assert_eq!(unix_time_ns_to_timestamp_ms_checked(exact)?, 1_700_000_000_000);
///
/// let sub_ms = UnixTimeNs::from_unix_nanos(1_700_000_000_000_000_001);
/// assert_eq!(
///     unix_time_ns_to_timestamp_ms_checked(sub_ms),
///     Err(TemporalError::Precision(PrecisionError::PrecisionLoss))
/// );
/// # Ok::<(), TemporalError>(())
/// ```
pub fn unix_time_ns_to_timestamp_ms_checked(ts: UnixTimeNs) -> Result<Timestamp, TemporalError> {
    let ms = unix_ns_to_stored(
        ts.as_unix_nanos(),
        TimePrecision::Milliseconds,
        PrecisionLossPolicy::Reject,
    )?;
    Ok(ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX_SAFE_MS: Timestamp = i64::MAX / 1_000_000;
    const MIN_SAFE_MS: Timestamp = i64::MIN / 1_000_000;

    #[test]
    fn roundtrips_epoch_positive_negative_and_boundary_safe_ms() {
        let cases =
            [0, 1, -1, 42, -42, 1_700_000_000_000, -1_700_000_000_000, MAX_SAFE_MS, MIN_SAFE_MS];

        for ms in cases {
            let ns = timestamp_ms_to_unix_time_ns(ms).expect("safe ms must convert to UnixTimeNs");
            assert_eq!(ns.as_unix_nanos(), ms * 1_000_000);
            let back =
                unix_time_ns_to_timestamp_ms_checked(ns).expect("exact ms nanos must roundtrip");
            assert_eq!(back, ms);
        }
    }

    #[test]
    fn rejects_timestamp_ms_overflow_in_both_directions() {
        for bad_ms in [MAX_SAFE_MS + 1, MIN_SAFE_MS - 1, i64::MAX, i64::MIN] {
            let err =
                timestamp_ms_to_unix_time_ns(bad_ms).expect_err("overflow ms must be rejected");
            assert_eq!(err, TemporalError::Precision(PrecisionError::Overflow));
            assert_eq!(err.code(), "PREC_OVERFLOW");
        }
    }

    #[test]
    fn rejects_sub_millisecond_nanos_truncation() {
        let sub_ms_cases = [
            UnixTimeNs::from_unix_nanos(1),
            UnixTimeNs::from_unix_nanos(999_999),
            UnixTimeNs::from_unix_nanos(1_000_001),
            UnixTimeNs::from_unix_nanos(-1),
            UnixTimeNs::from_unix_nanos(-999_999),
            UnixTimeNs::from_unix_nanos(-1_000_001),
            UnixTimeNs::MAX,
            UnixTimeNs::MIN,
        ];

        for ts in sub_ms_cases {
            let err = unix_time_ns_to_timestamp_ms_checked(ts)
                .expect_err("non-zero sub-ms nanos must be rejected");
            assert_eq!(err, TemporalError::Precision(PrecisionError::PrecisionLoss));
            assert_eq!(err.code(), "PREC_LOSS_REJECTED");
        }
    }
}
