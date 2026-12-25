// The import window (辞書の取り込み): how to export from another input
// method, the file the user chose in the open panel, what it holds, then
// adding it in steps with progress and a stop button. The texts are the
// core's (src/importing.rs).

import SwiftUI
import UniformTypeIdentifiers

struct ImportScreen: Decodable, Sendable {
    let title: String
    let intro: String
    let how: [String]
    let choose: String
    let contents: String
    let progressLabel: String
    let file: String?
    /// What the file holds, or why it could not be read (`unreadable`).
    let summary: [String]
    let unreadable: Bool
    /// The progress, then what the import came to (`failed` if it ended
    /// early).
    let status: [String]
    let failed: Bool
    let total: Int
    let done: Int
    let running: Bool
    let canStart: Bool
    let start: String
    let stop: String
    let close: String
}

extension Core {
    static func importView() -> ImportScreen? { take(tsubame_settings_import()) }

    /// Reads the file at `path`; the caller holds the open panel's grant.
    static func importOpen(path: String, name: String) -> ImportScreen? {
        take(tsubame_settings_import_open(path, name))
    }

    static func importStart() -> ImportScreen? { take(tsubame_settings_import_start()) }
    static func importStep() -> ImportScreen? { take(tsubame_settings_import_step()) }
    static func importStop() -> ImportScreen? { take(tsubame_settings_import_stop()) }
    static func closeImport() { tsubame_settings_close_import() }
}

/// What the open panel offers: the text files other input methods write,
/// and the property list macOS writes.
private let importTypes: [UTType] = [.plainText, .propertyList]

struct ImportWindow: View {
    @Environment(Model.self) private var model
    @Environment(\.dismissWindow) private var dismissWindow
    @State private var choosing = false

    var body: some View {
        Group {
            if let screen = model.importing {
                content(screen)
            } else {
                ProgressView().padding()
            }
        }
        .frame(minWidth: 560, minHeight: 460)
        .onAppear { model.openImport() }
        .onDisappear { model.closeImport() }
    }

    private func content(_ screen: ImportScreen) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(screen.intro)
                .fixedSize(horizontal: false, vertical: true)
            ForEach(Array(screen.how.enumerated()), id: \.offset) { _, line in
                Text(line)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack {
                Button(screen.choose) { choosing = true }
                    .disabled(screen.running)
                if let file = screen.file {
                    Text(file)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
            }
            GroupBox(screen.contents) {
                ScrollView {
                    lines(screen.summary, failed: screen.unreadable)
                        .padding(4)
                }
                .frame(minHeight: 96)
            }
            ProgressView(
                value: Double(screen.done), total: Double(max(screen.total, 1))
            ) {
                Text(screen.progressLabel)
            }
            lines(screen.status, failed: screen.failed)
            Spacer(minLength: 0)
            HStack {
                Spacer()
                Button(screen.close) { dismissWindow(id: "import") }
                    .keyboardShortcut(.cancelAction)
                if screen.running {
                    Button(screen.stop) { model.stopImport() }
                } else {
                    Button(screen.start) { model.startImport() }
                        .keyboardShortcut(.defaultAction)
                        .disabled(!screen.canStart)
                }
            }
        }
        .padding(20)
        .navigationTitle(screen.title)
        .fileImporter(isPresented: $choosing, allowedContentTypes: importTypes) { result in
            if case .success(let url) = result {
                model.openImportFile(url)
            }
        }
    }

    private func lines(_ lines: [String], failed: Bool) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                Text(line)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .foregroundStyle(failed ? Color.red : Color.primary)
        .textSelection(.enabled)
    }
}
