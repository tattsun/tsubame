// The windows the pages open: the dictionary tool (辞書ツール), the word
// form (単語の登録), and the lists of what was learned. The texts are the
// core's.

import SwiftUI

/// The word form: in a window of its own from 辞書と学習, or over the
/// dictionary tool to add or change a word. `done` closes it.
struct WordFormView: View {
    @Environment(Model.self) private var model
    let texts: FormTexts
    /// The row of the word being changed; nil to add one.
    let row: Int?
    let cancel: String
    let done: () -> Void
    @State private var fields: WordFields
    @State private var message: String?
    @State private var busy = false

    init(texts: FormTexts, cancel: String, row: Int? = nil, word: WordRow? = nil, done: @escaping () -> Void) {
        self.texts = texts
        self.cancel = cancel
        self.row = row
        self.done = done
        _fields = State(
            initialValue: WordFields(
                word: word?.word ?? "", reading: word?.reading ?? "",
                pos: word?.pos ?? texts.defaultPos, comment: word?.comment ?? ""))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Form {
                TextField(texts.word, text: $fields.word)
                    .accessibilityIdentifier("form:word")
                TextField(texts.reading, text: $fields.reading)
                    .accessibilityIdentifier("form:reading")
                // Tagged by ForEach with each name (no `.tag(_:)`, see
                // SettingsView).
                Picker(texts.pos, selection: $fields.pos) {
                    ForEach(choices, id: \.self) { name in
                        Text(name)
                    }
                }
                TextField(texts.comment, text: $fields.comment)
                Text(texts.readingHint)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                if let message {
                    Text(message)
                        .foregroundStyle(.red)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .formStyle(.grouped)
            // A grouped form draws an empty field as nothing at all; with a
            // border, the user sees where to type.
            .textFieldStyle(.roundedBorder)
            HStack {
                Spacer()
                Button(cancel, action: done)
                    .keyboardShortcut(.cancelAction)
                Button(row == nil ? texts.register : texts.change, action: save)
                    .keyboardShortcut(.defaultAction)
                    .disabled(busy)
            }
            .padding()
        }
        .frame(minWidth: 420)
    }

    /// The parts of speech, with the word's own if the list lacks it.
    private var choices: [String] {
        texts.posChoices.contains(fields.pos) ? texts.posChoices : [fields.pos] + texts.posChoices
    }

    private func save() {
        busy = true
        let fields = fields
        Task {
            let result = await model.saveWord(fields, row: row)
            busy = false
            if let result, !result.failed {
                done()
            } else {
                message = result?.message
            }
        }
    }
}

/// The word form in a window of its own (単語の登録 on 辞書と学習).
struct WordWindow: View {
    @Environment(Model.self) private var model
    @Environment(\.dismissWindow) private var dismissWindow

    var body: some View {
        Group {
            if let dictionary = model.dictionary {
                WordFormView(texts: dictionary.form, cancel: dictionary.cancel) {
                    dismissWindow(id: "word")
                }
                .navigationTitle(dictionary.form.addTitle)
            } else {
                ProgressView().padding()
            }
        }
        .onAppear { model.openDictionary() }
    }
}

/// A row being changed, for the sheet.
private struct Editing: Identifiable {
    let id: Int
    let word: WordRow
}

/// The dictionary tool: the user dictionary as a list that can be searched,
/// added to, changed and deleted from.
struct DictionaryWindow: View {
    @Environment(Model.self) private var model
    @Environment(\.openWindow) private var openWindow
    @State private var query = ""
    @State private var selection = Set<Int>()
    @State private var adding = false
    @State private var editing: Editing?
    @State private var asking = false

    var body: some View {
        Group {
            if let screen = model.dictionary {
                content(screen)
            } else {
                ProgressView().padding()
            }
        }
        .frame(minWidth: 620, minHeight: 360)
        .onAppear { model.openDictionary() }
    }

    private func content(_ screen: DictionaryScreen) -> some View {
        let rows = Placed.all(screen.rows)
        return VStack(alignment: .leading, spacing: 0) {
            Table(rows, selection: $selection) {
                TableColumn(column(screen.columns, 0)) { Text($0.row.reading) }
                TableColumn(column(screen.columns, 1)) { Text($0.row.word) }
                TableColumn(column(screen.columns, 2)) { Text($0.row.pos) }
                TableColumn(column(screen.columns, 3)) { Text($0.row.comment) }
            }
            .contextMenu(forSelectionType: Int.self) { chosen in
                if chosen.count == 1, let place = chosen.first, screen.rows.indices.contains(place) {
                    Button(screen.edit) { editing = Editing(id: place, word: screen.rows[place]) }
                }
                if !chosen.isEmpty {
                    Button(screen.delete) {
                        selection = chosen
                        asking = true
                    }
                }
            } primaryAction: { chosen in
                if chosen.count == 1, let place = chosen.first, screen.rows.indices.contains(place) {
                    editing = Editing(id: place, word: screen.rows[place])
                }
            }
            .overlay {
                if !screen.empty.isEmpty {
                    Text(screen.empty)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                        .padding()
                }
            }
            HStack(spacing: 12) {
                Text(screen.count).foregroundStyle(.secondary)
                if let message = screen.message {
                    Text(message)
                        .foregroundStyle(screen.failed ? .red : .secondary)
                        .lineLimit(2)
                }
                Spacer()
                Button(screen.importLabel) { openWindow(id: "import") }
                Button(screen.add) { adding = true }
                Button(screen.edit) {
                    if let place = selection.first, screen.rows.indices.contains(place) {
                        editing = Editing(id: place, word: screen.rows[place])
                    }
                }
                .disabled(selection.count != 1)
                Button(screen.delete) { asking = true }
                    .disabled(selection.isEmpty)
            }
            .padding()
        }
        .searchable(text: $query, prompt: screen.search)
        .onChange(of: query) { model.searchDictionary(query) }
        .onChange(of: screen.rows) { selection = [] }
        .navigationTitle(screen.title)
        .sheet(isPresented: $adding) {
            WordFormView(texts: screen.form, cancel: screen.cancel) { adding = false }
        }
        .sheet(item: $editing) { target in
            WordFormView(texts: screen.form, cancel: screen.cancel, row: target.id, word: target.word) {
                editing = nil
            }
        }
        .confirmationDialog(Core.question(0, selection.count), isPresented: $asking) {
            Button(screen.delete, role: .destructive) { model.deleteWords(Array(selection).sorted()) }
            Button(screen.cancel, role: .cancel) {}
        }
    }
}

/// The title of column `index`, or "" if there is none.
private func column(_ columns: [String], _ index: Int) -> String {
    columns.indices.contains(index) ? columns[index] : ""
}

/// A list of what was learned: read only while this window is open.
struct LearnedWindow: View {
    @Environment(Model.self) private var model
    @State private var search = ""
    @State private var selection = Set<Int>()
    @State private var asking = false

    var body: some View {
        Group {
            if let screen = model.learned {
                content(screen)
            } else {
                ProgressView().padding()
            }
        }
        .frame(minWidth: 520, minHeight: 360)
        .onDisappear { model.closeLearned() }
    }

    private func content(_ screen: LearnedScreen) -> some View {
        let rows = Placed.all(screen.rows)
        return VStack(alignment: .leading, spacing: 0) {
            table(screen, rows)
            .overlay {
                if !screen.empty.isEmpty {
                    Text(screen.empty).foregroundStyle(.secondary).padding()
                }
            }
            Text(screen.note)
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
                .padding([.horizontal, .top])
            HStack(spacing: 12) {
                Text(screen.count).foregroundStyle(.secondary)
                if let message = screen.message {
                    Text(message)
                        .foregroundStyle(screen.failed ? .red : .secondary)
                        .lineLimit(2)
                }
                Spacer()
                Button(screen.delete) {
                    if screen.asks {
                        asking = true
                    } else {
                        model.forget(Array(selection).sorted())
                    }
                }
                .disabled(selection.isEmpty)
            }
            .padding()
        }
        .searchable(text: $search, prompt: screen.search)
        .onChange(of: search) { model.searchLearned(search) }
        .onChange(of: screen.rows) { selection = [] }
        .navigationTitle(screen.title)
        .confirmationDialog(Core.question(1, selection.count), isPresented: $asking) {
            Button(screen.delete, role: .destructive) { model.forget(Array(selection).sorted()) }
            Button(screen.cancel, role: .cancel) {}
        }
    }

    /// What conversions taught has a third column, the mark.
    @ViewBuilder
    private func table(_ screen: LearnedScreen, _ rows: [Placed<LearnedRow>]) -> some View {
        let columns = screen.columns
        if columns.count > 2 {
            Table(rows, selection: $selection) {
                TableColumn(column(columns, 0)) { Text($0.row.reading) }
                TableColumn(column(columns, 1)) { Text($0.row.text) }
                TableColumn(column(columns, 2)) { Text($0.row.mark) }
            }
        } else {
            Table(rows, selection: $selection) {
                TableColumn(column(columns, 0)) { Text($0.row.reading) }
                TableColumn(column(columns, 1)) { Text($0.row.text) }
            }
        }
    }
}
