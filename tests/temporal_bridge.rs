#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    reason = "集成测试允许断言式 unwrap/expect/panic"
)]
//! E-01（`domainx -> temporal`）公开重导出与毫秒/纳秒受检桥接集成测试。

use domainx::{
    CivilDate, InstrumentKey, ObservationGranularity, ObservationPeriod, PrecisionError,
    TemporalError, Timestamp, UnixTimeNs, timestamp_ms_to_unix_time_ns,
    unix_time_ns_to_timestamp_ms_checked,
};
use static_assertions::assert_impl_all;

assert_impl_all!(UnixTimeNs: Copy, Clone, Eq, Ord, std::hash::Hash, Send, Sync);
assert_impl_all!(CivilDate: Copy, Clone, Eq, Ord, std::hash::Hash, Send, Sync);
assert_impl_all!(ObservationPeriod: Clone, Eq, std::hash::Hash, Send, Sync);
assert_impl_all!(TemporalError: std::error::Error, Copy, Eq, Send, Sync);

#[test]
fn root_and_time_module_reexports_are_type_identical() {
    let d1: CivilDate = domainx::time::CivilDate::try_new(2026, 12, 8).unwrap();
    let d2: temporal::CivilDate = d1;
    assert_eq!(d1, d2);

    let start = CivilDate::try_new(2026, 1, 1).unwrap();
    let end = CivilDate::try_new(2026, 4, 1).unwrap();
    let period =
        ObservationPeriod::try_new(start, end, ObservationGranularity::Quarter, "gregorian-v1")
            .unwrap();
    assert!(period.contains(CivilDate::try_new(2026, 2, 15).unwrap()));
    assert!(!period.contains(end));

    // 确认 InstrumentKey 与既有类型未受破坏
    let key = InstrumentKey { exchange: "bea".into(), symbol: "NIPA:T10101".into() };
    assert_eq!(key.exchange, "bea");
}

#[test]
fn checked_bridge_roundtrips_safe_timestamps() {
    const MAX_SAFE_MS: Timestamp = i64::MAX / 1_000_000;
    const MIN_SAFE_MS: Timestamp = i64::MIN / 1_000_000;

    for ms in [0, 1, -1, 1_700_000_000_000, -1_700_000_000_000, MAX_SAFE_MS, MIN_SAFE_MS] {
        let ts = timestamp_ms_to_unix_time_ns(ms).unwrap();
        assert_eq!(ts, domainx::time::timestamp_ms_to_unix_time_ns(ms).unwrap());
        assert_eq!(unix_time_ns_to_timestamp_ms_checked(ts).unwrap(), ms);
        assert_eq!(domainx::time::unix_time_ns_to_timestamp_ms_checked(ts).unwrap(), ms);
    }
}

#[test]
fn checked_bridge_rejects_overflow_and_sub_ms_loss() {
    const MAX_SAFE_MS: Timestamp = i64::MAX / 1_000_000;
    const MIN_SAFE_MS: Timestamp = i64::MIN / 1_000_000;

    for overflow_ms in [MAX_SAFE_MS + 1, MIN_SAFE_MS - 1, i64::MAX, i64::MIN] {
        let err = timestamp_ms_to_unix_time_ns(overflow_ms).unwrap_err();
        assert_eq!(err, TemporalError::Precision(PrecisionError::Overflow));
        assert_eq!(err.code(), "PREC_OVERFLOW");
    }

    for sub_ms_ns in [1, 500_000, 999_999, 1_000_001, -1, -500_000, -999_999, -1_000_001] {
        let err = unix_time_ns_to_timestamp_ms_checked(UnixTimeNs::from_unix_nanos(sub_ms_ns))
            .unwrap_err();
        assert_eq!(err, TemporalError::Precision(PrecisionError::PrecisionLoss));
        assert_eq!(err.code(), "PREC_LOSS_REJECTED");
    }

    assert_eq!(
        unix_time_ns_to_timestamp_ms_checked(UnixTimeNs::MAX),
        Err(TemporalError::Precision(PrecisionError::PrecisionLoss))
    );
    assert_eq!(
        unix_time_ns_to_timestamp_ms_checked(UnixTimeNs::MIN),
        Err(TemporalError::Precision(PrecisionError::PrecisionLoss))
    );
}
