# 变更记录

本仓库从独立 Git 源码版本 `0.1.5` 开始维护，不发布到 crates.io。

## [0.2.0] - 2026-12-24

### 新增

- 强类型订单、持仓、成交、回报与组合 ID，`AssetId`、`InstrumentSpec` 及 tick / step 校验。
- GSTS 资产与合约身份边界、受检订单和成交入口、单位与汇率值对象，以及跨资产组合估值。
- `FiniteF64`、`NumericMode` 与带来源信息的十进制值，明确近似数值边界。
- GUDS 基础类型 `CanonicalString`、`DimensionId`、`ExactUint64`、`MissingReason`、`UnitId`、`ValuePresence` 及错误类型 `GudsTypeError`。

### 变更

- 版本升级至 `0.2.0`（按 `TYPE-D4` / `TYPE-D2b` Batch 2 候选合同路线演进）。
- `decimalx` 依赖修订由 `699111b` 对齐为 `0b042ad`（`0b042ade966aa5c8ce810f8f13ff06c3a929a416`）。
- 依据已授权跨仓边 `E-01`（`TYPE-D2b` PR `#1897`）新增 `temporal`（`0.1.1` / `f5413b71b7cd0369935bd6b7adc34b40b4d33096`）依赖。
- 新增 `time` 模块并在 crate 根公开重导出 `UnixTimeNs`、`CivilDate`、`ObservationPeriod`、`TemporalError`、`PrecisionError`，以及 `timestamp_ms_to_unix_time_ns` / `unix_time_ns_to_timestamp_ms_checked` 受检双向转换函数（拒绝溢出与亚毫秒截断）。

### 说明

- 保持 `InstrumentKey`、`Timestamp`、订单/持仓/成交/执行回报/组合等既有公开类型与 `bea.rs`（`E-05`）零破坏兼容；不发布到 crates.io。

## [0.1.8] - 2026-11-17

### 变更

- `decimalx` 依赖由 `0.1.9` / `dd5ef8a` 升级为 `0.2.0` / `3f35db6`（decimalx MR !1 冗余 API 移除；rev 与 workspace `crates.lock.json` 登记 SHA 对齐）。

### 说明

- 0.1.8 仅升级底座依赖；公开 API 与 0.1.7 相同；不发布到 crates.io。

## [0.1.7] - 2026-11-14

### 测试

- 补齐 `DX-VAL-003` 的价格组合分支：Market / Limit 拒绝 `stop_price`、StopMarket 缺 `stop_price` 拒绝、StopLimit 缺 `price` 拒绝、Market 无价格正例（G-01，5 条）。
- 补齐 6 个外部标记枚举共 29 个变体的 camelCase wire 名断言，并在 crate 内加穷尽匹配守卫（G-02）。
- 补齐 `Portfolio.commissions` 的「缺失 → `[]`」「`null` → 反序列化失败」「显式 `[]`」三态用例（G-03）。
- 公开 API 与运行行为不变。

### 说明

- 0.1.7 为测试补充版本，公开 API 与 0.1.6 相同；不发布到 crates.io。

## [0.1.6] - 2026-11-13

### 变更

- 将本体角色登记为 `kernel`，与 Feature 008 冻结名册一致；公开 API 不变。
- `decimalx` 由 `path = "../decimalx"` 改为 Git 依赖（Goal 029 T010 / DDR-028）；只克隆本仓即可构建。

### 说明

- 0.1.6 按 GOAL-DOMAINX-016 作为内部制品发布；不发布到 crates.io。
- 公开 API 与 0.1.5 相同。

## [0.1.5] - 2026-09-23 — bytechainx 初始迁移

### 说明

- 从 `xhyper.rs` 迁移领域值对象、纯函数校验、测试、示例和基准代码，保留 crate 版本、API 与序列化结构。
- 将 workspace 外部的 InstrumentKey 描述改为 crate 自包含语义。
