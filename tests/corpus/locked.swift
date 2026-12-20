// SPDX-License-Identifier: AGPL-3.0-only
// 为漏搜诊断创建一次性加密 PDF，口令只存在于生成进程中。
import Foundation
import PDFKit

let pdf = PDFDocument()
pdf.insert(PDFPage(), at: 0)
let output = URL(fileURLWithPath: CommandLine.arguments[1])
precondition(!FileManager.default.fileExists(atPath: output.path))
let options: [PDFDocumentWriteOption: Any] = [
    .userPasswordOption: UUID().uuidString,
    .ownerPasswordOption: UUID().uuidString
]
precondition(pdf.write(to: output, withOptions: options))
precondition(PDFDocument(url: output)?.isLocked == true)
