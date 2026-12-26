# 旧版资料库升级验证

用同一批公开语料建库，在仓库以外保存四份压缩库和基线。只使用专门准备的空目录，目录和命令行路径由环境变量传入。公开语料的准备方法见 [规模基准](../scale/README.md)。

```sh
export BINARIES="$(mktemp -d)"
export FIXTURES="$(mktemp -d)"
for version in v0.4 v0.5 v0.6 v0.7
do
  mkdir -p "$BINARIES/$version"
  git archive "$version" Cargo.toml Cargo.lock crates app/src-tauri assets | tar -x -C "$BINARIES/$version"
  cargo build --locked -p rabsou-cli --target-dir "$BINARIES/build" --manifest-path "$BINARIES/$version/Cargo.toml"
  cp "$BINARIES/build/debug/rabsou-cli" "$BINARIES/$version/rabsou-cli"
done
python3 tests/upgrade/verify.py "$FIXTURES" --prepare "$CORPUS" --binaries "$BINARIES"
cargo build --locked -p rabsou-cli --bin rabsou-cli --example check_upgrade
python3 tests/upgrade/verify.py "$FIXTURES" --current target/debug/rabsou-cli --recover target/debug/examples/check_upgrade
```

每份库有 96 个文档。脚本按文件编号、命中次数、文件名是否命中对照 30 条查询，核对正文序号、文件关联和解析状态。升级前用旧命令行建立基线，新命令行先直接读旧索引，然后通过索引进程恢复两次，最后主动扫描，核实解析数量为零。多词搜索的权重规则已更新，首屏顺序另行用新公式对照。

再次验证时复用原位置的公开样本目录。压缩库只在本机测试目录使用，测试结束后可按需保留。Windows 环境下命令行文件名加上 .exe。
