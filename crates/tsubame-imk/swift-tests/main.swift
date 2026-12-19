// Tests of ClientValues.swift, what the input method makes of the values a
// client application gives it, of SettingsApp.swift, how it finds the
// settings app in its bundle, and of Reply.swift, how it reads the core's
// replies (the labels of the candidate list's block of character forms),
// built with those files alone and run on CI's macOS runners:
//
//     swiftc -swift-version 5 crates/tsubame-imk/swift/ClientValues.swift \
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
check(plain?.spoken == "ネコ、2番目", "VoiceOver hears it as before (\(plain?.spoken ?? "nil"))")
let short = reply("""
    {"items":["猫","ネコ"],"selected":0,"position":1,"total":2,"more":false,"labels":["すべてひらがな"]}
    """)?.candidates
check(short?.label(at: 1) == nil && short?.rowLabels.count == 2, "fewer labels than items: the rest have none")
let selectedPast = reply("""
    {"items":["猫"],"selected":3,"position":4,"total":1,"more":false,"labels":[null]}
    """)?.candidates
check(selectedPast != nil && selectedPast?.spoken == nil, "a selection past the items is not spoken")

print("\(checks - failures) of \(checks) checks passed")
exit(failures == 0 ? 0 : 1)
