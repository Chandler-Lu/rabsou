// SPDX-License-Identifier: AGPL-3.0-only
//! 在编译时生成与 regex 同源的简单折叠表，首次检索不扫描 Unicode。
use regex_syntax::hir::{ClassUnicode, ClassUnicodeRange};
use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let mut table = Vec::new();
    for c in char::MIN..=char::MAX {
        let mut class = ClassUnicode::new([ClassUnicodeRange::new(c, c)]);
        class.case_fold_simple();
        let representative = class.ranges()[0].start();
        if representative != c {
            table.push((c, representative));
        }
    }
    let path = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("simple_fold.rs");
    fs::write(
        path,
        format!("// SPDX-License-Identifier: AGPL-3.0-only\n&{table:?}\n"),
    )
    .unwrap();
}
