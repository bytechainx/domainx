# 贡献指南

1. 从 GitHub `main` 创建候选分支。GitLab 验证通过后，通过 GitHub PR 合入 `main`。
2. 修改值对象或校验语义前，先更新 [`docs/标准.md`](docs/标准.md)。
3. 运行 `cargo fmt --check`、`cargo clippy --all-targets -- -D warnings` 和 `cargo test`。
4. 保持领域校验为纯函数；不增加交易执行、I/O 或持久化能力。
