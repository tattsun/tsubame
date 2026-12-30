// The window: the pages in a sidebar, as in System Settings, and the page
// chosen as a grouped form. Each item is drawn by its kind; the texts are
// the core's, shown as they are (Text of a String: no Markdown, no links).
// Switches and menus carry the item's id as their accessibility identifier,
// by which CI finds them (ax.swift).

import SwiftUI

/// The symbol beside each page's name in the sidebar.
private func symbol(_ key: String) -> String {
    switch key {
    case "general": return "gearshape"
    case "keys": return "keyboard"
    case "input": return "character.cursor.ibeam"
    case "suggest": return "list.bullet.rectangle"
    case "dictionary": return "book.closed"
    case "learned": return "clock.arrow.circlepath"
    case "safety": return "lock.shield"
    case "neural": return "cpu"
    case "updates": return "arrow.down.circle"
    default: return "circle"
    }
}

struct SettingsView: View {
    @Environment(Model.self) private var model

    var body: some View {
        @Bindable var model = model
        NavigationSplitView {
            // No `.tag(_:)`: ForEach tags each row with its id, which is
            // the selection's type. With the macOS 26 SDK, the type `tag`
            // returns depends on the version of macOS, so the compiler adds
            // a check of the version. The linker takes that check from the
            // Rust standard library, where it calls dlopen, which the
            // import check refuses (docs/macos-frontend.md, "The settings
            // app").
            List(selection: $model.page) {
                ForEach(Array(model.screen.pages.enumerated()), id: \.offset) { _, page in
                    Label(page.title, systemImage: symbol(page.key))
                }
            }
            .navigationSplitViewColumnWidth(min: 180, ideal: 200, max: 260)
        } detail: {
            if let page = model.shown {
                PageView(page: page)
            }
        }
    }
}

struct PageView: View {
    @Environment(Model.self) private var model
    let page: Page

    var body: some View {
        Form {
            StateSection()
            ForEach(page.groups) { group in
                Section(group.title) {
                    ForEach(group.items) { item in
                        ItemRow(item: item)
                    }
                }
            }
        }
        .formStyle(.grouped)
        .navigationTitle(page.title)
    }
}

/// While the host is being reached, why nothing is known, or what the last
/// change came to.
struct StateSection: View {
    @Environment(Model.self) private var model

    var body: some View {
        let screen = model.screen
        if screen.connecting {
            Section {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text(screen.connectingText)
                }
            }
        } else if let error = screen.error {
            Section {
                Label {
                    Text(error)
                } icon: {
                    Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange)
                }
                Button(screen.retry) { model.refresh() }
            }
        }
        if let message = screen.message {
            Section {
                Label {
                    Text(message)
                } icon: {
                    Image(systemName: "exclamationmark.circle.fill").foregroundStyle(.orange)
                }
            }
        }
    }
}

struct ItemRow: View {
    @Environment(Model.self) private var model
    @Environment(\.openWindow) private var openWindow
    let item: PageItem

    /// The window a button opens, and the list it shows if it is one.
    private var window: (id: String, list: Int?)? {
        switch item.id {
        case "action:add-word": return ("word", nil)
        case "action:dictionary": return ("dictionary", nil)
        case "action:import": return ("import", nil)
        case "action:show-spellings": return ("learned", 0)
        case "action:show-words": return ("learned", 1)
        case "action:show-history": return ("learned", 2)
        case "action:show-hidden": return ("learned", 3)
        default: return nil
        }
    }

    private func open() {
        guard let window else { return }
        if let list = window.list {
            model.openLearned(list)
        }
        openWindow(id: window.id)
    }

    /// What the user switched on or off. SwiftUI calls a binding's setter
    /// on the main thread; the closure may not say so in its type (SDKs
    /// differ), hence the assumption.
    private func switched() -> Binding<Bool> {
        let model = model
        let item = item
        return Binding(
            get: { item.on ?? false },
            set: { on in MainActor.assumeIsolated { model.toggle(item.id, on) } })
    }

    /// What the user chose, as the choice's place in the list; -1 for none.
    private func chosen() -> Binding<Int> {
        let model = model
        let item = item
        return Binding(
            get: { item.selected ?? -1 },
            set: { index in MainActor.assumeIsolated { model.choose(item.id, index) } })
    }

    var body: some View {
        switch item.kind {
        case "toggle":
            Toggle(isOn: switched()) {
                Text(item.label)
                if let help = item.help {
                    Text(help)
                }
            }
            .toggleStyle(.switch)
            .disabled(!item.enabled)
            .accessibilityIdentifier(item.id)
        case "choice":
            // Tagged by ForEach with each choice's place (no `.tag(_:)`,
            // see SettingsView).
            Picker(selection: chosen()) {
                ForEach(Array(item.choices.enumerated()), id: \.offset) { _, name in
                    Text(name)
                }
            } label: {
                Text(item.label)
                if let help = item.help {
                    Text(help)
                }
            }
            .disabled(!item.enabled)
            .accessibilityIdentifier(item.id)
        case "button":
            HStack {
                Button(item.label, action: open)
                    .disabled(!item.enabled || window == nil)
                    .accessibilityIdentifier(item.id)
                Spacer()
            }
        case "card":
            VStack(alignment: .leading, spacing: 4) {
                if !item.label.isEmpty {
                    Text(item.label).font(.headline)
                }
                Text(item.text)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
        default:
            // A count, or a state: nothing while it is not known.
            if !item.text.isEmpty || item.help != nil {
                VStack(alignment: .leading, spacing: 4) {
                    if !item.text.isEmpty {
                        Text(item.text)
                            .textSelection(.enabled)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    if let help = item.help {
                        Text(help)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
        }
    }
}
