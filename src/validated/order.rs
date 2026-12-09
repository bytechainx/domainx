//! 受检订单值对象与反绕过校验入口（TC-005）。

use super::{DomainValidationError, StrictInstrumentSpecWire, ValidatedTimeInForce};
use crate::{
    Decimal, InstrumentIdentity, InstrumentSpec, Order, OrderSide, OrderStatus, OrderType,
    StrongOrderId, TemporalError, TimeInForce, UnixTimeNs, timestamp_ms_to_unix_time_ns,
    unix_time_ns_to_timestamp_ms_checked, validate_non_negative_quantities, validate_order,
    validate_order_prices, validate_price_tick, validate_qty_step, validate_quantity_balance,
};
use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize};

fn validate_order_status_quantities(
    status: &OrderStatus,
    quantity: Decimal,
    filled_quantity: Decimal,
    remaining_quantity: Decimal,
) -> Result<(), DomainValidationError> {
    match status {
        OrderStatus::New | OrderStatus::PendingNew | OrderStatus::Rejected => {
            if !filled_quantity.is_zero() {
                return Err(DomainValidationError::InvalidOrderStatusQuantity(format!(
                    "状态 {status:?} 要求 filled_quantity == 0，实际为 {filled_quantity}"
                )));
            }
        }
        OrderStatus::PartiallyFilled => {
            if !filled_quantity.is_sign_positive() || !remaining_quantity.is_sign_positive() {
                return Err(DomainValidationError::InvalidOrderStatusQuantity(format!(
                    "状态 PartiallyFilled 要求 filled_quantity({filled_quantity}) 与 \
                     remaining_quantity({remaining_quantity}) 均严格为正"
                )));
            }
        }
        OrderStatus::Filled => {
            if !remaining_quantity.is_zero() || filled_quantity != quantity {
                return Err(DomainValidationError::InvalidOrderStatusQuantity(format!(
                    "状态 Filled 要求 remaining_quantity == 0 且 filled_quantity == quantity({quantity})，\
                     实际 filled={filled_quantity}, remaining={remaining_quantity}"
                )));
            }
        }
        OrderStatus::Canceled
        | OrderStatus::Expired
        | OrderStatus::PendingCancel
        | OrderStatus::PendingReplace => {}
    }
    Ok(())
}

fn validate_optional_client_order_id(
    raw: Option<&str>,
) -> Result<Option<String>, DomainValidationError> {
    match raw {
        None => Ok(None),
        Some(value) => {
            if value.is_empty()
                || value.trim().is_empty()
                || value.trim() != value
                || value.chars().any(char::is_control)
            {
                return Err(DomainValidationError::InvalidClientOrderId);
            }
            Ok(Some(value.to_string()))
        }
    }
}

/// 经过完整身份、规格、tick/step、数量、价格与时间校验的可信订单值对象（TC-005）。
///
/// 全部字段私有，只能通过 [`try_validate_order`]、[`Self::try_from_raw`] 或
/// 强制复检的自定义 [`Deserialize`] 构造。
///
/// 安全信任边界说明：反序列化仅证明订单字段与其内嵌 `spec` 之间自洽（并拒绝任何未知字段）；
/// 面对不可信外部输入时，消费方必须调用 [`Self::verify_against_spec`] 与权威品种主数据核验。
///
/// ```compile_fail,E0616
/// use domainx::ValidatedOrder;
///
/// fn bypass(order: ValidatedOrder) -> domainx::Decimal {
///     order.quantity
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidatedOrder {
    order_id: StrongOrderId,
    instrument: InstrumentIdentity,
    spec: InstrumentSpec,
    side: OrderSide,
    order_type: OrderType,
    status: OrderStatus,
    price: Option<Decimal>,
    stop_price: Option<Decimal>,
    quantity: Decimal,
    filled_quantity: Decimal,
    remaining_quantity: Decimal,
    avg_fill_price: Option<Decimal>,
    time_in_force: ValidatedTimeInForce,
    #[serde(with = "crate::time::serde_unix_time_ns")]
    created_at: UnixTimeNs,
    #[serde(with = "crate::time::serde_unix_time_ns")]
    updated_at: UnixTimeNs,
    client_order_id: Option<String>,
}

struct ValidatedOrderParts {
    order_id: StrongOrderId,
    instrument: InstrumentIdentity,
    spec: InstrumentSpec,
    side: OrderSide,
    order_type: OrderType,
    status: OrderStatus,
    price: Option<Decimal>,
    stop_price: Option<Decimal>,
    quantity: Decimal,
    filled_quantity: Decimal,
    remaining_quantity: Decimal,
    avg_fill_price: Option<Decimal>,
    time_in_force: ValidatedTimeInForce,
    created_at: UnixTimeNs,
    updated_at: UnixTimeNs,
    client_order_id: Option<String>,
}

impl ValidatedOrder {
    /// 结合完整 [`InstrumentIdentity`] 与 [`InstrumentSpec`] 校验存量 [`Order`] 并构造受检实例。
    ///
    /// # Errors
    ///
    /// 当任一身份、强类型 ID、规格、tick/step、数量、价格或时间不变量失败时返回
    /// [`DomainValidationError`]。
    pub fn try_from_raw(
        raw: &Order,
        instrument: InstrumentIdentity,
        spec: &InstrumentSpec,
    ) -> Result<Self, DomainValidationError> {
        try_validate_order(raw, instrument, spec)
    }

    fn try_from_parts(parts: ValidatedOrderParts) -> Result<Self, DomainValidationError> {
        parts.spec.validate()?;

        let expected_key = parts.instrument.to_instrument_key();
        if parts.spec.instrument != expected_key {
            return Err(DomainValidationError::InstrumentMismatch {
                field: "spec.instrument",
                expected: expected_key,
                actual: parts.spec.instrument,
            });
        }

        validate_non_negative_quantities(
            parts.quantity,
            parts.filled_quantity,
            parts.remaining_quantity,
        )?;
        validate_quantity_balance(parts.quantity, parts.filled_quantity, parts.remaining_quantity)?;
        validate_qty_step(parts.quantity, &parts.spec)?;
        if parts.filled_quantity.is_sign_positive() {
            validate_qty_step(parts.filled_quantity, &parts.spec)?;
        }
        if parts.remaining_quantity.is_sign_positive() {
            validate_qty_step(parts.remaining_quantity, &parts.spec)?;
        }

        validate_order_status_quantities(
            &parts.status,
            parts.quantity,
            parts.filled_quantity,
            parts.remaining_quantity,
        )?;

        validate_order_prices(&parts.order_type, parts.price, parts.stop_price)?;
        if let Some(price) = parts.price {
            validate_price_tick(price, &parts.spec)?;
        }
        if let Some(stop_price) = parts.stop_price {
            validate_price_tick(stop_price, &parts.spec)?;
        }
        if let Some(avg_fill_price) = parts.avg_fill_price {
            if parts.filled_quantity.is_zero() {
                return Err(DomainValidationError::InvalidAvgFillPrice(
                    "filled_quantity 为 0 时不允许设置 avg_fill_price".to_string(),
                ));
            }
            if avg_fill_price <= Decimal::ZERO {
                return Err(DomainValidationError::InvalidAvgFillPrice(format!(
                    "avg_fill_price 必须严格为正: {avg_fill_price}"
                )));
            }
        }

        if parts.created_at > parts.updated_at {
            return Err(DomainValidationError::InvalidTimeOrder {
                created_at: parts.created_at,
                updated_at: parts.updated_at,
            });
        }
        if let ValidatedTimeInForce::Gtd(deadline) = parts.time_in_force
            && deadline < parts.created_at
        {
            return Err(DomainValidationError::InvalidGtdDeadline {
                deadline,
                created_at: parts.created_at,
            });
        }

        let client_order_id = validate_optional_client_order_id(parts.client_order_id.as_deref())?;

        Ok(Self {
            order_id: parts.order_id,
            instrument: parts.instrument,
            spec: parts.spec,
            side: parts.side,
            order_type: parts.order_type,
            status: parts.status,
            price: parts.price,
            stop_price: parts.stop_price,
            quantity: parts.quantity,
            filled_quantity: parts.filled_quantity,
            remaining_quantity: parts.remaining_quantity,
            avg_fill_price: parts.avg_fill_price,
            time_in_force: parts.time_in_force,
            created_at: parts.created_at,
            updated_at: parts.updated_at,
            client_order_id,
        })
    }

    /// 将订单内嵌的标的规格与权威品种主数据比对（不可信外部 JSON 反序列化后的强制核验入口）。
    ///
    /// # Errors
    ///
    /// 当权威规格本身无效或与本订单内嵌 `spec` 不一致时返回 [`DomainValidationError`]。
    pub fn verify_against_spec(
        &self,
        authoritative: &InstrumentSpec,
    ) -> Result<(), DomainValidationError> {
        authoritative.validate()?;
        if &self.spec != authoritative {
            return Err(DomainValidationError::AuthoritativeSpecMismatch {
                embedded: Box::new(self.spec.clone()),
                authoritative: Box::new(authoritative.clone()),
            });
        }
        Ok(())
    }

    /// 无损投影回存量 [`Order`] DTO（当时间戳含亚毫秒纳秒时拒绝截断）。
    ///
    /// # Errors
    ///
    /// 当 `created_at`、`updated_at` 或 GTD 截止时刻存在非零亚毫秒分量时返回 [`TemporalError`]。
    pub fn to_legacy_order(&self) -> Result<Order, TemporalError> {
        let created_at = unix_time_ns_to_timestamp_ms_checked(self.created_at)?;
        let updated_at = unix_time_ns_to_timestamp_ms_checked(self.updated_at)?;
        let time_in_force = match self.time_in_force {
            ValidatedTimeInForce::Gtc => TimeInForce::Gtc,
            ValidatedTimeInForce::Ioc => TimeInForce::Ioc,
            ValidatedTimeInForce::Fok => TimeInForce::Fok,
            ValidatedTimeInForce::Gtd(deadline) => {
                TimeInForce::Gtd(unix_time_ns_to_timestamp_ms_checked(deadline)?)
            }
        };
        Ok(Order {
            order_id: self.order_id.as_str().to_string(),
            instrument: self.instrument.to_instrument_key(),
            side: self.side.clone(),
            order_type: self.order_type.clone(),
            status: self.status.clone(),
            price: self.price,
            stop_price: self.stop_price,
            quantity: self.quantity,
            filled_quantity: self.filled_quantity,
            remaining_quantity: self.remaining_quantity,
            avg_fill_price: self.avg_fill_price,
            time_in_force,
            created_at,
            updated_at,
            client_order_id: self.client_order_id.clone(),
        })
    }

    /// 返回受检强类型订单标识。
    #[must_use]
    pub const fn order_id(&self) -> &StrongOrderId {
        &self.order_id
    }

    /// 返回完整受检标的身份。
    #[must_use]
    pub const fn instrument(&self) -> &InstrumentIdentity {
        &self.instrument
    }

    /// 返回绑定并通过校验的标的规格。
    #[must_use]
    pub const fn spec(&self) -> &InstrumentSpec {
        &self.spec
    }

    /// 返回订单方向。
    #[must_use]
    pub const fn side(&self) -> &OrderSide {
        &self.side
    }

    /// 返回订单类型。
    #[must_use]
    pub const fn order_type(&self) -> &OrderType {
        &self.order_type
    }

    /// 返回订单状态。
    #[must_use]
    pub const fn status(&self) -> &OrderStatus {
        &self.status
    }

    /// 返回限价（已通过 tick 对齐校验）。
    #[must_use]
    pub const fn price(&self) -> Option<Decimal> {
        self.price
    }

    /// 返回止损触发价（已通过 tick 对齐校验）。
    #[must_use]
    pub const fn stop_price(&self) -> Option<Decimal> {
        self.stop_price
    }

    /// 返回下单数量（严格为正且已通过 step 对齐校验）。
    #[must_use]
    pub const fn quantity(&self) -> Decimal {
        self.quantity
    }

    /// 返回已成交数量。
    #[must_use]
    pub const fn filled_quantity(&self) -> Decimal {
        self.filled_quantity
    }

    /// 返回剩余待成交数量。
    #[must_use]
    pub const fn remaining_quantity(&self) -> Decimal {
        self.remaining_quantity
    }

    /// 返回平均成交价格。
    #[must_use]
    pub const fn avg_fill_price(&self) -> Option<Decimal> {
        self.avg_fill_price
    }

    /// 返回受检有效期策略。
    #[must_use]
    pub const fn time_in_force(&self) -> ValidatedTimeInForce {
        self.time_in_force
    }

    /// 返回订单创建时间（权威纳秒时刻）。
    #[must_use]
    pub const fn created_at(&self) -> UnixTimeNs {
        self.created_at
    }

    /// 返回订单最近更新时间（权威纳秒时刻）。
    #[must_use]
    pub const fn updated_at(&self) -> UnixTimeNs {
        self.updated_at
    }

    /// 返回受检客户端订单标识。
    #[must_use]
    pub fn client_order_id(&self) -> Option<&str> {
        self.client_order_id.as_deref()
    }
}

impl<'de> Deserialize<'de> for ValidatedOrder {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct ValidatedOrderWire {
            order_id: StrongOrderId,
            instrument: InstrumentIdentity,
            spec: StrictInstrumentSpecWire,
            side: OrderSide,
            order_type: OrderType,
            status: OrderStatus,
            #[serde(default)]
            price: Option<Decimal>,
            #[serde(default)]
            stop_price: Option<Decimal>,
            quantity: Decimal,
            filled_quantity: Decimal,
            remaining_quantity: Decimal,
            #[serde(default)]
            avg_fill_price: Option<Decimal>,
            time_in_force: ValidatedTimeInForce,
            #[serde(with = "crate::time::serde_unix_time_ns")]
            created_at: UnixTimeNs,
            #[serde(with = "crate::time::serde_unix_time_ns")]
            updated_at: UnixTimeNs,
            #[serde(default)]
            client_order_id: Option<String>,
        }
        let wire = ValidatedOrderWire::deserialize(deserializer)?;
        Self::try_from_parts(ValidatedOrderParts {
            order_id: wire.order_id,
            instrument: wire.instrument,
            spec: wire.spec.into(),
            side: wire.side,
            order_type: wire.order_type,
            status: wire.status,
            price: wire.price,
            stop_price: wire.stop_price,
            quantity: wire.quantity,
            filled_quantity: wire.filled_quantity,
            remaining_quantity: wire.remaining_quantity,
            avg_fill_price: wire.avg_fill_price,
            time_in_force: wire.time_in_force,
            created_at: wire.created_at,
            updated_at: wire.updated_at,
            client_order_id: wire.client_order_id,
        })
        .map_err(de::Error::custom)
    }
}

/// 订单受检入口：校验存量 [`Order`]、完整 [`InstrumentIdentity`] 与 [`InstrumentSpec`]，
/// 仅在全部不变量成立后构造 [`ValidatedOrder`]。
///
/// # Errors
///
/// 当强类型 ID、标的身份匹配、规格有效性、tick/step 对齐、数量守恒、价格组合或
/// 时间戳换算/顺序任一项失败时返回 [`DomainValidationError`]。
pub fn try_validate_order(
    raw: &Order,
    instrument: InstrumentIdentity,
    spec: &InstrumentSpec,
) -> Result<ValidatedOrder, DomainValidationError> {
    let expected_key = instrument.to_instrument_key();
    if raw.instrument != expected_key {
        return Err(DomainValidationError::InstrumentMismatch {
            field: "order.instrument",
            expected: expected_key,
            actual: raw.instrument.clone(),
        });
    }

    validate_order(raw)?;

    let order_id = StrongOrderId::try_new(raw.order_id.as_str())?;
    let created_at = timestamp_ms_to_unix_time_ns(raw.created_at)?;
    let updated_at = timestamp_ms_to_unix_time_ns(raw.updated_at)?;
    let time_in_force = match raw.time_in_force {
        TimeInForce::Gtc => ValidatedTimeInForce::Gtc,
        TimeInForce::Ioc => ValidatedTimeInForce::Ioc,
        TimeInForce::Fok => ValidatedTimeInForce::Fok,
        TimeInForce::Gtd(deadline_ms) => {
            ValidatedTimeInForce::Gtd(timestamp_ms_to_unix_time_ns(deadline_ms)?)
        }
    };

    ValidatedOrder::try_from_parts(ValidatedOrderParts {
        order_id,
        instrument,
        spec: spec.clone(),
        side: raw.side.clone(),
        order_type: raw.order_type.clone(),
        status: raw.status.clone(),
        price: raw.price,
        stop_price: raw.stop_price,
        quantity: raw.quantity,
        filled_quantity: raw.filled_quantity,
        remaining_quantity: raw.remaining_quantity,
        avg_fill_price: raw.avg_fill_price,
        time_in_force,
        created_at,
        updated_at,
        client_order_id: raw.client_order_id.clone(),
    })
}
