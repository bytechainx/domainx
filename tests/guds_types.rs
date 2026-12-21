//! GUDS 基础类型的边界与 serde 回归测试。

use domainx::{CanonicalString, DimensionId, ExactUint64, MissingReason, UnitId, ValuePresence};
use std::str::FromStr;

#[test]
fn exact_uint64_round_trips_and_rejects_invalid_values() {
    let value = ExactUint64::new(u64::MAX);
    assert_eq!(value.get(), u64::MAX);
    assert_eq!(value.to_string(), u64::MAX.to_string());
    assert_eq!(ExactUint64::from_str("42").unwrap().get(), 42);
    assert!(ExactUint64::from_str("-1").is_err());
    assert!(ExactUint64::try_from(u128::from(u64::MAX) + 1).is_err());
}

#[test]
fn text_types_reject_boundary_whitespace_and_round_trip_json() {
    let value = CanonicalString::try_new("metadata-v1").unwrap();
    assert_eq!(value.as_str(), "metadata-v1");
    assert!(CanonicalString::try_new(" metadata-v1").is_err());
    assert!(DimensionId::try_new("dimension.price").is_ok());
    assert!(UnitId::try_new("USD").is_ok());

    let json = serde_json::to_string(&value).unwrap();
    assert_eq!(serde_json::from_str::<CanonicalString>(&json).unwrap(), value);
}

#[test]
fn controlled_enums_have_stable_wire_values() {
    assert_eq!(ValuePresence::Known.to_string(), "Known");
    assert_eq!(ValuePresence::from_str("NotApplicable").unwrap(), ValuePresence::NotApplicable);
    assert!(ValuePresence::from_str("Present").is_err());
    assert_eq!(MissingReason::NotPublished.to_string(), "NotPublished");
    assert_eq!(MissingReason::from_str("ExpectedMissing").unwrap(), MissingReason::ExpectedMissing);
    assert!(MissingReason::from_str("Unknown").is_err());

    assert_eq!(serde_json::to_string(&ValuePresence::Known).unwrap(), "\"Known\"");
    assert_eq!(serde_json::to_string(&MissingReason::NotApplicable).unwrap(), "\"NotApplicable\"");
}
