//! 产品线分类、衍生品合约参数与完整标的身份（TC-002）。

use super::{IdentityError, validate_non_empty_token};
use crate::{AssetId, CivilDate, Decimal, InstrumentKey};
use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// 交易标的产品线（与 Market Data C-04 `SeriesKey.product_line` 语义对齐）。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProductLine {
    /// 现货市场。
    Spot,
    /// U 本位合约（线性结算）。
    Usdm,
    /// 币本位合约（反向结算）。
    Coinm,
    /// 期权合约。
    Options,
}

impl ProductLine {
    /// 返回与 C-04 `SeriesKey` 对齐的规范小写名称。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Spot => "spot",
            Self::Usdm => "usdm",
            Self::Coinm => "coinm",
            Self::Options => "options",
        }
    }
}

impl fmt::Display for ProductLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ProductLine {
    type Err = IdentityError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "spot" => Ok(Self::Spot),
            "usdm" => Ok(Self::Usdm),
            "coinm" => Ok(Self::Coinm),
            "options" => Ok(Self::Options),
            other => Err(IdentityError::InvalidProductLine(other.to_string())),
        }
    }
}

/// 期权权利方向。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OptionKind {
    /// 看涨期权。
    Call,
    /// 看跌期权。
    Put,
}

/// 衍生品合约身份参数（按产品线适用性受检校验）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContractParams {
    #[serde(with = "crate::time::serde_civil_date_option")]
    expiry: Option<CivilDate>,
    strike: Option<Decimal>,
    option_kind: Option<OptionKind>,
    settlement_asset: Option<AssetId>,
}

impl ContractParams {
    /// 受检构造通用衍生品合约参数。
    ///
    /// - 若设置 `strike`，必须严格为正且同时提供 `option_kind` 与 `expiry`；
    /// - 若设置 `option_kind`，必须同时提供 `strike` 与 `expiry`。
    ///
    /// # Errors
    ///
    /// 当期权字段组合不完整或执行价非正时返回 [`IdentityError::InvalidContractParams`]。
    pub fn try_new(
        expiry: Option<CivilDate>,
        strike: Option<Decimal>,
        option_kind: Option<OptionKind>,
        settlement_asset: Option<AssetId>,
    ) -> Result<Self, IdentityError> {
        if let Some(strike_val) = strike
            && strike_val <= Decimal::ZERO
        {
            return Err(IdentityError::InvalidContractParams {
                product_line: ProductLine::Options,
                reason: format!("期权执行价必须严格为正: {strike_val}"),
            });
        }
        if strike.is_some() != option_kind.is_some() {
            return Err(IdentityError::InvalidContractParams {
                product_line: ProductLine::Options,
                reason: "strike 与 option_kind 必须同时出现或同时缺省".to_string(),
            });
        }
        if strike.is_some() && expiry.is_none() {
            return Err(IdentityError::InvalidContractParams {
                product_line: ProductLine::Options,
                reason: "期权合约参数必须指定到期日 expiry".to_string(),
            });
        }
        Ok(Self { expiry, strike, option_kind, settlement_asset })
    }

    /// 构造永续合约参数（无到期日、无期权参数）。
    #[must_use]
    pub const fn perpetual(settlement_asset: Option<AssetId>) -> Self {
        Self { expiry: None, strike: None, option_kind: None, settlement_asset }
    }

    /// 构造交割期货合约参数。
    #[must_use]
    pub const fn dated_futures(expiry: CivilDate, settlement_asset: Option<AssetId>) -> Self {
        Self { expiry: Some(expiry), strike: None, option_kind: None, settlement_asset }
    }

    /// 受检构造期权合约参数（强制到期日、严格正执行价与期权方向）。
    ///
    /// # Errors
    ///
    /// 当执行价非正时返回 [`IdentityError::InvalidContractParams`]。
    pub fn try_option(
        expiry: CivilDate,
        strike: Decimal,
        option_kind: OptionKind,
        settlement_asset: Option<AssetId>,
    ) -> Result<Self, IdentityError> {
        Self::try_new(Some(expiry), Some(strike), Some(option_kind), settlement_asset)
    }

    /// 返回交割或到期日期（永续合约为 `None`）。
    #[must_use]
    pub const fn expiry(&self) -> Option<CivilDate> {
        self.expiry
    }

    /// 返回期权执行价（非期权为 `None`）。
    #[must_use]
    pub const fn strike(&self) -> Option<Decimal> {
        self.strike
    }

    /// 返回期权方向（非期权为 `None`）。
    #[must_use]
    pub const fn option_kind(&self) -> Option<OptionKind> {
        self.option_kind
    }

    /// 返回显式声明的结算资产代码。
    #[must_use]
    pub const fn settlement_asset(&self) -> Option<&AssetId> {
        self.settlement_asset.as_ref()
    }
}

impl<'de> Deserialize<'de> for ContractParams {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct ContractParamsWire {
            #[serde(default, with = "crate::time::serde_civil_date_option")]
            expiry: Option<CivilDate>,
            #[serde(default)]
            strike: Option<Decimal>,
            #[serde(default)]
            option_kind: Option<OptionKind>,
            #[serde(default)]
            settlement_asset: Option<AssetId>,
        }
        let wire = ContractParamsWire::deserialize(deserializer)?;
        Self::try_new(wire.expiry, wire.strike, wire.option_kind, wire.settlement_asset)
            .map_err(de::Error::custom)
    }
}

/// 完整受检标的身份（`venue + product_line + symbol + optional contract_params`；TC-002）。
///
/// 同名 `BTCUSDT` 在 `ProductLine::Spot` 与 `ProductLine::Usdm` 下拥有完全不同的身份与哈希，
/// 杜绝跨产品线静默碰撞；`venue` 与 `symbol` 严格大小写敏感（对齐 Market Data C-04 `SeriesKey`，
/// 不做隐式大小写折叠，调用方应在入站映射层完成规范化）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstrumentIdentity {
    venue: String,
    product_line: ProductLine,
    symbol: String,
    contract_params: Option<ContractParams>,
}

impl InstrumentIdentity {
    /// 受检构造完整标的身份。
    ///
    /// # Errors
    ///
    /// 当 `venue`/`symbol` 不合法，或 `contract_params` 与 `product_line` 约束冲突时返回 [`IdentityError`]。
    pub fn try_new(
        venue: impl Into<String>,
        product_line: ProductLine,
        symbol: impl Into<String>,
        contract_params: Option<ContractParams>,
    ) -> Result<Self, IdentityError> {
        let venue = venue.into();
        let symbol = symbol.into();
        validate_non_empty_token(&venue, "venue")?;
        validate_non_empty_token(&symbol, "symbol")?;

        match product_line {
            ProductLine::Spot => {
                if contract_params.is_some() {
                    return Err(IdentityError::InvalidContractParams {
                        product_line,
                        reason: "现货标的不得携带衍生品 contract_params".to_string(),
                    });
                }
            }
            ProductLine::Usdm | ProductLine::Coinm => {
                if let Some(ref params) = contract_params
                    && (params.strike().is_some() || params.option_kind().is_some())
                {
                    return Err(IdentityError::InvalidContractParams {
                        product_line,
                        reason: "线性/反向期货不得携带期权 strike 或 option_kind".to_string(),
                    });
                }
            }
            ProductLine::Options => {
                let Some(ref params) = contract_params else {
                    return Err(IdentityError::InvalidContractParams {
                        product_line,
                        reason: "期权标的必须提供包含 expiry/strike/option_kind 的 contract_params"
                            .to_string(),
                    });
                };
                if params.expiry().is_none()
                    || params.strike().is_none()
                    || params.option_kind().is_none()
                {
                    return Err(IdentityError::InvalidContractParams {
                        product_line,
                        reason: "期权标的缺少必填的 expiry、strike 或 option_kind".to_string(),
                    });
                }
            }
        }

        Ok(Self { venue, product_line, symbol, contract_params })
    }

    /// 从既有二元 [`InstrumentKey`] 显式受检构造完整 [`InstrumentIdentity`]。
    ///
    /// # Errors
    ///
    /// 当 `key.exchange` 或 `key.symbol` 为空/含非法字符，或合约参数与产品线冲突时返回 [`IdentityError`]。
    pub fn try_from_key(
        key: &InstrumentKey,
        product_line: ProductLine,
        contract_params: Option<ContractParams>,
    ) -> Result<Self, IdentityError> {
        Self::try_new(key.exchange.as_str(), product_line, key.symbol.as_str(), contract_params)
    }

    /// 投影回存量二元 [`InstrumentKey`]（用于兼容旧 DTO 边界；会丢弃产品线与合约参数维度）。
    #[must_use]
    pub fn to_instrument_key(&self) -> InstrumentKey {
        InstrumentKey { exchange: self.venue.clone(), symbol: self.symbol.clone() }
    }

    /// 返回交易场所或 provider 标识。
    #[must_use]
    pub fn venue(&self) -> &str {
        &self.venue
    }

    /// 返回产品线分类。
    #[must_use]
    pub const fn product_line(&self) -> ProductLine {
        self.product_line
    }

    /// 返回场所原生标的符号。
    #[must_use]
    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    /// 返回衍生品合约参数（现货恒为 `None`）。
    #[must_use]
    pub const fn contract_params(&self) -> Option<&ContractParams> {
        self.contract_params.as_ref()
    }
}

impl fmt::Display for InstrumentIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}|{}|{}", self.venue, self.product_line, self.symbol)
    }
}

impl<'de> Deserialize<'de> for InstrumentIdentity {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct InstrumentIdentityWire {
            venue: String,
            product_line: ProductLine,
            symbol: String,
            #[serde(default)]
            contract_params: Option<ContractParams>,
        }
        let wire = InstrumentIdentityWire::deserialize(deserializer)?;
        Self::try_new(wire.venue, wire.product_line, wire.symbol, wire.contract_params)
            .map_err(de::Error::custom)
    }
}

impl InstrumentKey {
    /// 将存量二元 [`InstrumentKey`] 显式受检映射为完整 [`InstrumentIdentity`]（TC-002）。
    ///
    /// 本方法绝不从 `symbol` 文本猜测产品线；调用方必须显式声明 [`ProductLine`]
    /// 及适用的 [`ContractParams`]。
    ///
    /// # Errors
    ///
    /// 当 `exchange`/`symbol` 不合法，或 `contract_params` 与 `product_line` 冲突时返回 [`IdentityError`]。
    pub fn try_into_identity(
        &self,
        product_line: ProductLine,
        contract_params: Option<ContractParams>,
    ) -> Result<InstrumentIdentity, IdentityError> {
        InstrumentIdentity::try_from_key(self, product_line, contract_params)
    }
}
