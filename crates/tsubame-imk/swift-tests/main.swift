// Tests of the parts of the Swift layer that need no window and no core:
//
// * ClientValues.swift: what the input method makes of the values a client
//   application gives it;
// * KeysOnTheirWay.swift and KeyTime.swift: whether a key is still to come;
// * KeysGivenBack.swift: which keys that go back to the application get a
//   line in the log;
// * ClientInUse.swift: whose composition it is when an application says
//   late that it was left, and when macOS connected it anew;
// * SettingsApp.swift: how it finds the settings app in its bundle;
// * Reply.swift: how it reads the core's replies (the labels of the
//   candidate list's block of character forms, the input menu's items in
//   menu.json).
//
// CI builds them with those files alone and runs them on macOS:
//
//     swiftc -swift-version 5 crates/tsubame-imk/swift/ClientValues.swift \
//       crates/tsubame-imk/swift/KeysOnTheirWay.swift crates/tsubame-imk/swift/KeyTime.swift \
//       crates/tsubame-imk/swift/KeysGivenBack.swift crates/tsubame-imk/swift/ClientInUse.swift \
//       crates/tsubame-imk/swift/Log.swift crates/tsubame-imk/swift/SettingsApp.swift \
//       crates/tsubame-imk/swift/Reply.swift \
//       crates/tsubame-imk/swift-tests/main.swift -o client-values-tests
//     ./client-values-tests
//
// Prints each check that fails, and exits with status 1 if any did.

import CoreGraphics
import Foundation

var failures = 0
var checks = 0

func check(_ ok: Bool, _ what: String) {
    checks += 1
    if !ok {
        failures += 1
        print("FAILED: \(what)")
    }
}

func finite(_ rect: NSRect) -> Bool {
    [rect.origin.x, rect.origin.y, rect.size.width, rect.size.height].allSatisfy { $0.isFinite }
}

// MARK: The text read for a reconversion

typealias Around = ClientValues.Around

check(
    ClientValues.around(NSRange(location: 10, length: 0), length: 100)
        == Around(start: 0, end: 74, selectionStart: 10, selectionEnd: 10),
    "a cursor near the start: the text from the start")
check(
    ClientValues.around(NSRange(location: 90, length: 10), length: 100)
        == Around(start: 26, end: 100, selectionStart: 64, selectionEnd: 74),
    "a selection at the end: the text up to the end")
check(
    ClientValues.around(NSRange(location: 200, length: 5), length: 1000)
        == Around(start: 136, end: 269, selectionStart: 64, selectionEnd: 69),
    "a selection in the middle: 64 units on either side")
let hostileSelections: [(NSRange, Int, String)] = [
    (NSRange(location: 1 << 62, length: 1 << 62), 100, "a selection whose end overflows"),
    (NSRange(location: Int.max - 10, length: 20), Int.max, "a selection past Int.max, in a text as long"),
    (NSRange(location: -5, length: 0), 100, "a negative location (an NSUInteger above Int.max)"),
    (NSRange(location: 2, length: -10), 100, "a negative length"),
    (NSRange(location: NSNotFound, length: 0), 100, "no selection"),
    (NSRange(location: 101, length: 0), 100, "a cursor past the end"),
    (NSRange(location: 90, length: 20), 100, "a selection past the end"),
    (NSRange(location: 0, length: 0), -1, "a negative length of the text"),
    (NSRange(location: 0, length: 0), Int(Int32.max) + 1, "a text longer than 32-bit offsets reach"),
    (NSRange(location: 0, length: 0), 0, "an empty text"),
]
for (selection, length, what) in hostileSelections {
    check(ClientValues.around(selection, length: length) == nil, "refused: \(what)")
}
let longest = ClientValues.longest
if let around = ClientValues.around(NSRange(location: longest, length: 0), length: longest) {
    check(
        around.end == longest && around.selectionStart == 64 && UInt32(exactly: around.end) != nil,
        "a cursor at the end of the longest text: offsets that fit 32 bits")
} else {
    check(false, "a cursor at the end of the longest text is taken")
}

// MARK: The text just before the cursor

check(
    ClientValues.before(NSRange(location: 5, length: 0), count: 3) == NSRange(location: 2, length: 3),
    "three units before a cursor at 5")
check(ClientValues.before(NSRange(location: 2, length: 0), count: 3) == nil, "fewer units before the cursor")
check(ClientValues.before(NSRange(location: 5, length: 1), count: 3) == nil, "a selection, not a cursor")
check(ClientValues.before(NSRange(location: -5, length: 0), count: 3) == nil, "a negative location")
check(ClientValues.before(NSRange(location: Int.max, length: 0), count: 3) == nil, "a location past 32 bits")

// MARK: Where the line is, and the window under it

let screens = [
    ClientValues.Screen(
        frame: NSRect(x: 0, y: 0, width: 1440, height: 900),
        visible: NSRect(x: 0, y: 70, width: 1440, height: 805)),
    ClientValues.Screen(
        frame: NSRect(x: 1440, y: 0, width: 1920, height: 1080),
        visible: NSRect(x: 1440, y: 0, width: 1920, height: 1055)),
]
let frames = screens.map { $0.frame }
let mouse = NSPoint(x: 700, y: 400)
let size = NSSize(width: 220, height: 180)

let ordinary = NSRect(x: 300, y: 500, width: 2, height: 22)
check(ClientValues.usable(ordinary, screens: frames), "an ordinary line is used")
check(
    ClientValues.usable(NSRect(x: 300, y: 500, width: 0, height: 0), screens: frames),
    "a point that is not the origin is used")
check(
    ClientValues.usable(NSRect(x: 300, y: 500, width: 5000, height: 22), screens: frames),
    "a wide line (a text view wider than the screen) is used")

let hostileLines: [(NSRect, String)] = [
    (.zero, "nothing said"),
    (NSRect(x: CGFloat.nan, y: 500, width: 2, height: 22), "a NaN"),
    (NSRect(x: 300, y: CGFloat.infinity, width: 2, height: 22), "an infinite y"),
    (NSRect(x: 300, y: 500, width: CGFloat.infinity, height: 22), "an infinite width"),
    (NSRect(x: 300, y: 500, width: 2, height: -22), "a negative height"),
    (NSRect(x: 300, y: 500, width: -2, height: 22), "a negative width"),
    (NSRect(x: 300, y: 500, width: 2, height: 1e300), "a line taller than any screen"),
    (NSRect(x: 1e300, y: 1e300, width: 2, height: 22), "a line far from every screen"),
    (NSRect(x: -1e7, y: 500, width: 2, height: 22), "a line far to the left"),
    (NSRect(x: 300, y: 500, width: CGFloat.greatestFiniteMagnitude, height: 22), "the largest width"),
]
for (line, what) in hostileLines {
    check(!ClientValues.usable(line, screens: frames), "not used: \(what)")
    let used = ClientValues.line(line, mouse: mouse, screens: frames)
    check(used == NSRect(x: mouse.x, y: mouse.y, width: 0, height: 0), "under the mouse instead: \(what)")
    let frame = ClientValues.place(size, under: used, screens: screens)
    check(
        finite(frame) && screens[0].visible.contains(frame),
        "the window is on the screen under the mouse: \(what) (\(frame))")
}

let under = ClientValues.place(size, under: ordinary, screens: screens)
check(
    under == NSRect(x: 300, y: 500 - 4 - 180, width: 220, height: 180),
    "the window under an ordinary line (\(under))")
let low = ClientValues.place(size, under: NSRect(x: 300, y: 100, width: 2, height: 22), screens: screens)
check(low.minY == 100 + 22 + 4, "above a line near the bottom (\(low))")
let right = ClientValues.place(size, under: NSRect(x: 1430, y: 500, width: 2, height: 22), screens: screens)
check(right.maxX <= screens[0].visible.maxX, "inside the screen at its right edge (\(right))")
let second = ClientValues.place(size, under: NSRect(x: 2000, y: 600, width: 2, height: 22), screens: screens)
check(screens[1].visible.contains(second), "on the second screen for a line there (\(second))")
let between = ClientValues.place(size, under: NSRect(x: -5000, y: 600, width: 2, height: 22), screens: screens)
check(finite(between) && screens[0].visible.contains(between), "a line off every screen: on the first (\(between))")
let none = ClientValues.place(size, under: ordinary, screens: [])
check(finite(none), "no screen at all: a frame all the same (\(none))")

// MARK: The settings app in the bundle

// A bundle in a folder of its own: the settings app where Info.plist says,
// and a link to it beside it.
let files = FileManager.default
let folder = files.temporaryDirectory.appendingPathComponent("tsubame-tests-\(UUID().uuidString)")
let bundle = folder.appendingPathComponent("tsubame.app")
let helpers = bundle.appendingPathComponent("Contents/Helpers")
let settingsID = "io.github.tattsun.tsubame.settings"
func app(_ url: URL, identifier: String) {
    try? files.createDirectory(at: url.appendingPathComponent("Contents"), withIntermediateDirectories: true)
    let plist: [String: Any] = ["CFBundleIdentifier": identifier, "CFBundlePackageType": "APPL"]
    (plist as NSDictionary).write(to: url.appendingPathComponent("Contents/Info.plist"), atomically: true)
}
app(helpers.appendingPathComponent("tsubame Settings.app"), identifier: settingsID)
app(helpers.appendingPathComponent("Other.app"), identifier: "com.example.other")
app(folder.appendingPathComponent("Outside.app"), identifier: settingsID)
try? files.createSymbolicLink(
    at: helpers.appendingPathComponent("Link.app"),
    withDestinationURL: folder.appendingPathComponent("Outside.app"))
// A second bundle whose Contents/Helpers is a link to the first one's.
let linked = folder.appendingPathComponent("linked.app")
try? files.createDirectory(at: linked.appendingPathComponent("Contents"), withIntermediateDirectories: true)
try? files.createSymbolicLink(at: linked.appendingPathComponent("Contents/Helpers"), withDestinationURL: helpers)

func settings(_ relative: String?, _ identifier: String? = settingsID, in root: URL = bundle) -> (URL?, String) {
    var info: [String: Any] = [:]
    if let relative { info["TsubameSettingsApp"] = relative }
    if let identifier { info["TsubameSettingsID"] = identifier }
    return SettingsApp.location(info: info, bundle: root)
}
let found = settings("Contents/Helpers/tsubame Settings.app").0
check(
    found?.path == bundle.resolvingSymlinksInPath().appendingPathComponent("Contents/Helpers/tsubame Settings.app").path,
    "the settings app in Contents/Helpers is found (\(found?.path ?? "nil"))")
for relative in [
    nil, "", "Contents/Helpers/", "Contents/Helpers/tsubame Settings", "Contents/Helpers/.app",
    "Contents/Helpers/../../Outside.app", "Contents/Helpers/x/../tsubame Settings.app",
    "Contents/MacOS/tsubame Settings.app", "/Applications/Safari.app", "../Outside.app",
    "Contents/Helpers/Missing.app", "Contents/Helpers/Other.app", "Contents/Helpers/Link.app",
] {
    let (url, why) = settings(relative)
    check(url == nil && !why.isEmpty, "no settings app for TsubameSettingsApp \(relative ?? "missing") (\(url?.path ?? why))")
}
check(settings("Contents/Helpers/tsubame Settings.app", nil).0 == nil, "no settings app without TsubameSettingsID")
check(settings("Contents/Helpers/tsubame Settings.app", "com.example.other").0 == nil, "no app of another identifier")
check(settings("Contents/Helpers/tsubame Settings.app", in: linked).0 == nil, "no settings app through a linked Contents/Helpers")
try? files.removeItem(at: folder)

// MARK: The core's reply: the labels of the block of character forms

func reply(_ candidates: String) -> Reply? {
    let json = """
        {"eaten":true,"commit":null,"changed":true,"marked":null,"candidates":\(candidates),
         "suggestions":null,"mode":"com.apple.inputmethod.Japanese","poll":null,"retract":null,
         "reconvert":null,"replace":null}
        """
    return try? JSONDecoder().decode(Reply.self, from: Data(json.utf8))
}
let block = reply("""
    {"items":["井","ねこ","ネコ","ｎｅｋｏ","neko","Neko","neko"],"selected":6,"position":70,"total":70,
     "more":true,"labels":[null,"すべてひらがな","すべてカタカナ","全角英字","半角英字","先頭だけ大文字","すべて小文字"]}
    """)?.candidates
check(block != nil, "a page with the block decodes")
if let block = block {
    check(block.label(at: 0) == nil, "a candidate above the block has no label")
    check(block.label(at: 1) == "すべてひらがな", "the block's first label")
    check(block.label(at: 6) == "すべて小文字", "the block's last label")
    check(block.label(at: 7) == nil && block.label(at: -1) == nil, "no label past the items")
    check(block.rowLabels.count == block.items.count, "a label or none for every row")
    check(block.spoken == "neko、すべて小文字、7番目", "VoiceOver hears the form (\(block.spoken ?? "nil"))")
    check(
        Reply.listed(block.items, labels: block.rowLabels).hasPrefix("1 井、2 ねこ すべてひらがな、3 ネコ すべてカタカナ"),
        "the list read whole has the labels")
}
// A core without labels (or fewer of them than items): rows without them.
let plain = reply("""
    {"items":["猫","ネコ"],"selected":1,"position":2,"total":2,"more":false}
    """)?.candidates
check(plain != nil, "a page without labels decodes")
check(plain?.labels == nil && plain?.label(at: 0) == nil, "and has no labels")
check(plain?.rowLabels.count == 2, "a row for every item still")
check(plain?.spoken == "ネコ、2番目", "VoiceOver hears no form (\(plain?.spoken ?? "nil"))")
let short = reply("""
    {"items":["猫","ネコ"],"selected":0,"position":1,"total":2,"more":false,"labels":["すべてひらがな"]}
    """)?.candidates
check(short?.label(at: 1) == nil && short?.rowLabels.count == 2, "fewer labels than items: the rest have none")
let selectedPast = reply("""
    {"items":["猫"],"selected":3,"position":4,"total":1,"more":false,"labels":[null]}
    """)?.candidates
check(selectedPast != nil && selectedPast?.spoken == nil, "a selection past the items is not spoken")

// MARK: Whether a key is on its way

/// The keys as pressed, given to the rule as they come and as a question
/// comes due. Times in seconds of uptime, from 1000 on.
func at(_ ms: Double) -> TimeInterval { 1000 + ms / 1000 }
/// After one key, pressed at 0 and there 1 ms later, which the system says
/// went down `late` ms after its event.
func afterOneKey(late: Double = 0) -> KeysOnTheirWay {
    var keys = KeysOnTheirWay()
    keys.keyCame(pressed: at(0), system: at(late), now: at(max(1, late)))
    return keys
}

var keys = afterOneKey()
check(!keys.hold(system: at(0), now: at(57)) && keys.held == nil, "no key since the last that came: not held back")
keys = afterOneKey()
check(keys.hold(system: at(55), now: at(57)) && keys.held == at(57), "a key pressed 2 ms ago: held back")
keys.keyCame(pressed: at(55), system: at(55), now: at(58))
check(keys.held != nil, "and still, for the question to come soon after that key")
check(!keys.hold(system: at(55), now: at(80)) && keys.held == nil && keys.trusted, "20 ms after that key: asked")

// A keyboard's key and one a program makes can have their time in the
// system a little after the event's own, or before it.
for late in [-3.0, 0, 0.5, 4, 12, 19] {
    keys = afterOneKey(late: late)
    check(!keys.hold(system: at(late), now: at(57)), "the same key by two clocks \(late) ms apart: not held back")
    check(keys.hold(system: at(55 + late), now: at(76)), "and the next one still seen")
}
// The next key was pressed before this one came.
keys = KeysOnTheirWay()
keys.keyCame(pressed: at(0), system: at(61), now: at(63))
check(keys.hold(system: at(61), now: at(120)), "two keys on their way: held back for the second")

// The system's time is of no use: nothing is held back.
for (system, what) in [
    (nil, "it cannot be read"), (at(-5000), "it has not seen this key"), (at(500), "it is in the future"),
] as [(TimeInterval?, String)] {
    keys = KeysOnTheirWay()
    keys.keyCame(pressed: at(0), system: system, now: at(1))
    check(!keys.hold(system: system, now: at(57)) && keys.trusted, "\(what): not held back")
}
check(KeyTime.time(ago: .nan, now: 1000) == nil, "no time: not a number")
check(KeyTime.time(ago: .infinity, now: 1000) == nil, "no time: endless")
check(KeyTime.time(ago: -1, now: 1000) == nil, "no time: in the future")
check(KeyTime.time(ago: 1e9, now: 1000) == nil, "no time: before the start")
check(KeyTime.time(ago: 2, now: 1000) == 998, "two seconds ago")

/// How long a question that is due at 57 ms is held back, asked every
/// 50 ms, with the system's time as `system` says; the rule afterwards.
func heldBack(_ keys: KeysOnTheirWay, system: (Double) -> TimeInterval?) -> (ms: Double, keys: KeysOnTheirWay) {
    var keys = keys
    var ms = 57.0
    while keys.hold(system: system(ms), now: at(ms)) {
        ms += 50
        if ms > 10_000 { break }
    }
    return (ms - 57, keys)
}
// A key that goes elsewhere (a shortcut of the application).
var once = heldBack(afterOneKey()) { _ in at(55) }
check(once.ms > 0 && once.ms <= 300, "a key that does not come is waited for \(once.ms) ms")
check(!once.keys.trusted, "and the system's time is not used after it")
// A clock that always says "just now".
once = heldBack(afterOneKey()) { at($0) }
check(once.ms > 0 && once.ms <= 300, "a clock that is always at now: \(once.ms) ms")
keys = once.keys
keys.keyCame(pressed: at(900), system: at(901), now: at(901))
check(!keys.hold(system: at(955), now: at(957)), "and nothing is held back after that")
keys.activated()
check(keys.trusted && keys.hold(system: at(955), now: at(957)), "until the next activation")
keys = afterOneKey()
check(!keys.hold(system: at(55), now: at(400)) && keys.trusted, "a key pressed long ago that did not come: not waited for")
// An event whose own time is wrong: made long before it was sent, or with none.
for pressed in [0, at(-400), at(3000)] {
    keys = KeysOnTheirWay()
    keys.keyCame(pressed: pressed, system: at(0), now: at(1))
    check(!keys.hold(system: at(0), now: at(57)), "an event with the time \(pressed): not held back for itself")
    check(keys.hold(system: at(60), now: at(62)), "and the next key still seen")
}
keys = KeysOnTheirWay()
keys.keyCame(pressed: at(-100), system: at(0), now: at(1))
check(heldBack(keys) { _ in at(0) }.ms <= 300, "an event with a time too early to tell: no longer than the limit")
// Keys that keep coming, each just as the question is due again.
keys = afterOneKey()
var due = 57.0, turns = 0
while keys.hold(system: at(due - 1), now: at(due)), turns < 1000 {
    keys.keyCame(pressed: at(due - 1), system: at(due - 1), now: at(due + 1))
    due += 21
    turns += 1
}
check(due - 57 <= 300 && keys.trusted, "keys without end: asked after \(due - 57) ms, and the system's time is still used")
keys = afterOneKey()
_ = keys.hold(system: at(55), now: at(57))
keys.forget()
check(keys.held == nil && keys.trusted, "nothing to ask about any more")
// What this system says now: a time that has been, or none.
let uptime = ProcessInfo.processInfo.systemUptime
check(KeyTime.last(now: uptime).map { $0 <= uptime && $0 >= 0 } ?? true, "the system's own answer")

// MARK: Keys that go back to the application

var givenBack = KeysGivenBack()
for reason in KeysGivenBack.Reason.allCases {
    check(givenBack.line(reason) == nil, "nothing is composed: no line (\(reason))")
}
givenBack.shown(composition: true)
let given = KeysGivenBack.Reason.allCases.map { givenBack.line($0) }
check(given.allSatisfy { $0 != nil } && Set(given).count == given.count, "each reason in the middle of a composition: a line of its own")
check(KeysGivenBack.Reason.allCases.allSatisfy { givenBack.line($0) == nil }, "the same again: no second line")
givenBack.shown(composition: true)
check(givenBack.line(.notTaken) == nil, "nor once the same composition has changed")
givenBack.shown(composition: false)
check(givenBack.line(.noClient) == nil, "the composition is over: no line")
givenBack.shown(composition: true)
check(
    givenBack.line(.noClient) == "a key went back to the application in the middle of a composition: it came without its client",
    "the next composition: a line again, with the reason alone")

// MARK: Whose composition it is

final class Window {}
do {
    let first = Window(), second = Window(), third = Window()
    var clients = ClientInUse<Window>()
    check(clients.current == nil && !clients.isCurrent(first), "none is typed into at the start")
    clients.use(first)
    check(clients.isCurrent(first) && !clients.isCurrent(second), "the one typed into, and no other")
    // Left in time: nothing waits.
    clients.leave()
    check(clients.current == nil && clients.due(first) == nil, "left in time, it is owed nothing")

    // The second is typed into before the first has said that it was left.
    clients.use(first)
    clients.keep("ねこ")
    clients.use(second)
    check(clients.isCurrent(second) && !clients.isCurrent(first), "the first says late that it was left: it is not the one typed into")
    check(clients.due(second) == nil, "the second does not get what was composed in the first")
    check(clients.due(first) == "ねこ", "the first gets what was composed in it")
    check(clients.due(first) == nil, "and gets it once")
    check(clients.isCurrent(second), "the second is still typed into")

    // Two left without a word, one of them twice.
    clients.keep("い")
    clients.use(first)
    clients.keep("ぬ")
    clients.use(second)
    clients.keep("か")
    clients.use(third)
    check(clients.due(first) == "ぬ" && clients.due(second) == "いか", "each gets its own, in the order it was typed")

    // Applications that ended are never asked for theirs.
    for _ in 0...ClientInUse<Window>.most {
        let ended = Window()
        clients.use(ended)
        clients.keep("ね")
    }
    clients.use(first)
    clients.keep("ぬ")
    clients.use(second)
    check(clients.due(first) == "ぬ", "texts nobody asks for do not push out the last one")

    var none = ClientInUse<Window>()
    none.keep("ね")
    check(none.due(first) == nil, "with none typed into, nothing waits")
}

// A key from a client that was not activated: whether what is composed goes
// on in it.
do {
    typealias Clients = ClientInUse<Window>
    let app = "org.example.editor"
    check(Clients.goesOn(in: app, before: app, secure: false), "the same application, connected anew: it goes on")
    check(!Clients.goesOn(in: "org.example.other", before: app, secure: false), "another application: it does not")
    check(!Clients.goesOn(in: nil, before: app, secure: false), "the new client gives no identifier: it does not")
    check(!Clients.goesOn(in: app, before: nil, secure: false), "the one before gave none: it does not")
    check(!Clients.goesOn(in: nil, before: nil, secure: false), "neither gives one: it does not")
    check(!Clients.goesOn(in: "", before: "", secure: false), "both give an empty one: it does not")
    check(!Clients.goesOn(in: app, before: app, secure: true), "secure input is on: it does not")

    // What Session.swift does at a key and as a client is left, with text
    // in the place of the core's composition.
    var clients = Clients()
    var composed = ""
    var text: [ObjectIdentifier: String] = [:]
    func insert(_ more: String?, _ client: Window) {
        text[ObjectIdentifier(client), default: ""] += more ?? ""
    }
    func key(_ typed: String, _ client: Window, goesOn: Bool = false) {
        if clients.current != nil && !clients.isCurrent(client) && !goesOn {
            clients.keep(composed)
            composed = ""
        }
        insert(clients.due(client), client)
        clients.use(client)
        composed += typed
    }
    func left(_ client: Window) {
        guard clients.isCurrent(client) else { return insert(clients.due(client), client) }
        insert(composed, client)
        composed = ""
        clients.leave()
    }
    func holds(_ client: Window) -> String { text[ObjectIdentifier(client)] ?? "" }

    let closed = Window(), anew = Window()
    key("に", closed)
    key("お", anew, goesOn: true)
    check(composed == "にお", "what was typed before the connection was closed goes on")
    left(closed)
    check(composed == "にお" && holds(closed) == "" && holds(anew) == "", "the closed one says late that it was left: nothing is committed")
    key("んご", anew)
    left(anew)
    left(closed)
    check(holds(anew) == "におんご" && holds(closed) == "", "it is committed once, where it went on")

    let first = Window(), second = Window()
    key("に", first)
    key("お", second)
    check(composed == "お", "another application's key begins anew")
    left(first)
    check(composed == "お" && holds(first) == "に", "and the first gets its own once it says that it was left")
}

// MARK: The input menu: what the core makes of it, and what a reply after an item says

// The core's own menu (src/menu.rs holds the file to what it makes):
// private mode on, in an application with direct input.
let menuFile = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("menu.json")
let menuItems = (try? Data(contentsOf: menuFile)).flatMap { try? JSONDecoder().decode(MenuItems.self, from: $0) }
check(menuItems != nil, "the core's menu decodes (\(menuFile.path))")
if let menuItems = menuItems {
    let ids = menuItems.entries.map { $0.id }
    check(ids == ["private", "presenting", "direct", "-", "clear-history", "clear-learning", "-", "settings"],
          "the items in their order (\(ids))")
    check(menuItems.entries.filter { $0.isSeparator }.allSatisfy { $0.title == nil }, "a separator has no title")
    check(menuItems.entries.first?.checked == true && menuItems.entries.first?.title == "プライベート モード",
          "private mode is on")
    let asking = menuItems.entries.filter { $0.question != nil }.map { $0.id }
    check(asking == ["clear-history", "clear-learning"], "only clearing asks first (\(asking))")
    check(menuItems.buttons.yes == "消去" && menuItems.buttons.no == "キャンセル" && menuItems.buttons.ok == "OK",
          "the buttons")
}
let said = try? JSONDecoder().decode(Reply.self, from: Data("""
    {"eaten":false,"commit":null,"changed":false,"marked":null,"candidates":null,"suggestions":null,
     "mode":"com.apple.inputmethod.Japanese","poll":null,"retract":null,"reconvert":null,"replace":null,
     "direct":true,"said":"入力履歴を消去しました。"}
    """.utf8))
check(said?.said == "入力履歴を消去しました。" && said?.direct == true, "a reply says what was done")
check(block != nil && reply("null")?.said == nil, "a reply without `direct` and `said` decodes")

// MARK: The line under the suggestions (src/reply.rs), now and all it can say

func suggestions(_ json: String) -> Reply.Suggestions? {
    try? JSONDecoder().decode(Reply.Suggestions.self, from: Data(json.utf8))
}
let shown = suggestions(#"{"items":["日本"],"selected":null,"hint":"tab 選択","hints":["tab 選択","⇧delete 削除"]}"#)
check(shown?.hint == "tab 選択" && shown?.selected == nil, "how to pick, with nothing selected")
check(shown?.hints == ["tab 選択", "⇧delete 削除"], "and all it can say, to measure")
let kept = suggestions(#"{"items":["日本"],"selected":0,"hint":null,"hints":["tab 選択"]}"#)
check(kept != nil && kept?.hint == nil && kept?.hints.count == 1, "nothing to say keeps its line")
check(suggestions(#"{"items":["日本"],"selected":0,"hint":null,"hints":[]}"#)?.hints.isEmpty == true,
      "without keys there is no line")

print("\(checks - failures) of \(checks) checks passed")
exit(failures == 0 ? 0 : 1)
