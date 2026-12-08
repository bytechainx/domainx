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
